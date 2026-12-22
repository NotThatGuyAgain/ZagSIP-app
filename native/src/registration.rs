//! Line registration and saved-account application are independent outcomes.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegistrationInfo {
    pub registered: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Registration {
    #[default]
    Offline,
    Starting,
    Unregistered,
    Registering,
    Disabled,
    Registered {
        #[serde(
            rename = "effectiveExpirySeconds",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        effective_expiry_seconds: Option<u32>,
        /// Present when the account requested SIP outbound: the keep-alive the engine runs.
        #[serde(
            rename = "sipOutbound",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        sip_outbound: Option<SipOutbound>,
    },
    Failed {
        reason: String,
    },
}

/// The RFC 5626 flow keep-alive the pinned engine runs for the registration. It starts at
/// the first 2xx that answers `Require: outbound`, with that response's `Flow-Timer`, and
/// stays as it is through refreshes until the flow fails (see [`FlowTracker`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SipOutbound {
    /// A registrar 2xx answered `Require: outbound`, so the engine keeps the flow alive.
    pub negotiated: bool,
    /// SIP transport of the flow: `udp`, `tcp` or `tls`.
    pub transport: String,
    /// `stun` (STUN Binding on UDP) or `crlf` (CRLFCRLF ping on TCP/TLS); absent when not
    /// negotiated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_alive: Option<String>,
    /// The keep-alive interval the engine uses; each keep-alive goes out after 80–100% of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_seconds: Option<u32>,
    /// Whether the interval is the registrar's `Flow-Timer` rather than the engine default.
    /// A later `Flow-Timer` does not change a running keep-alive.
    #[serde(default)]
    pub flow_timer: bool,
}

/// libre's defaults: a STUN Binding every 29 s on UDP, a CRLFCRLF ping every 120 s on
/// TCP/TLS, which is never shorter than 20 s.
const UDP_KEEPALIVE_SECONDS: u32 = 29;
const TCP_KEEPALIVE_SECONDS: u32 = 120;
const TCP_KEEPALIVE_MINIMUM: u32 = 20;

/// The headers of a SIP message, names in lowercase with compact forms expanded.
struct Headers<'a>(Vec<(String, &'a str)>);

impl<'a> Headers<'a> {
    fn parse(lines: std::str::Lines<'a>) -> Self {
        Self(
            lines
                .take_while(|line| !line.is_empty())
                .filter_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    let name = match name.trim().to_ascii_lowercase().as_str() {
                        "i" => "call-id".to_owned(),
                        "m" => "contact".to_owned(),
                        other => other.to_owned(),
                    };
                    Some((name, value.trim()))
                })
                .collect(),
        )
    }
    fn first(&self, name: &str) -> Option<&'a str> {
        self.0.iter().find(|(header, _)| header == name).map(|(_, v)| *v)
    }
    /// Comma-separated values of every header with this name.
    fn values(&self, name: &str) -> Vec<&'a str> {
        self.0
            .iter()
            .filter(|(header, _)| header == name)
            .flat_map(|(_, value)| value.split(','))
            .map(str::trim)
            .collect()
    }
    fn is_register(&self) -> bool {
        self.first("cseq")
            .and_then(|cseq| cseq.split_whitespace().nth(1))
            .is_some_and(|method| method.eq_ignore_ascii_case("REGISTER"))
    }
}

