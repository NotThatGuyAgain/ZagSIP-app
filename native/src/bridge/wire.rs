//! The MCP JSON adapter. Native callers use Command/Outcome directly.
use crate::model::Snapshot;
use crate::registration::AccountApply;
use crate::runtime::{AccountSaveDisposition, Command, CommandError, Outcome, SwitchDisposition};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub(super) struct Request {
    pub method: String,
    #[serde(default)]
    pub args: Value,
}

pub(super) fn decode(request: Request) -> Result<Command, CommandError> {
    let info = Command::CATALOG
        .iter()
        .find(|info| info.method == request.method)
        .ok_or_else(|| CommandError::UnknownOperation(request.method.clone()))?;
    if info.tool.is_none() {
        return Err(CommandError::UnavailableThroughMcp);
    }
    let value = if info.takes_arguments {
        json!({ "method": request.method, "args": if request.args.is_null() { json!({}) } else { request.args } })
    } else {
        json!({ "method": request.method })
    };
    serde_json::from_value(value).map_err(|error| CommandError::InvalidArguments(error.to_string()))
}

pub(super) fn encode(outcome: Outcome, discovery: &std::path::Path) -> Value {
    match outcome {
        Outcome::Status(snapshot) | Outcome::Connected(snapshot) => {
            let mut value = json!(snapshot);
            value["mcpDiscovery"] = discovery.to_string_lossy().as_ref().into();
            value["registration"] = snapshot.registration.label().into();
            value["registrationReason"] = snapshot.registration.reason().into();
            value["accountPending"] = snapshot.account_apply.is_pending().into();
            let id =
                |account: &Option<crate::model::AccountRef>| json!(account.as_ref().map(|a| &a.id));
            value["selectedAccountId"] = id(&snapshot.selected_account);
            value["activeAccountId"] = id(&snapshot.applied_account);
            value["pendingAccountId"] = id(&snapshot.queued_account);
            value["accountSwitch"] = account_switch(&snapshot);
            value
        }
        Outcome::Settings(settings) => json!(settings),
        Outcome::AccountSettings(profile) => json!(profile),
        Outcome::Accounts(accounts) => json!(accounts),
        Outcome::AccountSummaries(accounts) => json!({ "accounts": accounts }),
        Outcome::AccountStored { id } => json!({ "id": id }),
        Outcome::AccountDeleted { disconnected } => json!({ "disconnected": disconnected }),
        Outcome::AccountSwitch(disposition) => json!({ "switch": match disposition {
            SwitchDisposition::Selected => "selected",
            SwitchDisposition::Connected => "connected",
            SwitchDisposition::Applied => "applied",
            SwitchDisposition::Queued => "queued",
            SwitchDisposition::Unchanged => "unchanged",
            SwitchDisposition::Canceled => "canceled",
        } }),
        Outcome::History(calls) => json!(calls),
        Outcome::Logs(logs) => json!(logs),
        Outcome::McpAccess { enabled } => json!({ "enabled": enabled }),
        Outcome::Preferences { auto_connect } => json!({ "autoConnect": auto_connect }),
        Outcome::LogsCleared => json!({ "cleared": true }),
        Outcome::Disconnected => json!({ "disconnected": true }),
        Outcome::RegistrationDisabled => {
            json!({ "registering": false, "registration": "Registration disabled" })
        }
        Outcome::Registering => json!({ "registering": true }),
        Outcome::AccountSaved { settings, applied } => {
            json!({ "settings": settings, "applied": match applied { AccountSaveDisposition::Saved => "saved", AccountSaveDisposition::Now => "now", AccountSaveDisposition::AfterCall => "afterCall" } })
        }
        Outcome::Accepted => {
            json!({ "accepted": true, "note": "Engine acknowledged; subscribe to call state for completion." })
        }
    }
}

/// Switch progress, derived from the snapshot's account fields. Registrar acceptance stays in
/// `registrationState`.
fn account_switch(snapshot: &Snapshot) -> Value {
    if let Some(queued) = &snapshot.queued_account {
        return json!({ "state": "queued", "accountId": queued.id });
    }
    let selected = snapshot.selected_account.as_ref().map(|a| &a.id);
    // A switch clears the applied account until the target is in place.
    if snapshot.engine == "connected" && snapshot.applied_account.is_none() {
        match &snapshot.account_apply {
            AccountApply::Pending => return json!({ "state": "switching", "accountId": selected }),
            AccountApply::Failed { error } => {
                return json!({ "state": "failed", "accountId": selected, "error": error })
            }
            _ => {}
        }
    }
    json!({ "state": "idle" })
}
