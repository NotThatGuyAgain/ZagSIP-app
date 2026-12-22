mod selection;
mod smoke;
mod theme;
mod views;

#[path = "../desktop/log_directory.rs"]
mod log_directory;

use gpui::{
    div, prelude::*, px, size, App, Bounds, Context, FocusHandle, KeyDownEvent, Task,
    TitlebarOptions, Window, WindowBounds, WindowOptions,
};
#[cfg(feature = "test-fixture")]
use serde_json::json;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use theme::{Palette, ThemeMode};
use zagsip_core::{
    account::{Account, AccountInput, AccountProfile, Accounts, Header},
    bridge::Bridge,
    desktop_view::{
        account_selector, incoming_call_attention, view_model, AttentionRequest, Filter, Rows,
    },
    model::{EngineSettings, Retention, Snapshot},
    registration::{AccountApply, Registration},
    runtime::{
        AccountSaveDisposition, Caller, Command, CommandError, Outcome, Runtime, SwitchDisposition,
        SwitchMode,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Workspace,
    History,
    Settings,
    AiAccess,
}

impl Page {
    pub const ALL: [Page; 4] = [Page::Workspace, Page::History, Page::Settings, Page::AiAccess];

    pub fn label(self) -> &'static str {
        match self {
            Page::Workspace => "Workspace",
            Page::History => "History",
            Page::Settings => "Settings",
            Page::AiAccess => "AI Access",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountConfirm {
    None,
    Duplicate,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldId {
    RawMessage,
    DialNumber,
    LogQuery,
    CallFilter,
    AccountName,
    DisplayName,
    Server,
    Domain,
    Username,
    AuthUsername,
    RegistrationExpiry,
    KeepDays,
    MaxCalls,
    RtpMb,
    Password,
    OutboundProxy,
    TraversalServer,
    TraversalUsername,
    TraversalPassword,
    UserAgent,
    HeaderName(usize),
    HeaderValue(usize),
}

enum Export {
    HistoryJson,
    LogsJson,
    SessionPcap,
    CallPcap(String),
}

impl Export {
    fn file_name(&self) -> &'static str {
        match self {
            Self::HistoryJson => "zagsip-history.json",
            Self::LogsJson => "zagsip-logs.json",
            Self::SessionPcap => "zagsip-session.pcapng",
            Self::CallPcap(_) => "zagsip-call.pcapng",
        }
    }
}

const APPLIED_BANNER_TIME: Duration = Duration::from_secs(4);

impl FieldId {
    /// Secret fields render masked and never reach the clipboard.
    fn is_secret(self) -> bool {
        matches!(self, Self::Password | Self::TraversalPassword)
    }
}

pub const DIRECTION_FILTERS: [(&str, &str); 6] = [
    ("sip", "SIP"),
    ("outbound", "Outbound"),
    ("inbound", "Inbound"),
    ("system", "Events"),
    ("unknown", "Unknown"),
    ("all", "All"),
];

pub const DIALPAD_KEYS: [(&str, &str); 12] = [
    ("1", ""),
    ("2", "ABC"),
    ("3", "DEF"),
    ("4", "GHI"),
    ("5", "JKL"),
    ("6", "MNO"),
    ("7", "PQRS"),
    ("8", "TUV"),
    ("9", "WXYZ"),
    ("*", ""),
    ("0", "+"),
    ("#", ""),
];

#[derive(Clone, Default)]
pub struct AccountForm {
    pub account_id: String,
    pub editing_selected: bool,
    pub confirm: AccountConfirm,
    pub name: String,
    pub display_name: String,
    pub server: String,
    pub domain: String,
    pub username: String,
    pub register_account: bool,
    pub registration_expiry: String,
    pub auth_username: String,
    pub password: String,
    pub has_password: bool,
    pub transport: String,
    pub outbound_proxy: String,
    pub sip_outbound: bool,
    pub media_encryption: String,
    pub media_traversal: String,
    pub traversal_server: String,
    pub traversal_transport: String,
    pub ice_server_kind: String,
    pub traversal_username: String,
    pub traversal_password: String,
    pub has_traversal_password: bool,
    pub headers: Vec<Header>,
    pub user_agent: String,
}

impl Default for AccountConfirm {
    fn default() -> Self {
        Self::None
    }
}

enum UiEvent {
    Snapshot(Snapshot),
    StartupDone(Option<Result<Outcome, CommandError>>),
    CommandDone {
        hangup: bool,
        preference: bool,
        duplicate: bool,
        switch_command: bool,
        connecting: bool,
        saving_and_connecting: bool,
        switching: Option<String>,
        result: Result<Outcome, CommandError>,
        listed: Option<Accounts>,
    },
    Notice {
        text: String,
        is_error: bool,
    },
}

type EventQueue = Arc<Mutex<VecDeque<UiEvent>>>;

fn push_event(queue: &EventQueue, event: UiEvent) {
    if let Ok(mut q) = queue.lock() {
        q.push_back(event);
    }
}

pub struct ZagSipApp {
    pub theme: ThemeMode,
    pub page: Page,
    pub focus: FocusHandle,
    pub active_field: Option<FieldId>,
    selection: selection::Selection,
    /// When the latest account change finished applying. Its banner is transient.
    applied_at: Option<Instant>,
    pub runtime: Arc<Runtime>,
    pub handle: tokio::runtime::Handle,
    queue: EventQueue,
    _poller: Task<()>,

    pub snapshot: Snapshot,
    pub accounts: Accounts,
    pub busy: bool,
    pub hangup_pending: bool,
    pub notice: String,
    pub is_error: bool,
    pub connect_error: String,
    pub auto_connect: bool,
    keep_days: String,
    max_calls: String,
    rtp_mb: String,
    pub discovery: String,
    pub mcp_config: String,
    pub mcp_config_available: bool,
    pub mcp_tools: Vec<String>,

    pub number: String,
    pub query: String,
    pub direction: String,
    pub call_filter: String,
    pub selected_log: String,
    pub switch_prompt_id: String,
    pub switch_prompt_label: String,
    pub account_menu_open: bool,

    pub form: AccountForm,
    pub pending_attention: Option<AttentionRequest>,
    pub attention_requested: bool,
    smoke: Option<smoke::Smoke>,
    smoke_error: Arc<Mutex<Option<String>>>,
    last_smoke_tick: Instant,
    last_tick: Instant,
}

struct InitPayload {
    runtime: Arc<Runtime>,
    handle: tokio::runtime::Handle,
    queue: EventQueue,
    snapshot: Snapshot,
    accounts: Accounts,
    settings: EngineSettings,
    auto_connect: bool,
    discovery: String,
    mcp_config: String,
    mcp_config_available: bool,
    mcp_tools: Vec<String>,
    smoke: Option<smoke::Smoke>,
    smoke_error: Arc<Mutex<Option<String>>>,
}

impl ZagSipApp {
    fn new(init: InitPayload, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let poller = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let keep_going = this
                .update(cx, |app, cx| {
                    app.drain_events(cx);
                })
                .is_ok();
            if !keep_going {
                break;
            }
        });

        let mut app = Self {
            theme: ThemeMode::Dark,
            page: Page::Workspace,
            focus,
            active_field: None,
            selection: selection::Selection::default(),
            applied_at: None,
            runtime: init.runtime,
            handle: init.handle,
            queue: init.queue,
            _poller: poller,
            keep_days: init.snapshot.captures.retention.days.to_string(),
            max_calls: init.snapshot.captures.retention.max_calls.to_string(),
            rtp_mb: init.snapshot.captures.retention.rtp_mb.to_string(),
            snapshot: init.snapshot,
            accounts: Accounts::default(),
            busy: true,
            hangup_pending: false,
            notice: String::new(),
            is_error: false,
            connect_error: String::new(),
            auto_connect: init.auto_connect,
            discovery: init.discovery,
            mcp_config: init.mcp_config,
            mcp_config_available: init.mcp_config_available,
            mcp_tools: init.mcp_tools,
            number: String::new(),
            query: String::new(),
            direction: "sip".into(),
            call_filter: String::new(),
            selected_log: String::new(),
            switch_prompt_id: String::new(),
            switch_prompt_label: String::new(),
            account_menu_open: false,
            form: AccountForm {
                transport: "udp".into(),
                user_agent: init.settings.user_agent,
                ..Default::default()
            },
            pending_attention: None,
            attention_requested: false,
            smoke: init.smoke,
            smoke_error: init.smoke_error,
            last_smoke_tick: Instant::now(),
            last_tick: Instant::now(),
        };
        app.show_accounts(init.accounts, None);
        app
    }

    pub fn palette(&self) -> Palette {
        Palette::for_mode(self.theme)
    }

    pub fn current_filter(&self) -> Filter {
        Filter {
            logs: zagsip_core::query::LogQuery {
                query: self.query.clone(),
                direction: self.direction.clone(),
                call_id: self.call_filter.clone(),
                limit: 1000,
            },
            selected_log: self.selected_log.clone(),
            ..Default::default()
        }
    }

    pub fn rows(&self) -> Rows {
        view_model(&self.snapshot, &self.current_filter())
    }

    pub fn selector(&self) -> zagsip_core::desktop_view::AccountSelector {
        account_selector(&self.snapshot, &self.accounts)
    }

    pub fn has_call(&self, rows: &Rows) -> bool {
        rows.current_call.is_some() || self.snapshot.pending_dial
    }

    pub fn status_badge(&self) -> (&'static str, &'static str) {
        if self.snapshot.engine == "connecting" {
            ("Connecting", "pending")
        } else if self.snapshot.engine != "connected" {
            if !self.connect_error.is_empty() {
                ("Connection failed", "failed")
            } else {
                ("Disconnected", "offline")
            }
        } else {
            match self.snapshot.registration {
                Registration::Disabled => ("Registration disabled", "disabled"),
                Registration::Registered { .. } => ("Registered", "ok"),
                Registration::Failed { .. } => ("Registration failed", "failed"),
                Registration::Unregistered => ("Not registered", "pending"),
                Registration::Offline => ("Not connected", "offline"),
                Registration::Starting => ("Starting engine", "pending"),
                Registration::Registering => ("Registering", "pending"),
            }
        }
    }

    pub fn issue_banner(&self) -> Option<(String, String)> {
        if !self.connect_error.is_empty() {
            Some((
                "Connection failed".into(),
                format!(
                    "{}. Open logs for details, then retry or edit the SIP account.",
                    self.connect_error
                ),
            ))
        } else if let AccountApply::Failed { error } = &self.snapshot.account_apply {
            Some((
                "Account update failed".into(),
                format!("{error}. The account is saved. Retry or edit the account."),
            ))
        } else if let Registration::Failed { reason } = &self.snapshot.registration {
            let detail = if reason.is_empty() {
                "The registrar did not accept the registration"
            } else {
                reason.as_str()
            };
            Some((
                "Registration failed".into(),
                format!("{detail}. The account is saved."),
            ))
        } else {
            None
        }
    }

    pub fn account_apply_text(&self) -> &'static str {
        match self.snapshot.account_apply {
            AccountApply::Unchanged => "",
            AccountApply::Saved => "Account saved for next connection",
            AccountApply::Pending => "Account changes pending",
            AccountApply::Applied if self.applied_at.is_some() => "Account changes applied",
            AccountApply::Applied => "",
            AccountApply::Failed { .. } => "Account update failed",
        }
    }

    pub fn empty_kind(&self, rows: &Rows) -> &'static str {
        if !self.connect_error.is_empty()
            || matches!(self.snapshot.registration, Registration::Failed { .. })
            || matches!(self.snapshot.account_apply, AccountApply::Failed { .. })
        {
            "failed"
        } else if (!self.query.is_empty()
            || !self.call_filter.is_empty()
            || (self.direction != "sip" && self.direction != "all"))
            && rows.total_logs > 0
        {
            "filtered"
        } else if self.snapshot.engine == "offline" {
            if self.snapshot.account.is_empty() {
                "no-account"
            } else {
                "offline"
            }
        } else if self.snapshot.engine == "connecting" {
            "connecting"
        } else {
            "idle"
        }
    }

    fn drain_events(&mut self, cx: &mut Context<Self>) {
        let mut dirty = false;
        let drained: Vec<UiEvent> = {
            if let Ok(mut q) = self.queue.lock() {
                q.drain(..).collect()
            } else {
                Vec::new()
            }
        };
        for event in drained {
            dirty = true;
            match event {
                UiEvent::Snapshot(snapshot) => {
                    if snapshot.revision < self.snapshot.revision {
                        continue;
                    }
                    if let Some(req) = incoming_call_attention(&self.snapshot, &snapshot) {
                        self.pending_attention = Some(req);
                        if req == AttentionRequest::Request {
                            self.attention_requested = true;
                        }
                    }
                    if snapshot.account_apply != AccountApply::Applied {
                        self.applied_at = None;
                    } else if self.snapshot.account_apply != AccountApply::Applied {
                        self.applied_at = Some(Instant::now());
                    }
                    let selected = snapshot.selected_account.as_ref().map(|a| a.id.clone());
                    self.accounts.selected = selected;
                    self.form.editing_selected = self.accounts.is_selected(&self.form.account_id);
                    self.snapshot = snapshot;
                }
                UiEvent::StartupDone(result) => {
                    self.busy = false;
                    if let Some(Err(error)) = result {
                        self.connect_error = error.to_string();
                    }
                }
                UiEvent::CommandDone {
                    hangup,
                    preference,
                    duplicate,
                    switch_command,
                    connecting,
                    saving_and_connecting,
                    switching,
                    result,
                    listed,
                } => {
                    if hangup {
                        self.hangup_pending = false;
                    } else if !preference {
                        self.busy = false;
                    }
                    if let Ok(Outcome::AccountSaved { ref settings, .. }) = result {
                        self.form.user_agent = settings.user_agent.clone();
                    }
                    let stored = match &result {
                        Ok(Outcome::AccountStored { id }) => Some(id.clone()),
                        _ => None,
                    };
                    if let Some(accounts) = listed {
                        let id = self.form.account_id.clone();
                        let gone = !id.is_empty() && !accounts.accounts.iter().any(|a| a.id == id);
                        if (result.is_ok() && !switch_command) || gone {
                            self.show_accounts(accounts, stored);
                        } else {
                            self.form.editing_selected = accounts.is_selected(&self.form.account_id);
                            self.accounts = accounts;
                        }
                    }
                    match result {
                        Ok(value) => {
                            let message = match &value {
                                Outcome::AccountSaved { applied, .. } => match applied {
                                    AccountSaveDisposition::AfterCall => {
                                        "Account saved. Changes will apply after all calls end."
                                    }
                                    AccountSaveDisposition::Now => "Account saved and applied",
                                    AccountSaveDisposition::Saved => "Account saved",
                                },
                                Outcome::AccountStored { .. } if duplicate => "Account duplicated",
                                Outcome::AccountStored { .. } => "Account saved",
                                Outcome::AccountDeleted { disconnected: true } => {
                                    "Account deleted. Engine disconnected."
                                }
                                Outcome::AccountDeleted { .. } => "Account deleted",
                                Outcome::AccountSwitch(disposition) => match disposition {
                                    SwitchDisposition::Selected => {
                                        "Account selected for the next connection"
                                    }
                                    SwitchDisposition::Connected | SwitchDisposition::Applied => {
                                        "Account switched"
                                    }
                                    SwitchDisposition::Queued => {
                                        "Account switch queued until calls end"
                                    }
                                    SwitchDisposition::Canceled => "Account switch canceled",
                                    SwitchDisposition::Unchanged => "",
                                },
                                Outcome::Connected(_) => "Engine connected",
                                Outcome::RegistrationDisabled => "Registration disabled",
                                Outcome::Registering => "Registering again",
                                Outcome::Disconnected => "Engine disconnected",
                                Outcome::LogsCleared => {
                                    "Captured messages cleared. Disk archives remain."
                                }
                                _ => "",
                            };
                            if !message.is_empty() {
                                self.set_notice(message, false);
                            }
                            if let Outcome::Preferences { auto_connect } = value {
                                self.auto_connect = auto_connect;
                            }
                        }
                        Err(error)
                            if connecting
                                || (saving_and_connecting
                                    && matches!(
                                        &error,
                                        CommandError::Engine(_)
                                            | CommandError::EngineExitedDuringStartup
                                            | CommandError::InvalidConfiguration(_)
                                    )) =>
                        {
                            self.connect_error = error.to_string();
                        }
                        Err(CommandError::SwitchDuringCall) if switching.is_some() => {
                            let id = switching.unwrap_or_default();
                            let label = self
                                .accounts
                                .accounts
                                .iter()
                                .find(|a| a.id == id)
                                .map(|a| a.profile.name.clone())
                                .unwrap_or_default();
                            self.switch_prompt_label = label;
                            self.switch_prompt_id = id;
                        }
                        Err(error) => {
                            if preference {
                                self.auto_connect = !self.auto_connect;
                            }
                            self.set_notice(&error.to_string(), true);
                        }
                    }
                }
                UiEvent::Notice { text, is_error } => {
                    self.set_notice(&text, is_error);
                }
            }
        }
        if self
            .applied_at
            .is_some_and(|at| at.elapsed() >= APPLIED_BANNER_TIME)
        {
            self.applied_at = None;
            dirty = true;
        }
        // Tick once per second while any call is live so the duration clock advances smoothly.
        if self.last_tick.elapsed() >= Duration::from_secs(1) {
            self.last_tick = Instant::now();
            if self.snapshot.calls.iter().any(|c| c.state != "ended") {
                dirty = true;
            }
        }
        // Drive --self-test smoke state machine if active.
        if self.smoke.is_some() && self.last_smoke_tick.elapsed() >= Duration::from_millis(120) {
            self.last_smoke_tick = Instant::now();
            if let Some(mut smoke) = self.smoke.take() {
                match smoke.tick(self, cx) {
                    Ok(true) => {
                        cx.quit();
                        return;
                    }
                    Ok(false) => {
                        self.smoke = Some(smoke);
                        dirty = true;
                    }
                    Err(message) => {
                        *self.smoke_error.lock().unwrap() = Some(message);
                        cx.quit();
                        return;
                    }
                }
            }
        }
        if dirty {
            cx.notify();
        }
    }

    pub fn set_notice(&mut self, text: &str, is_error: bool) {
        self.notice = text.to_string();
        self.is_error = is_error;
    }

    pub fn fill_account(&mut self, account: Option<&Account>, selected: bool) {
        let blank = AccountProfile {
            transport: "udp".into(),
            ..Default::default()
        };
        let profile = account.map_or(&blank, |a| &a.profile);
        self.form.account_id = account.map(|a| a.id.clone()).unwrap_or_default();
        self.form.editing_selected = selected;
        self.form.confirm = AccountConfirm::None;
        self.form.name = profile.name.clone();
        self.form.display_name = profile.display_name.clone();
        self.form.server = profile.server.clone();
        self.form.domain = profile.domain.clone();
        self.form.username = profile.username.clone();
        self.form.register_account = profile.register_account;
        self.form.registration_expiry = profile.registration_expiry_seconds.to_string();
        self.form.auth_username = profile.auth_username.clone();
        self.form.transport = if profile.transport.is_empty() {
            "udp".into()
        } else {
            profile.transport.clone()
        };
        self.form.outbound_proxy = profile.outbound_proxy.clone();
        self.form.sip_outbound = profile.sip_outbound;
        self.form.password.clear();
        self.form.has_password = profile.has_password;
        self.form.media_encryption = profile.media_encryption.clone();
        self.form.media_traversal = profile.media_traversal.clone();
        self.form.traversal_server = profile.traversal_server.clone();
        self.form.traversal_transport = profile.traversal_transport.clone();
        self.form.ice_server_kind = profile.ice_server_kind.clone();
        self.form.traversal_username = profile.traversal_username.clone();
        self.form.traversal_password.clear();
        self.form.has_traversal_password = profile.has_traversal_password;
        self.form.headers = profile.headers.clone();
    }

    pub fn show_accounts(&mut self, accounts: Accounts, prefer: Option<String>) {
        let exists = |id: &str| accounts.accounts.iter().any(|a| a.id == id);
        let shown = prefer
            .filter(|id| exists(id))
            .or_else(|| Some(self.form.account_id.clone()).filter(|id| exists(id)))
            .or_else(|| accounts.selected.clone().filter(|id| exists(id)))
            .or_else(|| accounts.accounts.first().map(|a| a.id.clone()));
        let account = shown
            .as_deref()
            .and_then(|id| accounts.accounts.iter().find(|a| a.id == id))
            .cloned();
        let selected = account
            .as_ref()
            .is_some_and(|a| accounts.is_selected(&a.id));
        self.accounts = accounts;
        self.fill_account(account.as_ref(), selected);
    }

    pub fn submit(&mut self, command: Command, cx: &mut Context<Self>) {
        let hangup = matches!(command, Command::Hangup { .. });
        let account_change = matches!(
            command,
            Command::SaveAccount { .. }
                | Command::CreateAccount { .. }
                | Command::DuplicateAccount { .. }
                | Command::DeleteAccount { .. }
                | Command::SwitchAccount { .. }
        );
        let duplicate = matches!(command, Command::DuplicateAccount { .. });
        let switch_command = matches!(command, Command::SwitchAccount { .. });
        let switching = match &command {
            Command::SwitchAccount {
                account_id,
                mode: SwitchMode::IfIdle,
                ..
            } => Some(account_id.clone()),
            _ => None,
        };
        let preference = matches!(command, Command::SetAutoConnect { .. });
        let grant = matches!(command, Command::SetMcp { .. });
        let connecting = matches!(command, Command::Connect(_) | Command::Retry);
        let saving_and_connecting = matches!(command, Command::SaveAccount { connect: true, .. })
            && self.snapshot.engine == "offline";

        if hangup {
            if self.hangup_pending {
                return;
            }
            self.hangup_pending = true;
        } else if !preference {
            if self.busy && !grant {
                return;
            }
            self.busy = true;
        }
        if connecting || matches!(command, Command::Disconnect | Command::SaveAccount { .. }) {
            self.connect_error.clear();
        }
        cx.notify();

        let runtime = self.runtime.clone();
        let queue = self.queue.clone();
        self.handle.spawn(async move {
            let result = runtime.execute(command, Caller::Desktop).await;
            let listed = if account_change {
                match runtime.execute(Command::Accounts, Caller::Desktop).await {
                    Ok(Outcome::Accounts(accounts)) => Some(accounts),
                    _ => None,
                }
            } else {
                None
            };
            push_event(
                &queue,
                UiEvent::CommandDone {
                    hangup,
                    preference,
                    duplicate,
                    switch_command,
                    connecting,
                    saving_and_connecting,
                    switching,
                    result,
                    listed,
                },
            );
        });
    }

    pub fn save_account(&mut self, cx: &mut Context<Self>) {
        let settings = EngineSettings {
            user_agent: self.form.user_agent.clone(),
        };
        if let Err(error) = settings.validate() {
            self.set_notice(&error, true);
            cx.notify();
            return;
        }
        let id = Some(self.form.account_id.clone()).filter(|s| !s.is_empty());
        let Ok(expiry) = self.form.registration_expiry.trim().parse::<u32>() else {
            self.set_notice(
                "Requested registration expiry must be 1 to 86400 seconds",
                true,
            );
            cx.notify();
            return;
        };
        let input = AccountInput {
            id: id.clone(),
            profile: AccountProfile {
                name: self.form.name.clone(),
                display_name: self.form.display_name.clone(),
                server: self.form.server.clone(),
                domain: self.form.domain.clone(),
                username: self.form.username.clone(),
                register_account: self.form.register_account,
                registration_expiry_seconds: expiry,
                auth_username: self.form.auth_username.clone(),
                transport: self.form.transport.clone(),
                outbound_proxy: self.form.outbound_proxy.clone(),
                sip_outbound: self.form.sip_outbound,
                headers: self.form.headers.clone(),
                has_password: self.form.has_password,
                media_encryption: self.form.media_encryption.clone(),
                media_traversal: self.form.media_traversal.clone(),
                traversal_server: self.form.traversal_server.trim().into(),
                traversal_transport: self.form.traversal_transport.clone(),
                ice_server_kind: self.form.ice_server_kind.clone(),
                traversal_username: self.form.traversal_username.clone(),
                has_traversal_password: self.form.has_traversal_password,
            },
            password: self.form.password.clone(),
            traversal_password: self.form.traversal_password.clone(),
        };
        let first = self.accounts.accounts.is_empty();
        let command = if id.is_none() && !first {
            Command::CreateAccount { input }
        } else {
            Command::SaveAccount {
                input,
                engine_settings: Some(settings),
                connect: true,
            }
        };
        self.submit(command, cx);
    }

    pub fn switch_account(
        &mut self,
        account_id: String,
        after_calls: bool,
        connect: bool,
        cx: &mut Context<Self>,
    ) {
        self.switch_prompt_id.clear();
        self.account_menu_open = false;
        self.submit(
            Command::SwitchAccount {
                account_id,
                mode: if after_calls {
                    SwitchMode::AfterCallsEnd
                } else {
                    SwitchMode::IfIdle
                },
                connect,
            },
            cx,
        );
    }

    pub fn copy_text(&mut self, value: String, cx: &mut Context<Self>) {
        match arboard::Clipboard::new().and_then(|mut c| c.set_text(value)) {
            Ok(()) => self.set_notice("Copied to clipboard", false),
            Err(e) => self.set_notice(&format!("Cannot copy: {e}"), true),
        }
        cx.notify();
    }

    pub fn open_logs(&mut self) {
        let directory = self.snapshot.log_directory.clone();
        let queue = self.queue.clone();
        self.handle.spawn(async move {
            if let Err(error) = log_directory::open(directory).await {
                push_event(
                    &queue,
                    UiEvent::Notice {
                        text: error,
                        is_error: true,
                    },
                );
            }
        });
    }

    fn export_data(&self, export: Export, cx: &mut Context<Self>) {
        // A synchronous modal dialog can re-enter GPUI while the view is borrowed.
        let picker = cx.prompt_for_new_path(Path::new(""), Some(export.file_name()));
        self.export_when_ready(export, async move {
            picker
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())
        });
    }

    fn export_when_ready(
        &self,
        export: Export,
        destination: impl std::future::Future<Output = Result<Option<PathBuf>, String>> + Send + 'static,
    ) {
        let pcap = matches!(export, Export::SessionPcap | Export::CallPcap(_));
        let command = match export {
            Export::HistoryJson => Command::History,
            Export::LogsJson | Export::SessionPcap => Command::Logs(self.current_filter().logs),
            Export::CallPcap(call_id) => Command::CallMessages { call_id },
        };
        let runtime = self.runtime.clone();
        let queue = self.queue.clone();
        self.handle.spawn(async move {
            let result = async {
                let Some(path) = destination.await? else {
                    return Ok(None);
                };
                let bytes = match runtime
                    .execute(command, Caller::Desktop)
                    .await
                    .map_err(|e| e.to_string())?
                {
                    Outcome::History(calls) => serde_json::to_vec_pretty(&calls),
                    Outcome::Logs(logs) if pcap => {
                        return tokio::task::spawn_blocking(move || {
                            zagsip_core::pcapng::save(&path, &logs).map(|()| Some(path))
                        })
                        .await
                        .map_err(|e| e.to_string())?
                        .map_err(|e| e.to_string());
                    }
                    Outcome::Logs(logs) => serde_json::to_vec_pretty(&logs),
                    _ => return Err("Unexpected export result".to_owned()),
                }
                .map_err(|e| e.to_string())?;
                tokio::fs::write(&path, bytes)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Some(path))
            }
            .await;
            let (text, is_error) = match result {
                Ok(Some(path)) => (format!("Export saved to {}", path.display()), false),
                Ok(None) => return,
                Err(error) => (format!("Cannot export: {error}"), true),
            };
            push_event(&queue, UiEvent::Notice { text, is_error });
        });
    }

    pub fn press_key(&mut self, digit: &str, cx: &mut Context<Self>) {
        let state = self
            .rows()
            .current_call
            .map(|c| c.state)
            .unwrap_or_default();
        if state == "active" || state == "held" {
            self.submit(
                Command::Dtmf {
                    call_id: None,
                    digits: digit.to_string(),
                },
                cx,
            );
        } else {
            self.number.push_str(digit);
            cx.notify();
        }
    }

    pub fn focus_field(&mut self, field: FieldId, window: &mut Window, cx: &mut Context<Self>) {
        self.active_field = Some(field);
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn save_retention(&mut self, cx: &mut Context<Self>) {
        let retention = Retention {
            days: self.keep_days.trim().parse().unwrap_or_default(),
            max_calls: self.max_calls.trim().parse().unwrap_or_default(),
            rtp_mb: self.rtp_mb.trim().parse().unwrap_or_default(),
        };
        if let Err(message) = retention.validate() {
            self.set_notice(&message, true);
            cx.notify();
            return;
        }
        // Keep the call controls available while the worker prunes old captures.
        let runtime = self.runtime.clone();
        let queue = self.queue.clone();
        self.handle.spawn(async move {
            let result = runtime
                .execute(Command::SetRetention(retention), Caller::Desktop)
                .await;
            push_event(
                &queue,
                UiEvent::Notice {
                    is_error: result.is_err(),
                    text: match result {
                        Ok(_) => "Capture retention saved".into(),
                        Err(error) => error.to_string(),
                    },
                },
            );
        });
    }

    fn field_mut(&mut self, field: FieldId) -> Option<&mut String> {
        match field {
            FieldId::RawMessage => None,
            FieldId::KeepDays => Some(&mut self.keep_days),
            FieldId::MaxCalls => Some(&mut self.max_calls),
            FieldId::RtpMb => Some(&mut self.rtp_mb),
            FieldId::DialNumber => Some(&mut self.number),
            FieldId::LogQuery => Some(&mut self.query),
            FieldId::CallFilter => Some(&mut self.call_filter),
            FieldId::AccountName => Some(&mut self.form.name),
            FieldId::DisplayName => Some(&mut self.form.display_name),
            FieldId::Server => Some(&mut self.form.server),
            FieldId::Domain => Some(&mut self.form.domain),
            FieldId::Username => Some(&mut self.form.username),
            FieldId::RegistrationExpiry => Some(&mut self.form.registration_expiry),
            FieldId::AuthUsername => Some(&mut self.form.auth_username),
            FieldId::Password => Some(&mut self.form.password),
            FieldId::OutboundProxy => Some(&mut self.form.outbound_proxy),
            FieldId::TraversalServer => Some(&mut self.form.traversal_server),
            FieldId::TraversalUsername => Some(&mut self.form.traversal_username),
            FieldId::TraversalPassword => Some(&mut self.form.traversal_password),
            FieldId::UserAgent => Some(&mut self.form.user_agent),
            FieldId::HeaderName(i) => self.form.headers.get_mut(i).map(|h| &mut h.name),
            FieldId::HeaderValue(i) => self.form.headers.get_mut(i).map(|h| &mut h.value),
        }
    }

    pub fn field_value(&self, field: FieldId) -> &str {
        match field {
            FieldId::RawMessage => self
                .snapshot
                .logs
                .iter()
                .find(|log| log.id == self.selected_log)
                .map_or("", |log| log.raw.as_str()),
            FieldId::KeepDays => &self.keep_days,
            FieldId::MaxCalls => &self.max_calls,
            FieldId::RtpMb => &self.rtp_mb,
            FieldId::DialNumber => &self.number,
            FieldId::LogQuery => &self.query,
            FieldId::CallFilter => &self.call_filter,
            FieldId::AccountName => &self.form.name,
            FieldId::DisplayName => &self.form.display_name,
            FieldId::Server => &self.form.server,
            FieldId::Domain => &self.form.domain,
            FieldId::Username => &self.form.username,
            FieldId::RegistrationExpiry => &self.form.registration_expiry,
            FieldId::AuthUsername => &self.form.auth_username,
            FieldId::Password => &self.form.password,
            FieldId::OutboundProxy => &self.form.outbound_proxy,
            FieldId::TraversalServer => &self.form.traversal_server,
            FieldId::TraversalUsername => &self.form.traversal_username,
            FieldId::TraversalPassword => &self.form.traversal_password,
            FieldId::UserAgent => &self.form.user_agent,
            FieldId::HeaderName(i) => self
                .form
                .headers
                .get(i)
                .map(|h| h.name.as_str())
                .unwrap_or(""),
            FieldId::HeaderValue(i) => self
                .form
                .headers
                .get(i)
                .map(|h| h.value.as_str())
                .unwrap_or(""),
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.handle_key(&event.keystroke, cx);
    }

    fn handle_key(&mut self, ks: &gpui::Keystroke, cx: &mut Context<Self>) {
        let Some(field) = self.active_field else {
            return;
        };
        let cmd = ks.modifiers.control || ks.modifiers.platform;

        if ks.key == "escape" {
            self.active_field = None;
            cx.notify();
            return;
        }
        if ks.key == "enter" {
            if field == FieldId::DialNumber {
                let rows = self.rows();
                if !self.has_call(&rows)
                    && self.snapshot.engine == "connected"
                    && !self.number.trim().is_empty()
                {
                    let target = self.number.clone();
                    self.submit(
                        Command::Dial {
                            target,
                            account_id: None,
                        },
                        cx,
                    );
                }
            }
            return;
        }
        let mut selection = self.selection;
        let key = ks.key.as_str();
        match key {
            "a" if cmd => selection.select_all(self.field_value(field)),
            "c" if cmd => {
                if let Some(value) = self.selected_text() {
                    self.copy_text(value.to_owned(), cx);
                }
                return;
            }
            "left" | "right" | "home" | "end" => {
                selection.navigate(self.field_value(field), key, ks.modifiers.shift);
            }
            _ => {
                let Some(buf) = self.field_mut(field) else {
                    return;
                };
                match key {
                    "v" if cmd => {
                        let Ok(mut value) =
                            arboard::Clipboard::new().and_then(|mut c| c.get_text())
                        else {
                            return;
                        };
                        value.retain(|ch| ch != '\r' && ch != '\n');
                        selection.replace(buf, &value);
                    }
                    "u" | "backspace" if cmd => {
                        selection.select_all(buf);
                        selection.replace(buf, "");
                    }
                    "backspace" | "delete" => {
                        if selection.range(buf).is_empty() {
                            let direction = if key == "backspace" { "left" } else { "right" };
                            selection.navigate(buf, direction, true);
                        }
                        selection.replace(buf, "");
                    }
                    _ if !cmd && !ks.modifiers.alt => {
                        if let Some(value) = ks
                            .key_char
                            .as_ref()
                            .filter(|s| !s.chars().any(char::is_control))
                        {
                            selection.replace(buf, value);
                        }
                    }
                    _ => return,
                }
            }
        }
        self.selection = selection;
        cx.notify();
    }

    fn selected_text(&self) -> Option<&str> {
        let field = self.active_field?;
        if field.is_secret() {
            return None;
        }
        let text = self.field_value(field);
        let range = self.selection.range(text);
        (!range.is_empty()).then(|| &text[range])
    }
}

impl Render for ZagSipApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(req) = self.pending_attention.take() {
            if req == AttentionRequest::Request {
                window.request_attention();
            }
        }
        let p = self.palette();
        let rows = self.rows();
        let page = self.page;
        if self.active_field == Some(FieldId::RawMessage)
            && rows.selected_log.as_ref().is_none_or(|log| log.id != self.selected_log)
        {
            self.active_field = None;
        }
        let show_call_bar = page != Page::Workspace && self.has_call(&rows);

        div()
            .id("zagsip-root")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .size_full()
            .bg(p.bg)
            .text_color(p.text)
            .child(self.render_header(p, &rows, cx))
            .child(self.render_banners(p, &rows, cx))
            .child(match page {
                Page::Workspace => self.render_workspace(p, &rows, window, cx).into_any_element(),
                Page::History => self.render_history(p, &rows, cx).into_any_element(),
                Page::Settings => self.render_settings(p, window, cx).into_any_element(),
                Page::AiAccess => self.render_ai_access(p, cx).into_any_element(),
            })
            .when(show_call_bar, |el| el.child(self.render_call_bar(p, &rows, cx)))
    }
}

