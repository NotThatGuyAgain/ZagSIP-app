use crate::{
    account::{AccountInput, AccountProfile, Accounts},
    model::{Call, EngineSettings, SipLog, Snapshot},
};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    Desktop,
    Mcp,
}

/// Wire names and remote tool availability are declared alongside each command.
#[derive(Clone, Copy, Debug)]
pub struct CommandInfo {
    pub method: &'static str,
    pub tool: Option<&'static str>,
    pub takes_arguments: bool,
}

macro_rules! commands {
    ($($variant:ident $(($payload:ty))? $({$($(#[$attr:meta])* $field:ident: $ty:ty),*})? => $method:literal, $tool:expr, $args:literal;)*) => {
        #[derive(Deserialize)]
        #[serde(tag = "method", content = "args", rename_all_fields = "camelCase")]
        /// Native runtime operations. Construct variants directly; JSON belongs to the MCP adapter.
        pub enum Command {
            $(#[serde(rename = $method)] $variant $(($payload))? $({$($(#[$attr])* $field: $ty),*})?,)*
        }
        impl Command {
            pub const CATALOG: &'static [CommandInfo] = &[
                $(CommandInfo { method: $method, tool: $tool, takes_arguments: $args },)*
            ];
            pub fn info(&self) -> CommandInfo {
                match self {
                    $(Self::$variant $((commands!(@ignore $payload)))? $({$($field: _),*})? => CommandInfo { method: $method, tool: $tool, takes_arguments: $args },)*
                }
            }
            pub fn available_through_mcp(&self) -> bool { self.info().tool.is_some() }
        }
    };
    (@ignore $payload:ty) => { _ };
}

commands! {
    Status => "status", Some("get_status"), false;
    SetMcp { enabled: bool } => "setMcp", None, true;
    Preferences => "preferences", None, false;
    SetAutoConnect { enabled: bool } => "setAutoConnect", None, true;
    Settings => "settings", None, false;
    AccountSettings => "accountSettings", None, false;
    History => "history", Some("get_call_history"), false;
    SearchCalls(crate::query::CallQuery) => "searchCalls", None, true;
    CallMessages { call_id: String } => "callMessages", None, true;
    SetRetention(crate::model::Retention) => "setRetention", None, true;
    Logs(LogQuery) => "logs", Some("get_sip_logs"), true;
    ClearLogs => "clearLogs", None, false;
    Disconnect => "disconnect", None, false;
    Accounts => "accounts", None, false;
    ListAccounts => "listAccounts", Some("list_sip_accounts"), false;
    SaveAccount { input: AccountInput, engine_settings: Option<EngineSettings>, connect: bool } => "saveAccount", None, true;
    CreateAccount { input: AccountInput } => "createAccount", None, true;
    DuplicateAccount { id: String, copy_password: bool } => "duplicateAccount", None, true;
    DeleteAccount { id: String } => "deleteAccount", None, true;
    SwitchAccount { account_id: String, #[serde(default)] mode: SwitchMode, #[serde(default)] connect: bool } => "switchAccount", Some("switch_sip_account"), true;
    CancelAccountSwitch => "cancelAccountSwitch", None, false;
    Retry => "retry", None, false;
    Register => "register", None, false;
    Connect(EngineSettings) => "connect", None, true;
    SelectCall { call_id: Option<String> } => "selectCall", None, true;
    // `account_id`, when given, must be the active account; dialing never switches.
    Dial { target: String, #[serde(default)] account_id: Option<String> } => "dial", Some("make_call"), true;
    Answer { call_id: Option<String> } => "answer", Some("answer_call"), true;
    CancelDial => "cancelDial", None, false;
    Hangup { call_id: Option<String> } => "hangup", Some("end_call"), true;
    ToggleHold { call_id: Option<String> } => "toggleHold", None, true;
    ToggleMute { call_id: Option<String> } => "toggleMute", None, true;
    Hold { call_id: Option<String>, held: bool } => "hold", Some("set_hold"), true;
    Mute { call_id: Option<String>, muted: bool } => "mute", Some("set_mute"), true;
    Dtmf { call_id: Option<String>, digits: String } => "dtmf", Some("send_dtmf"), true;
}

pub use crate::query::LogQuery;

pub(super) enum CallAction {
    CancelDial,
    Answer,
    Hangup,
    ToggleHold,
    ToggleMute,
    Hold(bool),
    Mute(bool),
    Dtmf(String),
}

/// When a switch may run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SwitchMode {
    /// Switch now, or refuse while calls are in progress.
    #[default]
    IfIdle,
    /// Switch now when idle; otherwise queue the switch until every call has ended.
    AfterCallsEnd,
}

/// Immediate result of a switch request; later progress comes from Snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchDisposition {
    /// Offline: the account is selected for the next connection.
    Selected,
    /// Offline: the account was selected and the engine connected with it.
    Connected,
    /// Connected and idle: the account replaced the previous one.
    Applied,
    /// Calls are in progress: the switch runs once all of them have ended.
    Queued,
    /// The account was already in use (or, offline, already selected), or there was no queued
    /// switch to cancel.
    Unchanged,
    /// The queued switch was withdrawn.
    Canceled,
}

/// A saved account as assistants see it: identity and state, never credentials or headers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub id: String,
    pub label: String,
    /// The SIP address of record.
    pub identity: String,
    pub display_name: String,
    pub transport: String,
    pub register_account: bool,
    pub has_credential: bool,
    /// Media traversal mode: off, stun, turn or ice. Servers, usernames and passwords are
    /// never included.
    pub media_traversal: String,
    /// SRTP policy for call audio: off, optional or required. A call's `mediaSecurity` shows
    /// what it negotiated.
    pub media_encryption: String,
    /// Whether a TURN password is saved; only meaningful when the account relays via TURN.
    pub has_traversal_credential: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential_error: Option<String>,
    /// Chosen for use; persists across restart and is used by the next connection.
    pub selected: bool,
    /// Applied in the running engine.
    pub active: bool,
    /// Queued to be applied once every call has ended.
    pub pending: bool,
}

/// Immediate result of saving; later application progress comes from Snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountSaveDisposition {
    Saved,
    Now,
    AfterCall,
}

#[derive(Debug)]
pub enum Outcome {
    Status(Snapshot),
    McpAccess {
        enabled: bool,
    },
    Connected(Snapshot),
    Accepted,
    Preferences {
        auto_connect: bool,
    },
    Settings(EngineSettings),
    AccountSettings(AccountProfile),
    Accounts(Accounts),
    AccountSummaries(Vec<AccountSummary>),
    /// A new account was stored. Only the first account becomes active.
    AccountStored {
        id: String,
    },
    AccountDeleted {
        /// The deleted account was active, so the engine was stopped.
        disconnected: bool,
    },
    AccountSwitch(SwitchDisposition),
    History(Vec<Call>),
    Logs(Vec<SipLog>),
    LogsCleared,
    Disconnected,
    AccountSaved {
        settings: EngineSettings,
        applied: AccountSaveDisposition,
    },
    RegistrationDisabled,
    Registering,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CommandError {
    AccessDisabled,
    ShuttingDown,
    UnknownOperation(String),
    InvalidArguments(String),
    UnavailableThroughMcp,
    EngineAlreadyConnected,
    EngineExitedDuringStartup,
    InvalidConfiguration(String),
    Storage(String),
    Account(String),
    Engine(crate::baresip::EngineError),
    EngineNotConnected,
    DialPending,
    CallInProgress,
    InvalidTarget,
    CallNotFound,
    CallIdRequired,
    IncomingRingingCallRequired,
    EstablishedCallRequired,
    InvalidDtmf,
    AccountApplyDisconnected,
    AccountApplyFailed(crate::baresip::EngineError),
    RegistrationDuringCall,
    AccountInUse,
    /// No saved account has the requested ID; it was deleted or never existed.
    UnknownAccount,
    SwitchDuringCall,
    /// Dialing waits for the queued switch to this account.
    SwitchQueued(String),
    AccountNotApplied,
    /// Dialing named an account other than the active one, labeled here.
    ActiveAccountMismatch(String),
    SwitchFailed(crate::baresip::EngineError),
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownOperation(method) => write!(f, "Unknown operation: {method}"),
            Self::InvalidArguments(error) => write!(f, "Invalid command arguments: {error}"),
            Self::ShuttingDown => f.write_str("Desktop is shutting down"),
            Self::AccessDisabled => f.write_str("AI access is disabled. Enable it in the desktop app."),
            Self::UnavailableThroughMcp => f.write_str("This operation is unavailable through MCP"),
            Self::EngineAlreadyConnected => f.write_str("Disconnect the current engine first"),
            Self::EngineExitedDuringStartup => f.write_str("Engine exited during startup"),
            Self::EngineNotConnected => f.write_str("Connect the native engine first"),
            Self::DialPending => f.write_str("Waiting for the engine to report the last dial request. Check signaling or reconnect before retrying."),
            Self::CallInProgress => f.write_str("Finish the current call before dialing another"),
            Self::InvalidTarget => f.write_str("Enter a number or a SIP address without spaces or control characters"),
            Self::CallNotFound => f.write_str("Call no longer exists"),
            Self::CallIdRequired => f.write_str("No current live call; specify a live callId"),
            Self::IncomingRingingCallRequired => f.write_str("Only an incoming ringing call can be answered"),
            Self::EstablishedCallRequired => f.write_str("The call must be established for this action"),
            Self::InvalidDtmf => f.write_str("DTMF must be 1–32 digits from 0–9, *, #, A–D"),
            Self::AccountApplyDisconnected => f.write_str("Account saved; engine disconnected before applying it"),
            Self::AccountApplyFailed(error) => write!(f, "Account saved, but applying it failed: {error}. Save again to retry."),
            Self::RegistrationDuringCall => f.write_str("Finish the current call before registering again"),
            Self::UnknownAccount => f.write_str("No saved SIP account has this ID; it may have been deleted. To choose another, list the saved accounts and use its ID."),
            Self::AccountInUse => f.write_str("Finish all calls before deleting the active account"),
            Self::SwitchDuringCall => f.write_str("Calls are in progress. Switch after they end, or finish them first."),
            Self::SwitchQueued(label) => write!(f, "Dialing is paused until the switch to {} runs after the current calls. Cancel the switch to dial.", crate::account::quoted(label)),
            Self::ActiveAccountMismatch(label) => write!(f, "The call was not placed: the active SIP account is {}, not the requested account. Dialing never changes accounts; switch accounts first, then check the status.", crate::account::quoted(label)),
            Self::AccountNotApplied => f.write_str("No SIP account is applied. Retry the switch or choose another account."),
            Self::SwitchFailed(error) => write!(f, "Account switch failed: {error}. Retry or choose another account."),
            Self::InvalidConfiguration(message) | Self::Storage(message) | Self::Account(message) => f.write_str(message),
            Self::Engine(error) => error.fmt(f),
        }
    }
}
impl std::error::Error for CommandError {}
