use crate::registration::{AccountApply, Registration};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Retention {
    pub days: u32,
    pub max_calls: u32,
    pub rtp_mb: u32,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            days: 30,
            max_calls: 1000,
            rtp_mb: 1000,
        }
    }
}

impl Retention {
    pub fn validate(self) -> Result<(), String> {
        if !(1..=3650).contains(&self.days) {
            return Err("Keep calls for 1 to 3650 days".into());
        }
        if !(1..=10_000).contains(&self.max_calls) {
            return Err("Keep 1 to 10000 ended calls".into());
        }
        if !(1..=100_000).contains(&self.rtp_mb) {
            return Err("RTP disk limit must be 1 to 100000 MB".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default)]
pub struct CaptureStatus {
    pub retention: Retention,
    pub bytes: u64,
    pub error: Option<String>,
}

pub fn now() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// An account as it was named when something happened. Records keep the label they were
/// captured with, so later renames, switches and deletions never change their identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountRef {
    pub id: String,
    pub label: String,
}

/// Metadata supplied by the native SIP trace callback. Socket addresses include
/// the port and serialize as `ip:port` (IPv6 uses `[ip]:port`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SipCapture {
    /// Sending socket, local for outbound packets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<std::net::SocketAddr>,
    /// Receiving socket, local for inbound packets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination: Option<std::net::SocketAddr>,
    /// Wall-clock microseconds since the Unix epoch, measured at trace time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured_at_us: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SipLog {
    pub id: String,
    pub time: String,
    pub direction: String,
    pub level: String,
    pub summary: String,
    pub raw: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    #[serde(flatten)]
    pub capture: SipCapture,
    /// The account whose engine produced this entry; absent for app events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountRef>,
}

/// What the engine negotiated for a call's audio, never what the account asks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum MediaSecurity {
    /// Plain RTP.
    Unencrypted,
    /// SRTP with a key exchanged in the SDP (SDES).
    Srtp { suite: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Call {
    pub id: String,
    pub peer: String,
    pub direction: String,
    pub state: String,
    pub started_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub muted: bool,
    /// Transport of the call's latest SIP message, such as `TLS`. It covers only the hop to
    /// the server or proxy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signaling_transport: Option<String>,
    /// Absent until the call is established or its key is negotiated. It stays absent when
    /// the account requires SRTP and no key was negotiated: the engine then sends no audio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_security: Option<MediaSecurity>,
    /// The account the call was placed or received on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountRef>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub revision: u64,
    pub engine: String,
    #[serde(rename = "registrationState")]
    pub registration: Registration,
    #[serde(default)]
    pub account_apply: AccountApply,
    pub account: String,
    /// The account chosen for use; it persists across restart.
    #[serde(default)]
    pub selected_account: Option<AccountRef>,
    /// The account the engine is using. `None` while offline, during replacement, or after
    /// a failed switch, so no other identity is available for dialing.
    #[serde(default)]
    pub applied_account: Option<AccountRef>,
    /// The account to switch to once every call and pending dial has finished.
    #[serde(default)]
    pub queued_account: Option<AccountRef>,
    pub calls: Vec<Call>,
    #[serde(skip)]
    pub captures: CaptureStatus,
    pub logs: Vec<SipLog>,
    pub mcp_enabled: bool,
    pub pending_dial: bool,
    /// Shared UI/MCP target, resolved by the runtime from live calls.
    pub current_call_id: Option<String>,
    pub log_directory: String,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            revision: 0,
            engine: "offline".into(),
            registration: Registration::default(),
            account_apply: AccountApply::default(),
            account: String::new(),
            selected_account: None,
            applied_account: None,
            queued_account: None,
            calls: vec![],
            captures: CaptureStatus::default(),
            logs: vec![],
            mcp_enabled: false,
            pending_dial: false,
            current_call_id: None,
            log_directory: String::new(),
        }
    }
}

impl Snapshot {
    /// Whether the engine uses the account with this ID.
    pub fn is_applied(&self, id: &str) -> bool {
        self.applied_account.as_ref().is_some_and(|a| a.id == id)
    }