fn data_directory() -> Result<PathBuf, String> {
    if cfg!(windows) {
        Ok(
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?)
                .join("com.zagsip.desktop"),
        )
    } else if cfg!(target_os = "macos") {
        Ok(PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set")?)
            .join("Library/Application Support/com.zagsip.desktop"))
    } else {
        Ok(std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")
            })
            .join("com.zagsip.desktop"))
    }
}

pub fn run() -> Result<(), String> {
    let arguments: Vec<String> = std::env::args().collect();
    let self_test = arguments.iter().position(|s| s == "--self-test").map(|i| {
        arguments
            .get(i + 1)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("artifacts/native-smoke"))
    });
    let fixture_intents = arguments.iter().any(|arg| arg == "--fixture-intents");
    let directory = if let Some(output) = &self_test {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(output)
            .join(format!("runtime-gpui-{}", std::process::id()))
    } else {
        data_directory()?
    };

    let (factory, smoke_actions): (
        Arc<dyn zagsip_core::baresip::EngineFactory>,
        Option<Box<dyn Fn(smoke::FixtureAction)>>,
    ) = if fixture_intents {
        if self_test.is_none() {
            return Err("Fixture intents require an isolated --self-test profile".into());
        }
        #[cfg(feature = "test-fixture")]
        {
            let factory = Arc::new(zagsip_core::baresip::fixture::Fixture::default());
            let incoming = factory.clone();
            (
                factory as Arc<dyn zagsip_core::baresip::EngineFactory>,
                Some(Box::new(move |action| match action {
                    smoke::FixtureAction::Ring => incoming.emit(
                        zagsip_core::baresip::EngineEvent::Message(json!({
                            "type": "CALL_INCOMING",
                            "id": format!("smoke-incoming-{}", uuid::Uuid::new_v4()),
                            "peeruri": "sip:205@example.test",
                            "direction": "incoming",
                            "param": ""
                        })),
                    ),
                    smoke::FixtureAction::RejectNextStart => incoming
                        .reject_next_start
                        .store(true, std::sync::atomic::Ordering::Release),
                })),
            )
        }
        #[cfg(not(feature = "test-fixture"))]
        {
            return Err("Build with test-fixture for fixture UI verification".into());
        }
    } else {
        (zagsip_core::baresip::default_factory(), None)
    };

    let executor = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    let queue: EventQueue = Arc::new(Mutex::new(VecDeque::new()));
    let snap_queue = queue.clone();

    let runtime = executor.block_on(Runtime::new_with_factory(
        directory.clone(),
        move |snapshot| {
            push_event(&snap_queue, UiEvent::Snapshot(snapshot));
        },
        factory,
    ))?;
    let mut bridge = executor.block_on(Bridge::start(Arc::downgrade(&runtime), directory))?;
    let discovery = bridge.discovery_path().to_string_lossy().into_owned();
    let mcp_tools: Vec<String> = Command::CATALOG
        .iter()
        .filter_map(|info| info.tool)
        .map(str::to_string)
        .collect();

    let Outcome::Settings(settings) = executor
        .block_on(runtime.execute(Command::Settings, Caller::Desktop))
        .map_err(|e| e.to_string())?
    else {
        return Err("Unexpected settings result".into());
    };
    let accounts = match executor.block_on(runtime.execute(Command::Accounts, Caller::Desktop)) {
        Ok(Outcome::Accounts(accounts)) => accounts,
        _ => Accounts::default(),
    };
    let Outcome::Preferences { auto_connect } = executor
        .block_on(runtime.execute(Command::Preferences, Caller::Desktop))
        .map_err(|e| e.to_string())?
    else {
        return Err("Unexpected preferences result".into());
    };
    let (mcp_config_available, mcp_config) = match bridge.client_configuration(None) {
        Ok(config) => (true, serde_json::to_string_pretty(&config).unwrap_or_default()),
        Err(error) => (false, error),
    };

    let smoke_error = Arc::new(Mutex::new(None));
    let smoke = if let Some(output) = self_test {
        Some(smoke::Smoke::new(output, fixture_intents, smoke_actions)?)
    } else {
        None
    };

    // Kick off initial startup connection attempt in background.
    let startup_rt = runtime.clone();
    let startup_q = queue.clone();
    executor.spawn(async move {
        let result = startup_rt.startup().await;
        push_event(&startup_q, UiEvent::StartupDone(result));
    });

    let init = InitPayload {
        snapshot: runtime.snapshot(),
        runtime: runtime.clone(),
        handle: executor.handle().clone(),
        queue,
        accounts,
        settings,
        auto_connect,
        discovery,
        mcp_config,
        mcp_config_available,
        mcp_tools,
        smoke,
        smoke_error: smoke_error.clone(),
    };

    let mut init_slot = Some(init);
    gpui_ce_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1140.0), px(740.0)), cx);
        let init = init_slot.take().expect("init payload");
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(920.0), px(640.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("ZagSIP".into()),
                    ..Default::default()
                }),
                app_id: Some("com.zagsip.desktop".into()),
                ..Default::default()
            },
            |window, cx| {
                window.set_window_title("ZagSIP");
                cx.new(|cx| ZagSipApp::new(init, cx))
            },
        )
        .expect("open ZagSIP GPUI window");
        cx.activate(true);
    });

    executor.block_on(bridge.shutdown());
    executor.block_on(runtime.shutdown());
    if let Some(error) = smoke_error.lock().unwrap().take() {
        return Err(error);
    }
    Ok(())
}
