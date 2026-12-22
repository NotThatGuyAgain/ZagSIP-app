//! Owned intentions shared by the embedded engine and deterministic fixture.
use crate::{
    account::{Account, AccountProfile},
    model::{EngineSettings, SipLog},
};
use serde_json::Value;
use std::{
    future::Future,
    path::Path,
    pin::Pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
pub type Task<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type Sink = Arc<dyn Fn(EngineEvent) + Send + Sync>;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineError {
    AcknowledgmentTimeout,
    Rejected(String),
    Disconnected,
    Transport(String),
    Startup(String),
    Account(String),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AcknowledgmentTimeout => f.write_str("Engine acknowledgment timed out; the action may have occurred. Check call state before retrying."),
            Self::Disconnected => f.write_str("Native engine is disconnected"),
            Self::Rejected(message) | Self::Transport(message) | Self::Startup(message) | Self::Account(message) => f.write_str(message),
        }
    }
}
impl std::error::Error for EngineError {}

/// Only constructors that sanitize their input can mark a log as redacted.
/// Keep the marker off the wire and the payload immutable until runtime ingress.
///
/// ```compile_fail
/// use zagsip_core::{baresip::EngineLog, model::SipLog};
/// fn bypass(log: EngineLog) -> SipLog {
///     (*log).clone()
/// }
/// ```
pub struct EngineLog {
    log: SipLog,
    redacted: bool,
}

impl EngineLog {
    pub fn unredacted(log: SipLog) -> Self {
        Self {
            log,
            redacted: false,
        }
    }

    pub fn native(
        tx: bool,
        transport: &str,
        packet: &str,
        capture: crate::model::SipCapture,
    ) -> Self {
        Self {
            log: crate::diagnostics::native_sip_log(tx, transport, packet, capture),
            redacted: true,
        }
    }

    #[cfg(feature = "embedded-engine")]
    pub(crate) fn system(message: &str, level: &str) -> Self {
        Self {
            log: crate::diagnostics::system_log(message, level),
            redacted: true,
        }
    }

    #[cfg(feature = "embedded-engine")]
    pub(crate) fn priority(&self, live: impl FnOnce(&str) -> bool) -> crate::backlog::Priority {
        crate::backlog::priority(&self.log, live)
    }

    #[cfg(feature = "embedded-engine")]
    pub(crate) fn cost(&self) -> usize {
        crate::backlog::cost(&self.log)
    }

    /// Direct sinks may inspect packet text only after it has been sanitized.
    pub fn redacted_raw(&self) -> Option<&str> {
        self.redacted.then_some(self.log.raw.as_str())
    }

    pub fn into_redacted(mut self) -> SipLog {
        if !self.redacted {
            crate::diagnostics::redact_log(&mut self.log);
        }
        self.log
    }
}