impl SipOutbound {
    /// The flow a received SIP message negotiates, if it is a 2xx response to REGISTER.
    /// `transport` is the transport the message arrived on.
    pub fn from_register_response(raw: &str, transport: &str) -> Option<Self> {
        let mut lines = raw.lines();
        let status = lines.next()?.strip_prefix("SIP/2.0 ")?;
        if !status.starts_with('2') {
            return None;
        }
        let headers = Headers::parse(lines);
        if !headers.is_register() {
            return None;
        }
        let values = |name: &str| headers.values(name);
        let transport = transport.to_ascii_lowercase();
        let negotiated = values("require")
            .iter()
            .any(|tag| tag.eq_ignore_ascii_case("outbound"));
        let flow_timer = values("flow-timer")
            .first()
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|seconds| *seconds > 0);
        let (keep_alive, interval_seconds) = match (negotiated, transport.as_str()) {
            (false, _) => (None, None),
            (true, "udp") => (Some("stun"), Some(flow_timer.unwrap_or(UDP_KEEPALIVE_SECONDS))),
            (true, _) => (
                Some("crlf"),
                Some(
                    flow_timer
                        .unwrap_or(TCP_KEEPALIVE_SECONDS)
                        .max(TCP_KEEPALIVE_MINIMUM),
                ),
            ),
        };
        Some(Self {
            negotiated,
            transport,
            keep_alive: keep_alive.map(Into::into),
            interval_seconds,
            flow_timer: negotiated && flow_timer.is_some(),
        })
    }

    /// One line for the desktop: what the engine does on this flow.
    pub fn summary(&self) -> String {
        let transport = self.transport.to_uppercase();
        match (&self.keep_alive, self.interval_seconds) {
            (Some(method), Some(seconds)) if self.negotiated => format!(
                "SIP outbound negotiated over {transport}: {} keep-alive every {seconds} s ({})",
                if method == "stun" { "STUN" } else { "CRLF" },
                if self.flow_timer {
                    "registrar Flow-Timer"
                } else {
                    "engine default"
                }
            ),
            _ => format!(
                "SIP outbound requested over {transport}, but the registrar did not answer Require: outbound. No SIP keep-alive is sent."
            ),
        }
    }
}

/// Follows the keep-alive the pinned libre runs for the applied account's RFC 5626 flow,
/// from the engine thread's SIP trace and registration events, in the order libre handles
/// them. libre's registration client starts the keep-alive at the first 2xx with
/// `Require: outbound` while it holds none, keeps it through every refresh whatever the
/// refresh answers, and loses it when the flow fails: the keep-alive reports an error, or a
/// TCP/TLS connection drops under a pending REGISTER. The shim retires a client and rebuilds
/// the SIP transports before a new client of the account registers, so each client starts
/// on a fresh flow with no keep-alive.
#[derive(Debug, Default)]
pub struct FlowTracker {
    requested: bool,
    /// Call-ID of the applied account's registration client. Retired clients only
    /// unregister, with `expires=0`.
    call_id: Option<String>,
    transport: String,
    /// The client has a REGISTER without a final response.
    pending: bool,
    keep_alive: Option<SipOutbound>,
    /// The client's last 2xx, reported when it runs no keep-alive.
    last: Option<SipOutbound>,
}

impl FlowTracker {
    /// A new account was applied; `requested` is its SIP outbound setting.
    pub fn reset(&mut self, requested: bool) {
        *self = Self {
            requested,
            ..Self::default()
        };
    }

    /// A traced SIP message, `outgoing` or received, on `transport`.
    pub fn trace(&mut self, outgoing: bool, transport: &str, raw: &str) {
        if !self.requested {
            return;
        }
        let mut lines = raw.lines();
        let Some(start) = lines.next() else {
            return;
        };
        let headers = Headers::parse(lines);
        let Some(call_id) = headers.first("call-id").filter(|_| headers.is_register()) else {
            return;
        };
        if outgoing {
            let unregister = headers.first("contact").is_some_and(|contact| {
                contact
                    .split(';')
                    .any(|param| param.trim().eq_ignore_ascii_case("expires=0"))
            });
            if !start.starts_with("REGISTER ") || unregister {
                return;
            }
            if self.call_id.as_deref() != Some(call_id) {
                self.call_id = Some(call_id.to_owned());
                self.keep_alive = None;
                self.last = None;
            }
            self.transport = transport.to_ascii_lowercase();
            self.pending = true;
        } else if self.call_id.as_deref() == Some(call_id) {
            let status = start.strip_prefix("SIP/2.0 ").unwrap_or("");
            if !status.starts_with('1') {
                self.pending = false;
            }
            if let Some(flow) = SipOutbound::from_register_response(raw, transport) {
                if flow.negotiated && self.keep_alive.is_none() {
                    self.keep_alive = Some(flow.clone());
                }
                self.last = Some(flow);
            }
        }
    }