    /// Whether a switch to the account with this ID waits for calls to end.
    pub fn is_queued(&self, id: &str) -> bool {
        self.queued_account.as_ref().is_some_and(|a| a.id == id)
    }

    pub fn apply_event(&mut self, event: &Value) {
        let kind = event["type"].as_str().unwrap_or("");
        if kind == "CALL_OUTGOING" || (kind == "CALL_CLOSED" && event["direction"] == "outgoing") {
            self.pending_dial = false;
        }
        if let Some(aor) = event["accountaor"].as_str() {
            self.account = crate::diagnostics::redact(aor);
        }
        self.registration.apply_event(event);
        if kind == "CALL_MENC" {
            // Sent only when the engine encrypts the audio stream.
            let suite = event["param"].as_str().unwrap_or("").to_owned();
            if let Some(call) = self
                .calls
                .iter_mut()
                .find(|c| event["id"] == c.id.as_str() && c.ended_at.is_none())
            {
                call.media_security = Some(MediaSecurity::Srtp { suite });
            }
            return;
        }
        let state = match kind {
            "CALL_INCOMING" => "ringing",
            "CALL_OUTGOING" => "dialing",
            "CALL_RINGING" | "CALL_PROGRESS" => "ringing",
            "CALL_ESTABLISHED" => "active",
            "CALL_CLOSED" => "ended",
            "CALL_HOLD" => "held",
            "CALL_RESUME" => "active",
            _ => return,
        };
        let Some(id) = event["id"].as_str().filter(|s| !s.is_empty()) else {
            return;
        };
        let timestamp = now();
        let index = match self.calls.iter().position(|c| c.id == id) {
            Some(i) => i,
            None => {
                self.calls.insert(
                    0,
                    Call {
                        id: id.into(),
                        peer: crate::diagnostics::redact(
                            event["peeruri"].as_str().unwrap_or("Unknown caller"),
                        ),
                        direction: event["direction"].as_str().unwrap_or("outgoing").into(),
                        state: state.into(),
                        started_at: timestamp.clone(),
                        answered_at: None,
                        ended_at: None,
                        reason: None,
                        muted: false,
                        signaling_transport: self
                            .logs
                            .iter()
                            .rev()
                            .find(|log| log.call_id.as_deref() == Some(id))
                            .and_then(|log| log.transport.clone()),
                        media_security: None,
                        account: None,
                    },
                );
                0
            }
        };
        let call = &mut self.calls[index];
        // Late media/hold events cannot resurrect a closed call.
        if call.ended_at.is_some() {
            return;
        }
        call.state = state.into();
        if state == "active" && call.answered_at.is_none() {
            call.answered_at = Some(timestamp.clone());
            // The engine reports a negotiated key before it establishes the call, or later
            // when media traversal is still running.
            if event["srtpRequired"] != true {
                call.media_security
                    .get_or_insert(MediaSecurity::Unencrypted);
            }
        }
        if state == "ended" {
            call.ended_at = Some(timestamp);
            call.reason = event["param"].as_str().map(crate::diagnostics::redact);
        }
    }

    pub fn disconnected(&mut self, reason: &str) {
        self.engine = "offline".into();
        self.registration.disconnected();
        self.pending_dial = false;
        self.account_apply.disconnected();
        for call in self.calls.iter_mut().filter(|c| c.state != "ended") {
            call.state = "ended".into();
            call.ended_at = Some(now());
            call.reason = Some(reason.into());
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineSettings {
    #[serde(default = "default_user_agent")]
    pub user_agent: String,
}
impl EngineSettings {
    pub fn validate(&self) -> Result<(), String> {
        if self.user_agent.is_empty()
            || self.user_agent.len() > 128
            || self.user_agent.chars().any(char::is_control)
        {
            return Err("User-Agent must be 1-128 characters without control characters".into());
        }
        Ok(())
    }
}
impl Default for EngineSettings {
    fn default() -> Self {
        Self {
            user_agent: default_user_agent(),
        }
    }
}
fn default_user_agent() -> String {
    "ZagSIP/0.1".into()
}
