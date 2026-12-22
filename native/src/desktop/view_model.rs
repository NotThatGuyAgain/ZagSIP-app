//! Pure desktop projection. Time and timezone are supplied by the caller.
use crate::{
    account::Accounts,
    model::{Call, MediaSecurity, SipLog, Snapshot},
    query,
    registration::AccountApply,
};
use chrono::{DateTime, Datelike, FixedOffset, Local};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttentionRequest {
    Request,
    Clear,
}

/// Window attention follows every incoming ringing call, independently of selection.
/// Repeated snapshots do not restart an alert; a new ringing transition does.
pub fn incoming_call_attention(previous: &Snapshot, next: &Snapshot) -> Option<AttentionRequest> {
    if next.revision < previous.revision {
        return None;
    }
    let ringing = |snapshot: &Snapshot| {
        snapshot
            .calls
            .iter()
            .filter(|call| call.direction == "incoming" && call.state == "ringing")
            .map(|call| call.id.clone())
            .collect::<HashSet<_>>()
    };
    let previous = ringing(previous);
    let next = ringing(next);
    if next.iter().any(|id| !previous.contains(id)) {
        Some(AttentionRequest::Request)
    } else if !previous.is_empty() && next.is_empty() {
        Some(AttentionRequest::Clear)
    } else {
        None
    }
}

/// The account selector shown in the status bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountSelector {
    /// Account names in list order.
    pub labels: Vec<String>,
    /// Position of the selected account in `labels`, or -1 when none is selected.
    pub index: i32,
    /// A queued, running or failed switch; empty otherwise.
    pub status: String,
    /// A queued switch can be withdrawn.
    pub can_cancel: bool,
    /// Transport of the selected account.
    pub transport: String,
}

pub fn account_selector(snapshot: &Snapshot, accounts: &Accounts) -> AccountSelector {
    let quoted = crate::account::quoted;
    let selected = snapshot.selected_account.as_ref();
    let position = selected.and_then(|s| accounts.accounts.iter().position(|a| a.id == s.id));
    // Re-applying the account in use (an edit or retry) is not a switch.
    let replacing = snapshot.engine == "connected"
        && snapshot.applied_account.as_ref().map(|a| &a.id) != selected.map(|s| &s.id);
    let status = match (&snapshot.queued_account, selected) {
        (Some(queued), _) => format!("Switches to {} after calls end", quoted(&queued.label)),
        (None, Some(selected)) if replacing => match snapshot.account_apply {
            AccountApply::Failed { .. } => format!("Switch to {} failed", quoted(&selected.label)),
            _ => format!("Switching to {}", quoted(&selected.label)),
        },
        _ => String::new(),
    };
    AccountSelector {
        labels: accounts
            .accounts
            .iter()
            .map(|a| a.profile.name.clone())
            .collect(),
        index: position.map_or(-1, |i| i as i32),
        status,
        can_cancel: snapshot.queued_account.is_some(),
        transport: position
            .map(|i| accounts.accounts[i].profile.transport.clone())
            .unwrap_or_default(),
    }
}

