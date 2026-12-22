use crate::{
    baresip::{self, EngineError, EngineEvent, Session},
    diagnostics::{redact, system_log, LogStore},
    model::{AccountRef, EngineSettings, Snapshot},
    registration::{AccountApply, Registration},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;

mod captures;
mod command;
use captures::{Captures, Request};
use command::CallAction;
pub use command::{
    AccountSaveDisposition, AccountSummary, Caller, Command, CommandError, CommandInfo, LogQuery,
    Outcome, SwitchDisposition, SwitchMode,
};

#[derive(Default)]
struct Data {
    snapshot: Snapshot,
    settings: EngineSettings,
    generation: String,
    disk_failed: bool,
    selected_call_id: Option<String>,
    /// The account being applied, until the engine reports the old one retired.
    replacing: Option<AccountRef>,
    /// The account engine events are attributed to.
    event_account: Option<AccountRef>,
    /// A switch failed: engine state events are ignored until an account is applied again.
    switch_failed: bool,
}

impl Data {
    // The worker normally evicts history after a successful transaction.
    // Keep a broken or locked profile from growing memory without limit.
    fn bound_unsaved_history(&mut self) {
        if self.snapshot.captures.error.is_some() {
            let mut slots = self.snapshot.captures.retention.max_calls as usize;
            self.snapshot.calls.retain(|call| {
                if call.state != "ended" {
                    return true;
                }
                let keep = slots > 0;
                slots = slots.saturating_sub(1);
                keep
            });
        }
    }

    /// Forget everything tied to a running engine and its account.
    fn retire_engine(&mut self) {
        self.snapshot.applied_account = None;
        self.snapshot.queued_account = None;
        self.replacing = None;
        self.event_account = None;
        self.switch_failed = false;
    }
}

fn account_ref(account: &crate::account::Account) -> AccountRef {
    AccountRef {
        id: account.id.clone(),
        label: account.profile.name.clone(),
    }
}

use crate::account::quoted;

fn selected_ref(directory: &std::path::Path) -> Option<AccountRef> {
    crate::account::selected(directory)
        .ok()
        .flatten()
        .map(|account| account_ref(&account))
}
pub struct Runtime {
    data: Arc<Mutex<Data>>,
    captures: Captures,
    factory: Arc<dyn baresip::EngineFactory>,
    session: AsyncMutex<Option<Arc<Session>>>,
    operations: AsyncMutex<()>,
    directory: PathBuf,
    store: LogStore,
    emit: Box<dyn Fn(Snapshot) + Send + Sync>,
    dirty: Arc<AtomicBool>,
    shutting_down: AtomicBool,
}

impl Runtime {
    pub async fn new(
        directory: PathBuf,
        emit: impl Fn(Snapshot) + Send + Sync + 'static,
    ) -> Result<Arc<Self>, String> {
        Self::new_with_factory(directory, emit, baresip::default_factory()).await
    }

    pub async fn new_with_factory(
        directory: PathBuf,
        emit: impl Fn(Snapshot) + Send + Sync + 'static,
        factory: Arc<dyn baresip::EngineFactory>,
    ) -> Result<Arc<Self>, String> {
        fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
                .map_err(|e| e.to_string())?;
        }
        let logs = directory.join("logs");
        let store = LogStore::new(&logs, 5 * 1024 * 1024).map_err(|e| e.to_string())?;
        let settings: EngineSettings = fs::read(directory.join("settings.json"))
            .ok()
            .and_then(|s| serde_json::from_slice(&s).ok())
            .unwrap_or_default();
        // Identify the saved account before the engine reports its address.
        let account = baresip::saved_address(&directory);
        let account_apply = if !account.is_empty() {
            AccountApply::Saved
        } else {
            AccountApply::Unchanged
        };
        let selected_account = selected_ref(&directory);
        let snapshot = Snapshot {
            account,
            selected_account,
            account_apply,
            log_directory: logs.to_string_lossy().into(),
            ..Default::default()
        };
        let data = Arc::new(Mutex::new(Data {
            snapshot,
            settings,
            ..Default::default()
        }));
        let dirty = Arc::new(AtomicBool::new(false));
        let captures = Captures::start(directory.clone(), data.clone(), dirty.clone()).await;
        let runtime = Arc::new(Self {
            data,
            captures,
            factory,
            session: AsyncMutex::new(None),
            operations: AsyncMutex::new(()),
            directory,
            store,
            emit: Box::new(emit),
            dirty,
            shutting_down: AtomicBool::new(false),
        });
        let publishing = Arc::downgrade(&runtime);
        tokio::spawn(async move {
            let mut ticks = tokio::time::interval(Duration::from_millis(100));
            loop {
                ticks.tick().await;
                let Some(runtime) = publishing.upgrade() else {
                    break;
                };
                if runtime.dirty.swap(false, Ordering::AcqRel) {
                    (runtime.emit)(runtime.snapshot());
                }
            }
        });
        Ok(runtime)
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut data = self.data.lock().unwrap();
        if !data
            .snapshot
            .calls
            .iter()
            .any(|c| c.state != "ended" && Some(&c.id) == data.selected_call_id.as_ref())
        {
            data.selected_call_id = None;
        }
        let current = data
            .snapshot
            .calls
            .iter()
            .find(|c| c.state != "ended" && Some(&c.id) == data.selected_call_id.as_ref())
            .or_else(|| {
                data.snapshot
                    .calls
                    .iter()
                    .find(|c| c.direction == "incoming" && c.state == "ringing")
            })
            .or_else(|| data.snapshot.calls.iter().find(|c| c.state != "ended"))
            .map(|c| c.id.clone());
        data.snapshot.current_call_id = current;
        data.snapshot.clone()
    }
    pub async fn execute(
        self: &Arc<Self>,
        command: Command,
        caller: Caller,
    ) -> Result<Outcome, CommandError> {
        if self.is_shutdown() {
            return Err(CommandError::ShuttingDown);
        }
        // Revocation bypasses queued operations. Remote callers recheck the grant
        // under the operation lock before sending an engine action.
        if let Command::SetMcp { enabled } = command {
            if caller == Caller::Desktop {
                let mut data = self.data.lock().unwrap();
                if self.is_shutdown() {
                    return Err(CommandError::ShuttingDown);
                }
                data.snapshot.mcp_enabled = enabled;
                drop(data);
                self.record(system_log(
                    if enabled {
                        "AI access enabled from desktop"
                    } else {
                        "AI access disabled from desktop"
                    },
                    "info",
                ));
                return Ok(Outcome::McpAccess { enabled });
            }
        }
        let _operation = self.operations.lock().await;
        if self.is_shutdown() {
            return Err(CommandError::ShuttingDown);
        }
        if caller == Caller::Mcp && !self.snapshot().mcp_enabled {
            return Err(CommandError::AccessDisabled);
        }
        if caller == Caller::Mcp && !command.available_through_mcp() {
            return Err(CommandError::UnavailableThroughMcp);
        }
        let method = command.info().method;
        match command {
            Command::Preferences => Ok(Outcome::Preferences {
                auto_connect: self.auto_connect(),
            }),
            Command::SetAutoConnect { enabled } => {
                fs::write(
                    self.directory.join("preferences.json"),
                    serde_json::to_vec_pretty(&json!({ "autoConnect": enabled })).unwrap(),
                )
                .map_err(|e| CommandError::Storage(format!("Cannot save the preference: {e}")))?;
                Ok(Outcome::Preferences {
                    auto_connect: enabled,
                })
            }
            Command::Settings => Ok(Outcome::Settings(
                self.data.lock().unwrap().settings.clone(),
            )),
            Command::AccountSettings => Ok(Outcome::AccountSettings(crate::account::load(
                &self.directory,
            ))),
            Command::History => {
                drop(_operation);
                // Include completed pruning, but keep in-memory history accessible on disk failure.
                let _ = self.captures.request(Request::Flush).await;
                if caller == Caller::Mcp && !self.data.lock().unwrap().snapshot.mcp_enabled {
                    return Err(CommandError::AccessDisabled);
                }
                Ok(Outcome::History(crate::query::history(&self.snapshot())))
            }
            Command::SearchCalls(query) => {
                drop(_operation);
                self.captures.request(Request::Search(query)).await
            }
            Command::CallMessages { call_id } => {
                drop(_operation);
                self.captures.request(Request::Messages(call_id)).await
            }
            Command::SetRetention(retention) => {
                drop(_operation);
                retention
                    .validate()
                    .map_err(CommandError::InvalidConfiguration)?;
                self.captures.request(Request::Configure(retention)).await
            }
            Command::Logs(query) => Ok(Outcome::Logs(crate::query::logs(&self.snapshot(), &query))),
            Command::ClearLogs => {
                self.data.lock().unwrap().snapshot.logs.clear();
                self.publish();
                Ok(Outcome::LogsCleared)
            }
            Command::Disconnect => {
                self.stop_engine().await;
                Ok(Outcome::Disconnected)
            }
            Command::SwitchAccount {
                account_id,
                mode,
                connect,
            } => {
                self.switch_account(&account_id, mode, connect, caller)
                    .await
            }
            Command::CancelAccountSwitch => {
                let canceled = self.withdraw_queued("");
                Ok(Outcome::AccountSwitch(if canceled.is_some() {
                    SwitchDisposition::Canceled
                } else {
                    SwitchDisposition::Unchanged
                }))
            }
            Command::Accounts => crate::account::list(&self.directory)
                .map(Outcome::Accounts)
                .map_err(CommandError::Account),
            Command::ListAccounts => {
                let accounts =
                    crate::account::list(&self.directory).map_err(CommandError::Account)?;
                let snapshot = self.snapshot();
                Ok(Outcome::AccountSummaries(
                    accounts
                        .accounts
                        .iter()
                        .map(|account| AccountSummary {
                            id: account.id.clone(),
                            label: account.profile.name.clone(),
                            identity: redact(&crate::account::address(&account.profile)),
                            display_name: account.profile.display_name.clone(),
                            transport: account.profile.transport.clone(),
                            register_account: account.profile.register_account,
                            has_credential: account.profile.has_password,
                            media_traversal: account.profile.media_traversal.clone(),
                            media_encryption: account.profile.media_encryption.clone(),
                            has_traversal_credential: account.profile.has_traversal_password,
                            credential_error: account.credential_error.clone(),
                            selected: accounts.is_selected(&account.id),
                            active: snapshot.is_applied(&account.id),
                            pending: snapshot.is_queued(&account.id),
                        })
                        .collect(),
                ))
            }
            Command::CreateAccount { input } => {
                let id = crate::account::create(&self.directory, input)
                    .map_err(CommandError::Account)?;
                self.record(system_log("SIP account added locally from desktop", "info"));
                self.refresh_selection();
                Ok(Outcome::AccountStored { id })
            }
            Command::DuplicateAccount { id, copy_password } => {
                let id = crate::account::duplicate(&self.directory, &id, copy_password)
                    .map_err(CommandError::Account)?;
                self.record(system_log(
                    "SIP account duplicated locally from desktop",
                    "info",
                ));
                Ok(Outcome::AccountStored { id })
            }
            Command::DeleteAccount { id } => {
                let selected = crate::account::selected_id(&self.directory)
                    .map_err(CommandError::Account)?
                    .is_some_and(|selected| selected == id);
                if selected && busy(&self.snapshot()) {
                    return Err(CommandError::AccountInUse);
                }
                crate::account::delete(&self.directory, &id).map_err(CommandError::Account)?;
                let queued = self.snapshot().is_queued(&id);
                if queued {
                    self.withdraw_queued(": the account was deleted");
                }
                let disconnected = selected && self.snapshot().engine != "offline";
                if disconnected {
                    self.stop_engine().await;
                }
                if selected {
                    let mut data = self.data.lock().unwrap();
                    data.snapshot.account.clear();
                    data.snapshot.account_apply = AccountApply::Unchanged;
                }
                self.record(system_log(
                    if disconnected {
                        "Selected SIP account deleted; engine disconnected"
                    } else {
                        "SIP account deleted"
                    },
                    "info",
                ));
                self.refresh_selection();
                Ok(Outcome::AccountDeleted { disconnected })
            }
            Command::SaveAccount {
                input,
                engine_settings,
                connect,
            } => {
                // Saving another account only stores it; the engine keeps the selected one.
                let unselected = input.id.as_ref().is_some_and(|id| {
                    crate::account::selected_id(&self.directory)
                        .ok()
                        .flatten()
                        .is_none_or(|selected| &selected != id)
                });
                let current = if self.snapshot().engine == "offline" {
                    engine_settings.unwrap_or_else(|| self.data.lock().unwrap().settings.clone())
                } else {
                    self.data.lock().unwrap().settings.clone()
                };
                let settings = crate::account::save(&self.directory, &current, input)
                    .map_err(CommandError::Account)?;
                if self.snapshot().engine == "offline" {
                    self.data.lock().unwrap().snapshot.account =
                        baresip::saved_address(&self.directory);
                }
                fs::write(
                    self.directory.join("settings.json"),
                    serde_json::to_vec_pretty(&settings).unwrap(),
                )
                .map_err(|e| CommandError::Storage(e.to_string()))?;
                self.data.lock().unwrap().settings = settings.clone();
                self.record(system_log("SIP account saved locally from desktop", "info"));
                self.refresh_selection();
                if unselected {
                    return Ok(Outcome::AccountSaved {
                        settings,
                        applied: AccountSaveDisposition::Saved,
                    });
                }
                let snapshot = self.snapshot();
                let applied = if snapshot.engine == "connected" {
                    self.data.lock().unwrap().snapshot.account_apply = AccountApply::Pending;
                    self.publish();
                    if busy(&snapshot) {
                        AccountSaveDisposition::AfterCall
                    } else {
                        let session = self
                            .session
                            .lock()
                            .await
                            .clone()
                            .filter(|s| !s.is_closed())
                            .ok_or(CommandError::AccountApplyDisconnected)?;
                        if let Err(error) = self.provision(&session).await {
                            self.account_failed(&error);
                            return Err(CommandError::AccountApplyFailed(error));
                        }
                        AccountSaveDisposition::Now
                    }
                } else {
                    self.data.lock().unwrap().snapshot.account_apply = AccountApply::Saved;
                    self.publish();
                    if connect {
                        self.connect(settings.clone()).await?;
                        AccountSaveDisposition::Now
                    } else {
                        AccountSaveDisposition::Saved
                    }
                };
                return Ok(Outcome::AccountSaved { settings, applied });
            }
            Command::Retry => {
                if self.snapshot().engine == "offline" {
                    let settings = self.data.lock().unwrap().settings.clone();
                    self.connect(settings).await
                } else {
                    self.register().await
                }
            }
            Command::Register => self.register().await,
            Command::Status => Ok(Outcome::Status(self.snapshot())),
            Command::SetMcp { .. } => Err(CommandError::UnavailableThroughMcp),
            Command::Answer { call_id } => {
                self.call_action(CallAction::Answer, call_id, caller, method)
                    .await
            }
            Command::CancelDial => {
                self.call_action(CallAction::CancelDial, None, caller, method)
                    .await
            }
            Command::Hangup { call_id } => {
                self.call_action(CallAction::Hangup, call_id, caller, method)
                    .await
            }
            Command::ToggleHold { call_id } => {
                self.call_action(CallAction::ToggleHold, call_id, caller, method)
                    .await
            }
            Command::ToggleMute { call_id } => {
                self.call_action(CallAction::ToggleMute, call_id, caller, method)
                    .await
            }
            Command::Hold { call_id, held } => {
                self.call_action(CallAction::Hold(held), call_id, caller, method)
                    .await
            }
            Command::Mute { call_id, muted } => {
                self.call_action(CallAction::Mute(muted), call_id, caller, method)
                    .await
            }
            Command::Dtmf { call_id, digits } => {
                self.call_action(CallAction::Dtmf(digits), call_id, caller, method)
                    .await
            }
            Command::SelectCall { call_id } => {
                if call_id.as_ref().is_some_and(|id| {
                    !self
                        .snapshot()
                        .calls
                        .iter()
                        .any(|c| c.id == *id && c.state != "ended")
                }) {
                    return Err(CommandError::CallNotFound);
                }
                self.data.lock().unwrap().selected_call_id = call_id;
                self.publish();
                Ok(Outcome::Accepted)
            }
            Command::Dial { target, account_id } => {
                let session = self
                    .session
                    .lock()
                    .await
                    .clone()
                    .filter(|s| !s.is_closed())
                    .ok_or(CommandError::EngineNotConnected)?;
                let snapshot = self.snapshot();
                if snapshot.pending_dial {
                    return Err(CommandError::DialPending);
                }
                if snapshot.calls.iter().any(|c| c.state != "ended") {
                    return Err(CommandError::CallInProgress);
                }
                if let Some(queued) = &snapshot.queued_account {
                    return Err(CommandError::SwitchQueued(queued.label.clone()));
                }
                let Some(applied) = snapshot.applied_account else {
                    return Err(CommandError::AccountNotApplied);
                };
                if account_id.is_some_and(|id| id != applied.id) {
                    return Err(CommandError::ActiveAccountMismatch(applied.label));
                }
                if target.trim().is_empty()
                    || target.len() > 512
                    || target.chars().any(|c| c.is_whitespace() || c.is_control())
                    || target.contains(['<', '>'])
                {
                    return Err(CommandError::InvalidTarget);
                }
                self.record(system_log(
                    &format!(
                        "{} requested dial",
                        if caller == Caller::Mcp {
                            "MCP"
                        } else {
                            "Desktop"
                        }
                    ),
                    "info",
                ));
                self.data.lock().unwrap().snapshot.pending_dial = true;
                self.publish();
                let result = session.dial(&target).await;
                if let Err(error) = &result {
                    if !matches!(error, EngineError::AcknowledgmentTimeout) {
                        self.data.lock().unwrap().snapshot.pending_dial = false;
                    }
                    self.record(system_log(&format!("dial failed: {error}"), "error"));
                }
                result.map_err(CommandError::Engine)?;
                self.publish();
                Ok(Outcome::Accepted)
            }
            Command::Connect(settings) => self.connect(settings).await,
        }
    }
    // Caller holds operations: Retry and Register share provisioning behavior.
    async fn register(&self) -> Result<Outcome, CommandError> {
        let snapshot = self.snapshot();
        if snapshot.engine != "connected" {
            return Err(CommandError::EngineNotConnected);
        }
        if busy(&snapshot) {
            return Err(CommandError::RegistrationDuringCall);
        }
        let session = self
            .session
            .lock()
            .await
            .clone()
            .filter(|s| !s.is_closed())
            .ok_or(CommandError::EngineNotConnected)?;
        if let Err(error) = self.provision(&session).await {
            self.account_failed(&error);
            return Err(CommandError::Engine(error));
        }
        Ok(if self.snapshot().registration == Registration::Disabled {
            Outcome::RegistrationDisabled
        } else {
            Outcome::Registering
        })
    }

    // Caller holds the operations lock, including save-and-connect.
    async fn connect(self: &Arc<Self>, settings: EngineSettings) -> Result<Outcome, CommandError> {
        if self.snapshot().engine != "offline" {
            return Err(CommandError::EngineAlreadyConnected);
        }
        settings
            .validate()
            .map_err(CommandError::InvalidConfiguration)?;
        let account = baresip::prepare_account(&self.directory)
            .map_err(CommandError::InvalidConfiguration)?;
        let generation = Uuid::new_v4().to_string();
        {
            let mut data = self.data.lock().unwrap();
            data.generation = generation.clone();
            data.snapshot.engine = "connecting".into();
            data.snapshot.registration.starting();
            data.snapshot.account = account;
        }
        self.publish();
        let weak = Arc::downgrade(self);
        let sink = Arc::new(move |event| {
            if let Some(runtime) = weak.upgrade() {
                runtime.event(&generation, event);
            }
        });
        let session =
            match baresip::start_with(self.factory.clone(), &settings, &self.directory, sink).await
            {
                Ok(session) => session,
                Err(error) => {
                    self.disconnected(&mut self.data.lock().unwrap(), "Startup failed");
                    self.record(system_log(&error.to_string(), "error"));
                    return Err(CommandError::Engine(error));
                }
            };
        if session.is_closed() {
            self.disconnected(
                &mut self.data.lock().unwrap(),
                "Engine exited during startup",
            );
            self.publish();
            return Err(CommandError::EngineExitedDuringStartup);
        }
        if let Err(error) = self.provision(&session).await {
            self.account_failed(&error);
            session.shutdown().await;
            self.disconnected(&mut self.data.lock().unwrap(), "Account setup failed");
            self.record(system_log(&error.to_string(), "error"));
            return Err(CommandError::Engine(error));
        }
        // Registration events can arrive before the initial status query.
        let info = session.registration_info().await.ok();
        {
            let mut data = self.data.lock().unwrap();
            // A stop delivered during the awaited query must remain authoritative.
            if session.is_closed() || data.snapshot.engine == "offline" {
                self.disconnected(&mut data, "Engine exited during startup");
                drop(data);
                self.publish();
                return Err(CommandError::EngineExitedDuringStartup);
            }
            data.snapshot.engine = "connected".into();
            if let Some(info) = info {
                data.snapshot.registration.apply_reginfo(&info);
            }
        }
        self.data.lock().unwrap().settings = settings.clone();
        *self.session.lock().await = Some(session);
        if let Err(error) = fs::write(
            self.directory.join("settings.json"),
            serde_json::to_vec_pretty(&settings).unwrap(),
        ) {
            self.record(system_log(
                &format!("Engine connected, but settings could not be saved: {error}"),
                "warn",
            ));
        }
        self.record(system_log("Native engine connected", "info"));
        return Ok(Outcome::Connected(self.snapshot()));
    }
    // The caller holds operations across selection, acknowledgment and state update.
    async fn call_action(
        &self,
        mut action: CallAction,
        call_id: Option<String>,
        caller: Caller,
        method: &str,
    ) -> Result<Outcome, CommandError> {
        let session = self
            .session
            .lock()
            .await
            .clone()
            .filter(|s| !s.is_closed())
            .ok_or(CommandError::EngineNotConnected)?;
        let snapshot = self.snapshot();
        let active: Vec<_> = snapshot
            .calls
            .iter()
            .filter(|c| c.state != "ended")
            .collect();
        let call_id = if matches!(action, CallAction::CancelDial) {
            let outbound = active
                .iter()
                .find(|c| c.direction == "outgoing")
                .map(|c| c.id.clone());
            if outbound.is_none() && !snapshot.pending_dial {
                return Err(CommandError::CallNotFound);
            }
            outbound
        } else {
            call_id
        };
        let cancel_pending = call_id.is_none()
            && snapshot.pending_dial
            && (matches!(action, CallAction::CancelDial)
                || (matches!(action, CallAction::Hangup) && active.is_empty()));
        let id = if cancel_pending {
            None
        } else {
            let call = if let Some(id) = call_id.as_deref() {
                active
                    .iter()
                    .copied()
                    .find(|c| c.id == id)
                    .ok_or(CommandError::CallNotFound)?
            } else if let Some(current) = snapshot.current_call_id.as_deref() {
                active
                    .iter()
                    .copied()
                    .find(|c| c.id == current)
                    .ok_or(CommandError::CallNotFound)?
            } else {
                return Err(CommandError::CallIdRequired);
            };
            action = match action {
                CallAction::ToggleHold => CallAction::Hold(call.state != "held"),
                CallAction::ToggleMute => CallAction::Mute(!call.muted),
                action => action,
            };
            match &action {
                CallAction::Answer if call.direction != "incoming" || call.state != "ringing" => {
                    return Err(CommandError::IncomingRingingCallRequired)
                }
                CallAction::Hold(_) | CallAction::Mute(_) | CallAction::Dtmf(_)
                    if !["active", "held"].contains(&call.state.as_str()) =>
                {
                    return Err(CommandError::EstablishedCallRequired)
                }
                _ => {}
            }
            if let CallAction::Dtmf(digits) = &action {
                if digits.is_empty()
                    || digits.len() > 32
                    || !digits.chars().all(|c| "0123456789*#ABCD".contains(c))
                {
                    return Err(CommandError::InvalidDtmf);
                }
            }
            Some(call.id.clone())
        };
        self.record(system_log(
            &format!(
                "{} requested {method}{}",
                if caller == Caller::Mcp {
                    "MCP"
                } else {
                    "Desktop"
                },
                id.as_ref()
                    .map(|id| format!(" for call {id}"))
                    .unwrap_or_default()
            ),
            "info",
        ));
        // Only pending hangup has no ID; every other arm selected a live call above.
        let selected = id.as_deref().unwrap_or("");
        let result = match &action {
            CallAction::Answer => session.answer(selected).await,
            CallAction::Hangup | CallAction::CancelDial => session.hangup(id.as_deref()).await,
            CallAction::Hold(on) => session.hold(selected, *on).await,
            CallAction::Mute(on) => session.mute(selected, *on).await,
            CallAction::Dtmf(digits) => session.dtmf(selected, digits).await,
            CallAction::ToggleHold | CallAction::ToggleMute => {
                unreachable!("toggles resolved from selected call")
            }
        };
        if let Err(error) = &result {
            self.record(system_log(&format!("{method} failed: {error}"), "error"));
        }
        result.map_err(CommandError::Engine)?;
        if let Some(id) = id {
            let mut data = self.data.lock().unwrap();
            if let Some(call) = data
                .snapshot
                .calls
                .iter_mut()
                .find(|c| c.id == id && c.state != "ended")
            {
                match action {
                    CallAction::Mute(on) => call.muted = on,
                    CallAction::Hold(on) => call.state = if on { "held" } else { "active" }.into(),
                    _ => {}
                }
                self.captures.calls(vec![call.clone()]);
            }
        }
        self.publish();
        Ok(Outcome::Accepted)
    }

    fn publish(&self) {
        self.data.lock().unwrap().snapshot.revision += 1;
        self.dirty.store(true, Ordering::Release);
    }
    fn record(&self, log: crate::model::SipLog) {
        let mut data = self.data.lock().unwrap();
        if let Err(error) = self.store.append(&log) {
            if !data.disk_failed {
                data.snapshot.logs.push(system_log(
                    &format!("Cannot persist diagnostics: {error}"),
                    "error",
                ));
            }
            data.disk_failed = true;
        }
        data.snapshot.logs.push(log);
        let excess = data.snapshot.logs.len().saturating_sub(1000);
        data.snapshot.logs.drain(..excess);
        drop(data);
        self.publish();
    }

    fn disconnected(&self, data: &mut Data, reason: &str) {
        let live: Vec<_> = data
            .snapshot
            .calls
            .iter()
            .enumerate()
            .filter_map(|(i, call)| (call.state != "ended").then_some(i))
            .collect();
        data.snapshot.disconnected(&redact(reason));
        self.captures.calls(
            live.into_iter()
                .map(|i| data.snapshot.calls[i].clone())
                .collect(),
        );
        data.bound_unsaved_history();
    }

    fn event(self: &Arc<Self>, generation: &str, event: EngineEvent) {
        let mut data = self.data.lock().unwrap();
        if data.generation != generation || data.snapshot.engine == "offline" || self.is_shutdown()
        {
            // A disconnect invalidates lifecycle events before the engine sends
            // its final CANCEL/BYE. Keep those packets with their original call.
            if let EngineEvent::Log(log) = event {
                let mut log = log.into_redacted();
                if let Some(call) = data
                    .snapshot
                    .calls
                    .iter()
                    .find(|c| Some(&c.id) == log.call_id.as_ref())
                {
                    log.account = call.account.clone();
                    self.captures.message(&log, call.state != "ended");
                }
            }
            return;
        }
        let was_busy = busy(&data.snapshot);
        let mut log = match event {
            EngineEvent::AccountReplaced => {
                if let Some(next) = data.replacing.take() {
                    data.event_account = Some(next);
                }
                return;
            }
            EngineEvent::Log(log) => log.into_redacted(),
            EngineEvent::Message(message) => {
                let kind = message["type"].as_str().unwrap_or("Engine event");
                let text = format!("{kind}: {}", message["param"].as_str().unwrap_or(""));
                if data.replacing.is_some() || data.switch_failed {
                    // The retired account, or whatever remains after a failed switch, must
                    // not report state for the selected account.
                    system_log(&format!("Ignored after account switch: {text}"), "info")
                } else {
                    let id = message["id"].as_str().unwrap_or("");
                    let known = data.snapshot.calls.iter().any(|c| c.id == id);
                    data.snapshot.apply_event(&message);
                    if kind.starts_with("CALL_") {
                        let account = data.event_account.clone();
                        if let Some(call) = data.snapshot.calls.iter_mut().find(|c| c.id == id) {
                            if !known {
                                call.account = account;
                            }
                            self.captures.calls(vec![call.clone()]);
                        }
                        data.bound_unsaved_history();
                    }
                    system_log(&text, "info")
                }
            }
            EngineEvent::Stopped(reason) => {
                self.disconnected(&mut data, &reason);
                data.retire_engine();
                system_log(&reason, "warn")
            }
        };
        log.account = data.event_account.clone();
        let call = data
            .snapshot
            .calls
            .iter_mut()
            .find(|c| Some(&c.id) == log.call_id.as_ref() && c.state != "ended");
        let live = call.is_some();
        if let (Some(call), Some(transport)) = (call, &log.transport) {
            call.signaling_transport = Some(transport.clone());
        }
        self.captures.message(&log, live);
        let apply = was_busy
            && (data.snapshot.account_apply.is_pending() || data.snapshot.queued_account.is_some())
            && !busy(&data.snapshot)
            && data.snapshot.engine == "connected";
        drop(data);
        self.record(log);
        if apply {
            let runtime = self.clone();
            let generation = generation.to_owned();
            tokio::spawn(async move {
                let _operation = runtime.operations.lock().await;
                let (ready, queued) = {
                    let data = runtime.data.lock().unwrap();
                    let queued = data.snapshot.queued_account.clone();
                    (
                        data.generation == generation
                            && (data.snapshot.account_apply.is_pending() || queued.is_some())
                            && data.snapshot.engine == "connected"
                            && !busy(&data.snapshot),
                        queued,
                    )
                };
                if ready {
                    if let Some(target) = queued {
                        // Failures are recorded in the snapshot and log.
                        let _ = runtime.apply_switch(target).await;
                    } else if let Some(session) = runtime.session.lock().await.clone() {
                        if let Err(error) = runtime.provision(&session).await {
                            runtime.account_failed(&error);
                        }
                    }
                }
            });
        }
    }

    fn account_failed(&self, error: &EngineError) {
        let mut data = self.data.lock().unwrap();
        data.snapshot.account_apply = AccountApply::Failed {
            error: redact(&error.to_string()),
        };
        drop(data);
        self.record(system_log(
            &format!("Account saved, but applying it failed: {error}. Save again to retry."),
            "error",
        ));
    }

    // Caller holds operations: no dial/selection can interleave with account replacement.
    async fn provision(&self, session: &Session) -> Result<(), EngineError> {
        let account = crate::account::selected(&self.directory)
            .map_err(EngineError::Account)?
            .ok_or_else(|| EngineError::Account("Save a SIP account first".into()))?;
        let target = account_ref(&account);
        // Validation and credential problems leave the engine and its account untouched.
        let intent = session.account_intent(&account)?;
        {
            let mut data = self.data.lock().unwrap();
            data.snapshot.account_apply = AccountApply::Pending;
            data.snapshot.registration.account_removed();
            // An edit or retry re-applies the same identity; only a switch has none applied.
            if !data.snapshot.is_applied(&target.id) {
                data.snapshot.applied_account = None;
            }
            data.replacing = Some(target.clone());
            data.switch_failed = false;
        }
        self.publish();
        if let Err(error) = session.replace_account(intent).await {
            let mut data = self.data.lock().unwrap();
            data.replacing = None;
            data.event_account = Some(target);
            return Err(error);
        }
        {
            let mut data = self.data.lock().unwrap();
            data.snapshot.applied_account = Some(target);
            data.snapshot.account = crate::account::address(&account.profile);
            data.snapshot.registration = if account.profile.register_account {
                Registration::Registering
            } else {
                Registration::Disabled
            };
        }
        if account.profile.register_account {
            if let Err(error) = session.register().await {
                self.data
                    .lock()
                    .unwrap()
                    .snapshot
                    .registration
                    .failed(&error.to_string());
                return Err(error);
            }
        }
        self.data.lock().unwrap().snapshot.account_apply = AccountApply::Applied;
        self.record(system_log("SIP account applied", "info"));
        Ok(())
    }

    /// Re-read the selected account after its name or the selection changed.
    fn refresh_selection(&self) {
        self.data.lock().unwrap().snapshot.selected_account = selected_ref(&self.directory);
        self.publish();
    }

    /// Withdraw a queued switch, logging why. Returns the withdrawn target.
    fn withdraw_queued(&self, why: &str) -> Option<AccountRef> {
        let target = self.data.lock().unwrap().snapshot.queued_account.take();
        if let Some(target) = &target {
            self.record(system_log(
                &format!("Queued switch to {} canceled{why}", quoted(&target.label)),
                "info",
            ));
        }
        target
    }

    // Caller holds operations, so a switch never interleaves with dial, answer or save.
    async fn switch_account(
        self: &Arc<Self>,
        id: &str,
        mode: SwitchMode,
        connect: bool,
        caller: Caller,
    ) -> Result<Outcome, CommandError> {
        let accounts = crate::account::list(&self.directory).map_err(CommandError::Account)?;
        let target = accounts
            .accounts
            .iter()
            .find(|a| a.id == id)
            .map(account_ref);
        self.record(system_log(
            &format!(
                "{} requested switch to {}",
                if caller == Caller::Mcp {
                    "MCP"
                } else {
                    "Desktop"
                },
                target
                    .as_ref()
                    .map_or("unknown account".into(), |t| quoted(&t.label))
            ),
            "info",
        ));
        let target = target.ok_or(CommandError::UnknownAccount)?;
        let snapshot = self.snapshot();
        if snapshot.engine == "offline" {
            let already = accounts.is_selected(id);
            if !already {
                crate::account::select(&self.directory, id).map_err(CommandError::Account)?;
                self.record(system_log(
                    &format!("Selected SIP account {}", quoted(&target.label)),
                    "info",
                ));
                let mut data = self.data.lock().unwrap();
                data.snapshot.selected_account = Some(target);
                data.snapshot.account = baresip::saved_address(&self.directory);
                data.snapshot.account_apply = AccountApply::Saved;
            }
            self.publish();
            if !connect {
                return Ok(Outcome::AccountSwitch(if already {
                    SwitchDisposition::Unchanged
                } else {
                    SwitchDisposition::Selected
                }));
            }
            let settings = self.data.lock().unwrap().settings.clone();
            self.connect(settings).await?;
            return Ok(Outcome::AccountSwitch(SwitchDisposition::Connected));
        }
        if accounts.is_selected(id) && snapshot.is_applied(id) {
            // Choosing the account in use withdraws a queued switch to another one.
            self.withdraw_queued("");
            return Ok(Outcome::AccountSwitch(SwitchDisposition::Unchanged));
        }
        if busy(&snapshot) {
            if mode == SwitchMode::IfIdle && !snapshot.is_queued(&target.id) {
                return Err(CommandError::SwitchDuringCall);
            }
            let previous = self
                .data
                .lock()
                .unwrap()
                .snapshot
                .queued_account
                .replace(target.clone());
            let message = match previous {
                Some(previous) if previous.id == target.id => None,
                Some(previous) => Some(format!(
                    "Queued switch to {} replaces the switch to {}",
                    quoted(&target.label),
                    quoted(&previous.label)
                )),
                None => Some(format!(
                    "Switch to {} queued until all calls end",
                    quoted(&target.label)
                )),
            };
            if let Some(message) = message {
                self.record(system_log(&message, "info"));
            }
            self.publish();
            return Ok(Outcome::AccountSwitch(SwitchDisposition::Queued));
        }
        self.apply_switch(target).await?;
        Ok(Outcome::AccountSwitch(SwitchDisposition::Applied))
    }

    // Caller holds operations and has checked that no call or dial is pending.
    async fn apply_switch(&self, target: AccountRef) -> Result<(), CommandError> {
        self.data.lock().unwrap().snapshot.queued_account = None;
        let session = self
            .session
            .lock()
            .await
            .clone()
            .filter(|s| !s.is_closed())
            .ok_or(CommandError::EngineNotConnected)?;
        // A target that cannot be applied (no password, invalid header) is refused while the
        // current account is still in place and working.
        let account = crate::account::list(&self.directory)
            .map_err(CommandError::Account)?
            .accounts
            .into_iter()
            .find(|a| a.id == target.id)
            .ok_or_else(|| CommandError::Account("This account no longer exists".into()))?;
        if let Err(error) = session.account_intent(&account) {
            self.record(system_log(
                &format!("Cannot switch to {}: {error}", quoted(&target.label)),
                "error",
            ));
            return Err(CommandError::SwitchFailed(error));
        }
        crate::account::select(&self.directory, &target.id).map_err(CommandError::Account)?;
        {
            let mut data = self.data.lock().unwrap();
            data.snapshot.selected_account = Some(target.clone());
            data.snapshot.account = baresip::saved_address(&self.directory);
        }
        self.record(system_log(
            &format!("Switching to SIP account {}", quoted(&target.label)),
            "info",
        ));
        if let Err(error) = self.provision(&session).await {
            let message = format!("Switching to {} failed: {error}", quoted(&target.label));
            {
                let mut data = self.data.lock().unwrap();
                data.snapshot.applied_account = None;
                data.switch_failed = true;
                data.snapshot.registration.failed("Account switch failed");
                data.snapshot.account_apply = AccountApply::Failed {
                    error: redact(&message),
                };
            }
            self.record(system_log(&message, "error"));
            return Err(CommandError::SwitchFailed(error));
        }
        Ok(())
    }

    fn auto_connect(&self) -> bool {
        fs::read(self.directory.join("preferences.json"))
            .ok()
            .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
            .and_then(|v| v["autoConnect"].as_bool())
            .unwrap_or(true)
    }

    /// The single connection attempt made at launch. `None` when automatic
    /// connection is disabled or no account has been saved. A saved account that
    /// cannot be read back is reported even when automatic connection is off.
    pub async fn startup(self: &Arc<Self>) -> Option<Result<Outcome, CommandError>> {
        if let Err(error) = crate::account::saved(&self.directory) {
            self.record(system_log(&error.to_string(), "error"));
            return Some(Err(CommandError::Account(error)));
        }
        let settings = self.data.lock().unwrap().settings.clone();
        if !self.auto_connect() || crate::account::load(&self.directory).server.is_empty() {
            return None;
        }
        self.record(system_log("Connecting saved account on launch", "info"));
        Some(
            self.execute(Command::Connect(settings), Caller::Desktop)
                .await,
        )
    }

    async fn stop_engine(&self) {
        self.data.lock().unwrap().generation.clear();
        self.withdraw_queued(" by disconnect");
        if let Some(session) = self.session.lock().await.take() {
            session.shutdown().await;
        }
        {
            let mut data = self.data.lock().unwrap();
            self.disconnected(&mut data, "Engine disconnected");
            data.retire_engine();
        }
        self.publish();
    }
    pub fn is_shutdown(&self) -> bool {
        self.shutting_down.load(Ordering::Acquire)
    }

    pub async fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::Release);
        self.data.lock().unwrap().snapshot.mcp_enabled = false;
        let _operation = self.operations.lock().await;
        self.stop_engine().await;
        self.factory.shutdown().await;
        self.captures.stop();
    }
}

fn busy(snapshot: &Snapshot) -> bool {
    snapshot.pending_dial || snapshot.calls.iter().any(|c| c.state != "ended")
}