    /// The flow to report with `REGISTER_OK`.
    pub fn registered(&self) -> Option<SipOutbound> {
        if !self.requested {
            return None;
        }
        self.keep_alive.clone().or_else(|| self.last.clone())
    }

    /// At `REGISTER_FAIL` with `param`: whether the flow's keep-alive failed and is gone.
    pub fn failed(&mut self, param: &str) -> bool {
        let pending = std::mem::take(&mut self.pending);
        if self.keep_alive.is_none() || param.trim().starts_with(|c: char| c.is_ascii_digit()) {
            return false;
        }
        // Only the keep-alive reports an error with no REGISTER in flight. Under one, a lost
        // TCP/TLS connection ends the keep-alive with it; a UDP timeout leaves it running.
        let lost = !pending || self.transport != "udp";
        if lost {
            self.keep_alive = None;
        }
        lost
    }
}

impl Registration {
    pub fn starting(&mut self) {
        *self = Self::Starting;
    }
    pub fn disconnected(&mut self) {
        *self = Self::Offline;
    }
    pub fn account_removed(&mut self) {
        *self = Self::Unregistered;
    }
    pub fn failed(&mut self, reason: &str) {
        *self = Self::Failed {
            reason: crate::diagnostics::redact(reason.trim()),
        };
    }

    pub fn apply_event(&mut self, event: &Value) {
        if matches!(self, Self::Disabled) {
            return;
        }
        *self = match event["type"].as_str().unwrap_or("") {
            "REGISTERING" => Self::Registering,
            "REGISTER_OK" => Self::Registered {
                effective_expiry_seconds: event["effectiveExpirySeconds"]
                    .as_u64()
                    .and_then(|n| n.try_into().ok()),
                sip_outbound: serde_json::from_value(event["sipOutbound"].clone()).ok(),
            },
            "REGISTER_FAIL" => {
                let param = event["param"].as_str().unwrap_or("").trim();
                // The adapter's FlowTracker decides whether the outbound flow failed.
                let flow = event["sipOutboundFlowFailed"].as_bool() == Some(true);
                let reason = if flow {
                    format!("SIP outbound flow failed ({param}). The engine registers again automatically.")
                } else {
                    param.to_owned()
                };
                Self::Failed {
                    reason: crate::diagnostics::redact(&reason),
                }
            }
            "UNREGISTERING" => Self::Unregistered,
            _ => return,
        };
    }

    /// Reconcile registration that completed before the initial state probe.
    /// A REGISTER failure event carries more detail than the initial probe.
    pub fn apply_reginfo(&mut self, info: &RegistrationInfo) {
        if matches!(
            self,
            Self::Failed { .. } | Self::Disabled | Self::Registered { .. }
        ) {
            return;
        }
        if info.registered {
            *self = Self::Registered {
                effective_expiry_seconds: None,
                sip_outbound: None,
            };
        } else if matches!(self, Self::Starting) {
            *self = Self::Unregistered;
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Offline => "Not connected",
            Self::Starting => "Starting engine",
            Self::Unregistered => "Not registered",
            Self::Registering => "Registering",
            Self::Disabled => "Registration disabled",
            Self::Registered { .. } => "Registered",
            Self::Failed { .. } => "Registration failed",
        }
    }

    pub fn reason(&self) -> &str {
        match self {
            Self::Failed { reason } => reason,
            _ => "",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum AccountApply {
    #[default]
    Unchanged,
    Saved,
    Pending,
    Applied,
    Failed {
        error: String,
    },
}

impl AccountApply {
    pub fn is_pending(&self) -> bool {
        matches!(self, Self::Pending)
    }

    pub fn disconnected(&mut self) {
        if matches!(self, Self::Pending | Self::Applied) {
            *self = Self::Saved;
        }
    }
}
