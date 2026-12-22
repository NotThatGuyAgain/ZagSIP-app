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
    },
    Failed {
        reason: String,
    },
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
            },
            "REGISTER_FAIL" => Self::Failed {
                reason: crate::diagnostics::redact(event["param"].as_str().unwrap_or("").trim()),
            },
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
