//! Queries shared by runtime commands, exports, and the desktop projection.
use crate::model::{Call, SipLog, Snapshot};
use serde::Deserialize;

/// Combined capture filters. Dates bound call start time, inclusive at the
/// lower end and exclusive at the upper end. Empty strings match all calls.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CallQuery {
    pub number: String,
    pub call_id: String,
    pub response_code: Option<u16>,
    pub from: Option<chrono::DateTime<chrono::Utc>>,
    pub until: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LogQuery {
    pub query: String,
    pub direction: String,
    /// Case-insensitive substring of the SIP Call-ID.
    pub call_id: String,
    pub limit: usize,
}
impl Default for LogQuery {
    fn default() -> Self {
        Self {
            query: String::new(),
            direction: "all".into(),
            call_id: String::new(),
            limit: 100,
        }
    }
}

/// Oldest first within the latest 1..=1000 matching records.
pub fn logs(snapshot: &Snapshot, query: &LogQuery) -> Vec<SipLog> {
    let text = query.query.to_lowercase();
    let call_id = query.call_id.to_lowercase();
    let mut logs: Vec<_> = snapshot
        .logs
        .iter()
        .rev()
        .filter(|log| {
            (query.direction == "all"
                || (query.direction == "sip"
                    && matches!(log.direction.as_str(), "inbound" | "outbound"))
                || log.direction == query.direction)
                && log
                    .call_id
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&call_id)
                && format!(
                    "{} {} {}",
                    log.summary,
                    log.raw,
                    log.call_id.as_deref().unwrap_or("")
                )
                .to_lowercase()
                .contains(&text)
        })
        .take(query.limit.clamp(1, 1000))
        .cloned()
        .collect();
    logs.reverse();
    logs
}

pub fn history(snapshot: &Snapshot) -> Vec<Call> {
    snapshot.calls.clone()
}