pub enum EngineEvent {
    Message(Value),
    Log(EngineLog),
    Stopped(String),
    /// Emitted in order right after the engine replaced its account: earlier events came
    /// from the retired account, later ones from the new one.
    AccountReplaced,
}
pub enum Intent {
    ApplyAccount {
        profile: AccountProfile,
        password: String,
        /// The TURN password, empty unless the profile relays media through TURN.
        traversal_password: String,
        /// The account's RFC 5626 instance ID; empty unless the profile requests SIP outbound.
        sip_instance: String,
    },
    Register,
    RegistrationInfo,
    Dial(String),
    Answer(String),
    Hangup(Option<String>),
    Hold(String, bool),
    Mute(String, bool),
    Dtmf(String, String),
    Disconnect,
    /// Acknowledge durable shutdown admission; factory shutdown also joins the engine.
    Stop,
}
#[derive(Default)]
pub struct Reply {
    pub registered: bool,
}
pub trait Engine: Send + Sync {
    fn execute(&self, intent: Intent) -> Task<'_, Result<Reply, EngineError>>;
    fn is_closed(&self) -> bool;
}
pub trait EngineFactory: Send + Sync {
    fn start(
        &self,
        settings: EngineSettings,
        sink: Sink,
    ) -> Task<'_, Result<Arc<dyn Engine>, EngineError>>;
    fn shutdown(&self) -> Task<'_, ()> {
        Box::pin(async {})
    }
}
pub fn default_factory() -> Arc<dyn EngineFactory> {
    #[cfg(feature = "embedded-engine")]
    {
        Arc::new(crate::embedded::EmbeddedFactory::default())
    }
    #[cfg(not(feature = "embedded-engine"))]
    {
        Arc::new(Unavailable)
    }
}
#[cfg(not(feature = "embedded-engine"))]
struct Unavailable;
#[cfg(not(feature = "embedded-engine"))]
impl EngineFactory for Unavailable {
    fn start(&self, _: EngineSettings, _: Sink) -> Task<'_, Result<Arc<dyn Engine>, EngineError>> {
        Box::pin(async {
            Err(EngineError::Startup(
                "Build with embedded-engine, or inject an intent fixture in tests".into(),
            ))
        })
    }
}
pub struct Session {
    engine: Arc<dyn Engine>,
    directory: std::path::PathBuf,
    closed: AtomicBool,
}
pub use crate::registration::RegistrationInfo;
pub async fn start_with(
    factory: Arc<dyn EngineFactory>,
    settings: &EngineSettings,
    directory: &Path,
    sink: Sink,
) -> Result<Arc<Session>, EngineError> {
    Ok(Arc::new(Session {
        engine: factory.start(settings.clone(), sink).await?,
        directory: directory.into(),
        closed: AtomicBool::new(false),
    }))
}
impl Session {
    async fn send(&self, intent: Intent) -> Result<Reply, EngineError> {
        if self.is_closed() {
            return Err(EngineError::Disconnected);
        }
        self.engine.execute(intent).await.map_err(|e| match e {
            EngineError::Rejected(m) => EngineError::Rejected(crate::diagnostics::redact(&m)),
            EngineError::Account(m) => EngineError::Account(crate::diagnostics::redact(&m)),
            other => other,
        })
    }
    /// Check an account and read its credential without touching the engine.
    pub fn account_intent(&self, account: &Account) -> Result<Intent, EngineError> {
        for header in &account.profile.headers {
            crate::account::validate_header(header).map_err(EngineError::Account)?;
        }
        crate::account::validate_expiry(account.profile.registration_expiry_seconds)
            .map_err(EngineError::Account)?;
        crate::account::validate_sip_outbound(&account.profile).map_err(EngineError::Account)?;
        crate::account::validate_encryption(&account.profile).map_err(EngineError::Account)?;
        crate::account::validate_traversal(&account.profile).map_err(EngineError::Account)?;
        let password =
            crate::account::secret(&self.directory, account).map_err(EngineError::Account)?;
        let traversal_password = crate::account::traversal_secret(&self.directory, account)
            .map_err(EngineError::Account)?;
        let sip_instance = if !account.profile.sip_outbound {
            String::new()
        } else if account.sip_instance.is_empty() {
            crate::account::sip_instance(&self.directory, &account.id)
                .map_err(EngineError::Account)?
        } else {
            account.sip_instance.clone()
        };
        Ok(Intent::ApplyAccount {
            profile: account.profile.clone(),
            password,
            traversal_password,
            sip_instance,
        })
    }
    /// Replace the engine's account with one prepared by `account_intent`.
    pub async fn replace_account(&self, intent: Intent) -> Result<(), EngineError> {
        self.send(intent).await?;
        Ok(())
    }
    pub async fn apply_account(&self, account: &Account) -> Result<(), EngineError> {
        let intent = self.account_intent(account)?;
        self.replace_account(intent).await
    }
    pub async fn register(&self) -> Result<(), EngineError> {
        self.send(Intent::Register).await?;
        Ok(())
    }
    pub async fn registration_info(&self) -> Result<RegistrationInfo, EngineError> {
        Ok(RegistrationInfo {
            registered: self.send(Intent::RegistrationInfo).await?.registered,
        })
    }
    pub async fn dial(&self, target: &str) -> Result<(), EngineError> {
        self.send(Intent::Dial(target.into())).await?;
        Ok(())
    }
    pub async fn answer(&self, id: &str) -> Result<(), EngineError> {
        self.send(Intent::Answer(id.into())).await?;
        Ok(())
    }
    pub async fn hangup(&self, id: Option<&str>) -> Result<(), EngineError> {
        self.send(Intent::Hangup(id.map(str::to_owned))).await?;
        Ok(())
    }
    pub async fn hold(&self, id: &str, on: bool) -> Result<(), EngineError> {
        self.send(Intent::Hold(id.into(), on)).await?;
        Ok(())
    }
    pub async fn mute(&self, id: &str, on: bool) -> Result<(), EngineError> {
        self.send(Intent::Mute(id.into(), on)).await?;
        Ok(())
    }
    pub async fn dtmf(&self, id: &str, digits: &str) -> Result<(), EngineError> {
        self.send(Intent::Dtmf(id.into(), digits.into())).await?;
        Ok(())
    }
    pub async fn shutdown(&self) {
        if !self.closed.swap(true, Ordering::AcqRel) {
            let _ = self.engine.execute(Intent::Disconnect).await;
        }
    }
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire) || self.engine.is_closed()
    }
}
pub fn prepare_account(directory: &Path) -> Result<String, String> {
    let profile = crate::account::saved(directory)?.ok_or("Save a SIP account first")?;
    if profile.register_account && !profile.has_password {
        return Err("Enter the SIP password; no saved secret is available".into());
    }
    if crate::account::uses_traversal_credentials(&profile) && !profile.has_traversal_password {
        return Err("Enter the TURN password; no saved secret is available".into());
    }
    Ok(crate::account::address(&profile))
}
pub fn saved_address(directory: &Path) -> String {
    let profile = crate::account::load(directory);
    if profile.server.is_empty() {
        String::new()
    } else {
        crate::account::address(&profile)
    }
}
#[cfg(feature = "test-fixture")]
pub mod fixture;

#[cfg(all(feature = "embedded-engine", feature = "test-fixture"))]
pub use crate::embedded::NativeFaults;
#[cfg(feature = "embedded-engine")]
pub use crate::embedded::{EmbeddedConfig, EmbeddedFactory};
