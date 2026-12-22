//! GPUI desktop screen and callback verification.
//! Uses an isolated profile and optional intent fixture, matching desktop/smoke.rs.

use super::{Page, ZagSipApp};
use gpui::Context;
use serde_json::json;
use std::{fs, path::PathBuf};
use zagsip_core::{
    account::Header,
    registration::{AccountApply, Registration},
    runtime::Command,
};

pub(super) enum FixtureAction {
    Ring,
    RejectNextStart,
}

#[derive(Debug)]
enum Step {
    Connect,
    Connected,
    Incoming,
    IncomingBar,
    Declined,
    IncomingAgain,
    Answered,
    IncomingEnded,
    Active,
    Selected,
    Muted,
    Held,
    Resumed,
    Dtmf,
    Deferred,
    HangupFromPage,
    Ended,
    InspectorFilters,
    LogsSaved(Vec<String>),
    HistorySaved,
    PcapSaved,
    Enabled,
    Disabled,
    Capture(usize),
    AccountRejected,
    AccountRecovered,
    RegistrationRejected,
    RegistrationRecovered,
    RetryConnected,
    RetriedConnected,
    Disconnect,
    Reconnected,
    DisconnectedAgain,
    Offline,
    SaveConnectionRejected,
    LogOpenRejected,
    Done,
}

pub(super) struct Smoke {
    step: Step,
    ticks: u32,
    fixture: bool,
    output: PathBuf,
    actions: Option<Box<dyn Fn(FixtureAction)>>,
}

impl Smoke {
    pub(super) fn new(
        output: PathBuf,
        fixture: bool,
        actions: Option<Box<dyn Fn(FixtureAction)>>,
    ) -> Result<Self, String> {
        fs::create_dir_all(&output).map_err(|e| e.to_string())?;
        Ok(Self {
            step: if fixture {
                Step::Connect
            } else {
                Step::Capture(0)
            },
            ticks: 0,
            fixture,
            output,
            actions,
        })
    }