pub struct Filter {
    pub now: DateTime<FixedOffset>,
    pub logs: query::LogQuery,
    pub selected_log: String,
}
impl Default for Filter {
    fn default() -> Self {
        Self {
            now: Local::now().fixed_offset(),
            logs: query::LogQuery {
                direction: "sip".into(),
                limit: 1000,
                ..Default::default()
            },
            selected_log: String::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct CallRow {
    pub id: String,
    pub peer: String,
    pub label: String,
    pub time: String,
    pub full_time: String,
    pub detail: String,
    pub state: String,
    pub duration: String,
    pub incoming: bool,
    pub muted: bool,
    /// Observed signaling transport and negotiated audio encryption; empty when unknown.
    pub security: String,
}

#[derive(Clone, Debug)]
pub struct LogRow {
    pub id: String,
    pub time: String,
    pub full_time: String,
    pub dir: String,
    pub summary: String,
    pub transport: String,
    pub response_code: i32,
}

pub struct Rows {
    pub logs: Vec<LogRow>,
    pub total_logs: usize,
    pub selected_log: Option<SipLog>,
    pub selected_log_time: String,
    pub calls: Vec<CallRow>,
    pub recent_calls: Vec<CallRow>,
    pub live_calls: Vec<CallRow>,
    pub current_call: Option<CallRow>,
}

fn parse_local(value: &str, filter: &Filter) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|t| t.with_timezone(filter.now.offset()))
}
fn full_time(value: &str, filter: &Filter, time_format: &str) -> String {
    parse_local(value, filter)
        .map(|t| t.format(&format!("%Y-%m-%d {time_format}")).to_string())
        .unwrap_or_default()
}
fn compact_time(value: &str, filter: &Filter, time_format: &str) -> String {
    let Some(t) = parse_local(value, filter) else {
        return String::new();
    };
    if t.date_naive() == filter.now.date_naive() {
        t.format(time_format).to_string()
    } else if t.year() == filter.now.year() {
        t.format(&format!("%m-%d {time_format}")).to_string()
    } else {
        t.format(&format!("%Y-%m-%d {time_format}")).to_string()
    }
}
fn duration(call: &Call, filter: &Filter) -> String {
    let Some(start) = call
        .answered_at
        .as_ref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
    else {
        return "--:--".into();
    };
    let end = call
        .ended_at
        .as_ref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .unwrap_or(filter.now);
    let seconds = (end - start).num_seconds().max(0);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
fn security(call: &Call) -> String {
    let signaling = call
        .signaling_transport
        .as_ref()
        .map(|transport| format!("Signaling: {transport}"));
    let audio = match &call.media_security {
        Some(MediaSecurity::Srtp { suite }) => Some(format!("Audio: SRTP ({suite})")),
        Some(MediaSecurity::Unencrypted) => Some("Audio: not encrypted".into()),
        None if call.answered_at.is_some() => Some("Audio: encryption not negotiated".into()),
        None => None,
    };
    [signaling, audio]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("  |  ")
}
fn call_row(call: &Call, filter: &Filter) -> CallRow {
    CallRow {
        id: call.id.clone(),
        peer: call.peer.clone(),
        label: call
            .peer
            .trim_start_matches("sip:")
            .trim_start_matches("sips:")
            .split('@')
            .next()
            .unwrap_or(&call.peer)
            .to_owned(),
        time: compact_time(&call.started_at, filter, "%H:%M"),
        full_time: full_time(&call.started_at, filter, "%H:%M:%S"),
        state: call.state.clone(),
        duration: duration(call, filter),
        detail: format!(
            "{}  |  {}  |  {}{}{}",
            compact_time(&call.started_at, filter, "%H:%M:%S"),
            call.direction,
            call.state,
            call.reason
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| format!("  |  {s}"))
                .unwrap_or_default(),
            call.account
                .as_ref()
                .map(|a| format!("  |  {}", a.label))
                .unwrap_or_default()
        ),
        incoming: call.direction == "incoming",
        muted: call.muted,
        security: security(call),
    }
}

fn response_code(log: &SipLog) -> i32 {
    if !matches!(log.direction.as_str(), "inbound" | "outbound" | "unknown") {
        return 0;
    }
    log.raw
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("SIP/2.0 "))
        .and_then(|line| line.split_whitespace().next())
        .filter(|code| code.len() == 3 && code.bytes().all(|c| c.is_ascii_digit()))
        .and_then(|code| code.parse().ok())
        .filter(|code| (100..=699).contains(code))
        .unwrap_or(0)
}

pub fn view_model(snapshot: &Snapshot, filter: &Filter) -> Rows {
    let calls: Vec<_> = query::history(snapshot)
        .iter()
        .map(|c| call_row(c, filter))
        .collect();
    let logs: Vec<_> = query::logs(snapshot, &filter.logs)
        .into_iter()
        .rev()
        .collect();
    let selected_log = logs
        .iter()
        .find(|l| l.id == filter.selected_log)
        .or_else(|| logs.first())
        .cloned();
    let selected_log_time = selected_log
        .as_ref()
        .map(|l| full_time(&l.time, filter, "%H:%M:%S%.3f"))
        .unwrap_or_default();
    Rows {
        logs: logs
            .iter()
            .map(|log| LogRow {
                id: log.id.clone(),
                time: compact_time(&log.time, filter, "%H:%M:%S%.3f"),
                full_time: full_time(&log.time, filter, "%H:%M:%S%.3f"),
                dir: match log.direction.as_str() {
                    "outbound" => "OUT",
                    "inbound" => "IN",
                    "system" => "SYS",
                    _ => "?",
                }
                .into(),
                summary: log.summary.clone(),
                response_code: response_code(log),
                transport: log
                    .transport
                    .as_deref()
                    .unwrap_or("")
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_uppercase(),
            })
            .collect(),
        selected_log,
        selected_log_time,
        total_logs: snapshot.logs.len(),
        recent_calls: calls.iter().take(3).cloned().collect(),
        live_calls: calls
            .iter()
            .filter(|c| c.state != "ended")
            .cloned()
            .collect(),
        current_call: calls
            .iter()
            .find(|c| Some(&c.id) == snapshot.current_call_id.as_ref() && c.state != "ended")
            .cloned(),
        calls,
    }
}