    pub(super) fn tick(
        &mut self,
        app: &mut ZagSipApp,
        cx: &mut Context<ZagSipApp>,
    ) -> Result<bool, String> {
        self.ticks += 1;
        if self.ticks > 120 {
            return Err(format!("GPUI smoke timed out at {:?}", self.step));
        }
        if app.is_error
            && !app.notice.is_empty()
            && !matches!(
                self.step,
                Step::AccountRejected | Step::SaveConnectionRejected | Step::LogOpenRejected
            )
        {
            return Err(app.notice.clone());
        }
        if app.busy {
            return Ok(false);
        }

        let rows = app.rows();
        let active_id = rows
            .current_call
            .as_ref()
            .map(|c| c.id.clone())
            .unwrap_or_default();
        let active_state = rows
            .current_call
            .as_ref()
            .map(|c| c.state.clone())
            .unwrap_or_default();
        let active_incoming = rows.current_call.as_ref().is_some_and(|c| c.incoming);
        let active_muted = rows.current_call.as_ref().is_some_and(|c| c.muted);
        let account_pending = matches!(app.snapshot.account_apply, AccountApply::Pending);

        match self.step {
            Step::Connect => {
                if app.direction != "sip" {
                    return Err("Inspector did not default to SIP traffic".into());
                }
                if !app.snapshot.account.is_empty() || rows.total_logs != 0 {
                    return Err("Isolated smoke profile already contained an account".into());
                }
                app.form.server = "127.0.0.1:9".into();
                app.form.username = "test-user".into();
                app.active_field = Some(super::FieldId::Username);
                app.handle_key(&gpui::Keystroke::parse("ctrl-a").unwrap(), cx);
                if app.selected_text() != Some("test-user") {
                    return Err("Select all did not select the SIP username for copying".into());
                }
                app.handle_key(&gpui::Keystroke::parse("backspace").unwrap(), cx);
                if !app.form.username.is_empty() {
                    return Err("Deleting the selected username left text behind".into());
                }
                app.active_field = None;
                app.form.username = "smoke".into();
                app.form.display_name = "Native test".into();
                app.form.password = "smoke-only-password".into();
                app.form.media_encryption = "optional".into();
                app.form.media_traversal = "turn".into();
                app.form.traversal_server = "127.0.0.1:3478".into();
                app.form.traversal_username = "relay".into();
                app.form.traversal_password = "smoke-only-relay".into();
                for field in [
                    super::FieldId::Password,
                    super::FieldId::TraversalPassword,
                ] {
                    app.active_field = Some(field);
                    app.handle_key(&gpui::Keystroke::parse("ctrl-a").unwrap(), cx);
                    if app.selected_text().is_some() {
                        return Err("Password selection exposed a clipboard value".into());
                    }
                }
                app.active_field = None;
                app.form.headers.push(Header {
                    name: "X-Smoke".into(),
                    value: "first value".into(),
                });
                app.form.headers.push(Header {
                    name: String::new(),
                    value: String::new(),
                });
                app.form.headers.remove(1);
                if app.form.headers.len() != 1 {
                    return Err("Header editor add/remove failed".into());
                }
                app.save_account(cx);
                self.step = Step::Connected;
            }
            Step::Connected if app.snapshot.engine == "connected" => {
                if !app.form.password.is_empty() || !app.form.has_password {
                    return Err("Saved account did not clear the password field".into());
                }
                if !app.form.traversal_password.is_empty()
                    || !app.form.has_traversal_password
                    || app.form.media_traversal != "turn"
                {
                    return Err("Saved TURN settings did not clear the password field".into());
                }
                if app.form.media_encryption != "optional" {
                    return Err("Saved account lost its audio encryption setting".into());
                }
                self.actions
                    .as_ref()
                    .ok_or("Incoming call fixture is unavailable")?(
                    FixtureAction::Ring
                );
                self.step = Step::Incoming;
            }
            Step::Incoming if active_incoming && active_state == "ringing" => {
                if !app.attention_requested {
                    return Err("Incoming ringing call did not request window attention".into());
                }
                app.page = Page::Settings;
                cx.notify();
                self.step = Step::IncomingBar;
            }
            Step::IncomingBar => {
                // Decline must bypass unrelated UI activity, like Hang up.
                app.busy = true;
                app.submit(Command::Hangup { call_id: None }, cx);
                app.busy = false;
                self.step = Step::Declined;
            }
            Step::Declined if active_id.is_empty() => {
                app.page = Page::Workspace;
                cx.notify();
                self.actions.as_ref().unwrap()(FixtureAction::Ring);
                self.step = Step::IncomingAgain;
            }
            Step::IncomingAgain if active_incoming && active_state == "ringing" => {
                app.submit(Command::Answer { call_id: None }, cx);
                self.step = Step::Answered;
            }
            Step::Answered if active_state == "active" => {
                app.submit(Command::Hangup { call_id: None }, cx);
                self.step = Step::IncomingEnded;
            }
            Step::IncomingEnded if active_id.is_empty() => {
                app.press_key("1", cx);
                app.press_key("2", cx);
                if app.number != "12" {
                    return Err("Keypad did not update the dial target".into());
                }
                let target = app.number.clone();
                app.submit(
                    Command::Dial {
                        target,
                        account_id: None,
                    },
                    cx,
                );
                self.step = Step::Active;
            }
            Step::Active if active_state == "active" => {
                app.submit(
                    Command::SelectCall {
                        call_id: Some(active_id.clone()),
                    },
                    cx,
                );
                self.step = Step::Selected;
            }
            Step::Selected => {
                app.submit(Command::ToggleMute { call_id: None }, cx);
                self.step = Step::Muted;
            }
            Step::Muted if active_muted => {
                app.submit(Command::ToggleHold { call_id: None }, cx);
                self.step = Step::Held;
            }
            Step::Held if active_state == "held" => {
                app.submit(Command::ToggleHold { call_id: None }, cx);
                self.step = Step::Resumed;
            }
            Step::Resumed if active_state == "active" => {
                app.press_key("3", cx); // Established-call keypad sends DTMF.
                self.step = Step::Dtmf;
            }
            Step::Dtmf => {
                app.form.display_name = "Updated native test".into();
                if let Some(h) = app.form.headers.first_mut() {
                    h.value = "100% = new value".into();
                }
                app.save_account(cx);
                self.step = Step::Deferred;
            }
            Step::Deferred if account_pending => {
                app.page = Page::Settings;
                cx.notify();
                self.step = Step::HangupFromPage;
            }
            Step::HangupFromPage => {
                // Emergency hangup must still execute while busy.
                app.busy = true;
                app.submit(Command::Hangup { call_id: None }, cx);
                app.busy = false;
                self.step = Step::Ended;
            }
            Step::Ended if active_id.is_empty() && !account_pending => {
                if app.snapshot.engine != "connected" {
                    return Err("Account update disconnected the engine".into());
                }
                if rows.logs.iter().any(|l| l.dir != "IN" && l.dir != "OUT") {
                    return Err("Default inspector included app events".into());
                }
                app.direction = "all".into();
                let all_rows = app.rows();
                let event = all_rows
                    .logs
                    .iter()
                    .find(|l| l.dir == "SYS")
                    .ok_or("All messages did not reveal app events")?;
                app.selected_log = event.id.clone();
                app.direction = "sip".into();
                let sip_rows = app.rows();
                let resolved_id = sip_rows
                    .selected_log
                    .as_ref()
                    .map(|l| l.id.as_str())
                    .unwrap_or("");
                if sip_rows.logs.iter().all(|l| l.id != resolved_id) {
                    return Err("Inspector did not replace the hidden event selection".into());
                }
                app.page = Page::Workspace;
                cx.notify();
                self.step = Step::InspectorFilters;
            }
            Step::InspectorFilters => {
                app.direction = "outbound".into();
                app.query = "INVITE".into();
                let filtered = app.rows();
                let log = filtered
                    .logs
                    .first()
                    .ok_or("Inspector did not show the captured INVITE")?;
                app.selected_log = log.id.clone();
                let sel = app.rows().selected_log;
                if !sel.as_ref().is_some_and(|l| l.raw.contains("INVITE")) {
                    return Err("Inspector selection did not load the raw message".into());
                }
                app.active_field = Some(super::FieldId::RawMessage);
                app.handle_key(&gpui::Keystroke::parse("ctrl-a").unwrap(), cx);
                app.handle_key(&gpui::Keystroke::parse("delete").unwrap(), cx);
                if app.selected_text() != sel.as_ref().map(|log| log.raw.as_str()) {
                    return Err("Raw message selection was missing or editable".into());
                }
                app.active_field = None;
                app.notice.clear();
                app.export_when_ready(
                    super::Export::LogsJson,
                    std::future::ready(Ok(Some(self.output.join("logs.json")))),
                );
                app.call_filter = "no-matching-call".into();
                let empty = app.rows();
                if !empty.logs.is_empty() || empty.selected_log.is_some() {
                    return Err("Inspector retained a message outside the filters".into());
                }
                app.query.clear();
                app.direction = "sip".into();
                app.call_filter.clear();
                self.step =
                    Step::LogsSaved(filtered.logs.into_iter().rev().map(|log| log.id).collect());
            }
            Step::LogsSaved(ref expected) if app.notice.starts_with("Export saved") => {
                let bytes = fs::read(self.output.join("logs.json")).map_err(|e| e.to_string())?;
                let logs: Vec<zagsip_core::model::SipLog> =
                    serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                if !logs.iter().map(|log| &log.id).eq(expected) {
                    return Err("JSON export lost the inspector filters or log order".into());
                }
                app.notice.clear();
                app.export_when_ready(
                    super::Export::HistoryJson,
                    std::future::ready(Ok(Some(self.output.join("history.json")))),
                );
                self.step = Step::HistorySaved;
            }
            Step::HistorySaved if app.notice.starts_with("Export saved") => {
                let bytes =
                    fs::read(self.output.join("history.json")).map_err(|e| e.to_string())?;
                let calls: Vec<zagsip_core::model::Call> =
                    serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                if calls.is_empty()
                    || !calls
                        .iter()
                        .map(|c| &c.id)
                        .eq(rows.calls.iter().map(|c| &c.id))
                {
                    return Err("JSON export lost call history".into());
                }
                app.notice.clear();
                app.export_when_ready(
                    super::Export::CallPcap(calls[0].id.clone()),
                    std::future::ready(Ok(Some(self.output.join("call.pcapng")))),
                );
                self.step = Step::PcapSaved;
            }
            Step::PcapSaved if app.notice.starts_with("Export saved") => {
                let bytes =
                    fs::read(self.output.join("call.pcapng")).map_err(|e| e.to_string())?;
                if !bytes.starts_with(&[0x0a, 0x0d, 0x0d, 0x0a]) {
                    return Err("Call export is not a pcapng file".into());
                }
                app.submit(Command::SetMcp { enabled: true }, cx);
                self.step = Step::Enabled;
            }
            Step::Enabled if app.snapshot.mcp_enabled => {
                app.submit(Command::SetMcp { enabled: false }, cx);
                self.step = Step::Disabled;
            }
            Step::Disabled if !app.snapshot.mcp_enabled => {
                app.notice.clear();
                app.page = Page::Workspace;
                cx.notify();
                self.step = Step::Capture(0);
            }
            Step::Capture(page_idx) => {
                if page_idx < Page::ALL.len() - 1 {
                    app.page = Page::ALL[page_idx + 1];
                    cx.notify();
                    self.step = Step::Capture(page_idx + 1);
                } else if self.fixture {
                    app.form.headers = vec![Header {
                        name: "X-Fail".into(),
                        value: "value".into(),
                    }];
                    app.save_account(cx);
                    self.step = Step::AccountRejected;
                } else {
                    self.step = Step::Done;
                }
            }
            Step::AccountRejected
                if matches!(app.snapshot.account_apply, AccountApply::Failed { .. })
                    && matches!(app.snapshot.registration, Registration::Registered { .. }) =>
            {
                let Some((title, detail)) = app.issue_banner() else {
                    return Err("Missing account-apply failure banner".into());
                };
                if title != "Account update failed" || !detail.contains("Fixture rejected header") {
                    return Err("Late registration event erased the account-apply failure".into());
                }
                if app.empty_kind(&rows) != "failed" {
                    return Err(
                        "Account application failure did not select recovery empty state".into(),
                    );
                }
                app.notice.clear();
                app.is_error = false;
                app.form.headers.clear();
                app.save_account(cx);
                self.step = Step::AccountRecovered;
            }
            Step::AccountRecovered
                if matches!(app.snapshot.account_apply, AccountApply::Applied)
                    && matches!(app.snapshot.registration, Registration::Registered { .. }) =>
            {
                if app.issue_banner().is_some()
                    || app.account_apply_text() != "Account changes applied"
                {
                    return Err(
                        "Successful save did not render the explicit applied outcome".into(),
                    );
                }
                // Age the banner instead of waiting out its display time.
                app.applied_at = app
                    .applied_at
                    .and_then(|at| at.checked_sub(super::APPLIED_BANNER_TIME));
                app.drain_events(cx);
                if !matches!(app.snapshot.account_apply, AccountApply::Applied)
                    || !app.account_apply_text().is_empty()
                {
                    return Err("Applied account banner stayed on screen".into());
                }
                app.form.server = "register-fail.test".into();
                app.save_account(cx);
                self.step = Step::RegistrationRejected;
            }
            Step::RegistrationRejected
                if matches!(app.snapshot.registration, Registration::Failed { .. }) =>
            {
                if app.empty_kind(&rows) != "failed" {
                    return Err("Registration failure did not select recovery empty state".into());
                }
                let Some((title, detail)) = app.issue_banner() else {
                    return Err("Missing registration failure banner".into());
                };
                if !matches!(app.snapshot.account_apply, AccountApply::Applied)
                    || title != "Registration failed"
                    || !detail.contains("408 Request Timeout")
                {
                    return Err("Registration failure was confused with account application".into());
                }
                app.form.server = "example.test".into();
                app.save_account(cx);
                self.step = Step::RegistrationRecovered;
            }
            Step::RegistrationRecovered
                if matches!(app.snapshot.registration, Registration::Registered { .. }) =>
            {
                if app.issue_banner().is_some() {
                    return Err("Retry retained a stale registration error".into());
                }
                self.step = Step::RetryConnected;
            }
            Step::RetryConnected => {
                app.submit(Command::Retry, cx);
                self.step = Step::RetriedConnected;
            }
            Step::RetriedConnected if app.snapshot.engine == "connected" => {
                app.submit(Command::Disconnect, cx);
                self.step = Step::Disconnect;
            }
            Step::Disconnect if app.snapshot.engine == "offline" => {
                app.submit(Command::Retry, cx);
                self.step = Step::Reconnected;
            }
            Step::Reconnected if app.snapshot.engine == "connected" => {
                app.submit(Command::Disconnect, cx);
                self.step = Step::DisconnectedAgain;
            }
            Step::DisconnectedAgain if app.snapshot.engine == "offline" => {
                app.page = Page::Workspace;
                app.submit(Command::ClearLogs, cx);
                self.step = Step::Offline;
            }
            Step::Offline if rows.total_logs == 0 => {
                if app.snapshot.account.is_empty() {
                    return Err("Disconnect hid the saved account".into());
                }
                app.notice.clear();
                app.connect_error = "Engine exited during startup".into();
                if app.empty_kind(&rows) != "failed" {
                    return Err(format!(
                        "Connection failure still offers the {} empty state",
                        app.empty_kind(&rows)
                    ));
                }
                let Some((_, detail)) = app.issue_banner() else {
                    return Err("Connection failure has no banner".into());
                };
                if !detail.contains("Open logs") {
                    return Err("Connection failure has no actionable guidance".into());
                }
                app.query = "no-match".into();
                if app.empty_kind(&rows) != "failed" {
                    return Err("Inspector filters hid the connection recovery guidance".into());
                }
                app.query.clear();
                app.connect_error.clear();
                self.actions.as_ref().unwrap()(FixtureAction::RejectNextStart);
                app.save_account(cx);
                self.step = Step::SaveConnectionRejected;
            }
            Step::SaveConnectionRejected => {
                if app.empty_kind(&rows) != "failed"
                    || !app.connect_error.contains("Fixture cannot start engine")
                {
                    return Err(
                        "Save & connect startup failure bypassed the recovery banner".into(),
                    );
                }
                app.notice.clear();
                app.is_error = false;
                let dir = std::mem::take(&mut app.snapshot.log_directory);
                app.open_logs(); // Exercise async failure reporting without opening a window.
                app.snapshot.log_directory = dir;
                self.step = Step::LogOpenRejected;
            }
            Step::LogOpenRejected
                if app.is_error && app.notice.contains("log directory is unavailable") =>
            {
                app.notice.clear();
                app.is_error = false;
                self.step = Step::Done;
            }
            Step::Done => {
                let expected = Command::CATALOG.iter().filter(|i| i.tool.is_some()).count();
                if app.mcp_tools.len() != expected
                    || !app.mcp_tools.iter().any(|t| t == "switch_sip_account")
                {
                    return Err(format!(
                        "AI access lists the wrong MCP tools: {:?}",
                        app.mcp_tools
                    ));
                }
                fs::write(
                    self.output.join("report.json"),
                    serde_json::to_vec_pretty(&json!({
                        "pages": 4,
                        "native": true,
                        "gpui": true,
                        "fixtureInteractions": self.fixture,
                        "textSelection": self.fixture,
                        "jsonExports": self.fixture,
                        "runtimeSelectionAndStaleViewIntents": self.fixture,
                        "runtimeRetryOnlineAndOffline": self.fixture,
                        "incomingAnswerAndDecline": self.fixture,
                        "incomingCallAttention": self.fixture,
                        "connectionRecovery": self.fixture,
                        "logOpenFailureNotice": self.fixture,
                        "aiAccessTools": true,
                        "embeddedEngine": true
                    }))
                    .unwrap(),
                )
                .map_err(|e| e.to_string())?;
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }
}
