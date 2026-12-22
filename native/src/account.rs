use crate::model::EngineSettings;
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};
use uuid::Uuid;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Header {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountProfile {
    /// Local label shown in ZagSIP; never sent to the provider (unlike `display_name`).
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub headers: Vec<Header>,
    /// Host[:port] that receives REGISTER and INVITE, unless an outbound proxy is set.
    pub server: String,
    /// Domain in `sip:username@domain`; blank uses `server`.
    #[serde(default)]
    pub domain: String,
    pub username: String,
    #[serde(default)]
    pub auth_username: String,
    #[serde(default)]
    pub outbound_proxy: String,
    #[serde(default = "default_transport")]
    pub transport: String,
    #[serde(default = "registration_enabled")]
    pub register_account: bool,
    #[serde(default = "default_expiry")]
    pub registration_expiry_seconds: u32,
    /// Request an RFC 5626 SIP outbound flow for registration. The engine then sends SIP
    /// keep-alives on that flow, but only when the registrar answers `Require: outbound`.
    /// This concerns SIP signaling only; media traversal is separate.
    #[serde(default)]
    pub sip_outbound: bool,
    /// How media addresses are discovered: `off`, `stun`, `turn` or `ice`. This concerns
    /// RTP only; SIP signaling routing and keep-alive are separate settings.
    #[serde(default = "traversal_off")]
    pub media_traversal: String,
    /// STUN/TURN server as host[:port]. Optional for ICE, which then offers host
    /// candidates only.
    #[serde(default)]
    pub traversal_server: String,
    /// Transport to a TURN server: `udp` or `tcp`. STUN and ICE always use UDP.
    #[serde(default = "default_transport")]
    pub traversal_transport: String,
    /// Whether the ICE server is a `stun` or a `turn` server.
    #[serde(default = "default_ice_server_kind")]
    pub ice_server_kind: String,
    #[serde(default)]
    pub traversal_username: String,
    /// SDES-SRTP policy for call audio: `off`, `optional` or `required`. It does not show
    /// what a call negotiated; see `model::MediaSecurity`.
    #[serde(default = "encryption_off")]
    pub media_encryption: String,
    /// Derived from the credential store on every read; never persisted.
    #[serde(default)]
    pub has_password: bool,
    /// Derived from the credential store on every read; never persisted.
    #[serde(default)]
    pub has_traversal_password: bool,
}
fn traversal_off() -> String {
    "off".into()
}
fn encryption_off() -> String {
    "off".into()
}
fn default_ice_server_kind() -> String {
    "stun".into()
}
fn registration_enabled() -> bool {
    true
}
fn default_expiry() -> u32 {
    300
}

impl AccountProfile {
    /// Baresip uses a zero interval for an account that sends no REGISTER.
    #[cfg(any(feature = "embedded-engine", feature = "test-fixture"))]
    pub(crate) fn register_interval(&self) -> u32 {
        if self.register_account {
            self.registration_expiry_seconds
        } else {
            0
        }
    }
}

impl Default for AccountProfile {
    fn default() -> Self {
        Self {
            name: String::new(),
            display_name: String::new(),
            headers: Vec::new(),
            server: String::new(),
            domain: String::new(),
            username: String::new(),
            auth_username: String::new(),
            outbound_proxy: String::new(),
            transport: default_transport(),
            has_password: false,
            register_account: registration_enabled(),
            registration_expiry_seconds: default_expiry(),
            sip_outbound: false,
            media_encryption: encryption_off(),
            media_traversal: traversal_off(),
            traversal_server: String::new(),
            traversal_transport: default_transport(),
            ice_server_kind: default_ice_server_kind(),
            traversal_username: String::new(),
            has_traversal_password: false,
        }
    }
}

fn default_transport() -> String {
    "udp".into()
}

/// One saved account. The ID is opaque and survives rename and restart.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    #[serde(flatten)]
    pub profile: AccountProfile,
    /// The RFC 5626 instance ID (`+sip.instance`): a random UUID drawn once per account and
    /// saved with it, so it survives restart and rename and differs between installs. It is
    /// separate from the ID, which also keys the credential store.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sip_instance: String,
    /// Why this account's saved password cannot be read, if it cannot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_error: Option<String>,
}

/// Every saved account and the selected one.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Accounts {
    pub selected: Option<String>,
    pub accounts: Vec<Account>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountInput {
    /// The account to update. `None` updates the selected account, or creates the first
    /// account when none exist yet.
    #[serde(default)]
    pub id: Option<String>,
    #[serde(flatten)]
    pub profile: AccountProfile,
    #[serde(default)]
    pub password: String,
    /// TURN password. Blank keeps the account's saved one.
    #[serde(default)]
    pub traversal_password: String,
}

const FILE: &str = "accounts.json";
const LEGACY_FILE: &str = "account-profile.json";
/// 2 split the version 1 `registrar` into `server` and `domain`.
const VERSION: u32 = 2;
/// The legacy profile always migrates to this ID, so a retried migration overwrites its
/// own credential instead of leaving an orphan behind.
const MIGRATED_ID: &str = "legacy";

#[derive(Serialize, Deserialize)]
struct Stored {
    version: u32,
    /// Stored under its original key, so existing collections keep their selection.
    #[serde(rename = "active")]
    selected: Option<String>,
    accounts: Vec<Account>,
}

/// Read the collection, migrating the single legacy profile on first use.
fn stored(directory: &Path) -> Result<Stored, String> {
    match fs::read(directory.join(FILE)) {
        Ok(raw) => {
            let damaged = |e: serde_json::Error| {
                format!("The saved SIP accounts are damaged ({e}). Restore {FILE} from a backup or remove it and add the accounts again.")
            };
            let mut value: serde_json::Value = serde_json::from_slice(&raw).map_err(damaged)?;
            match value["version"].as_u64() {
                Some(1) => {
                    if let Some(accounts) = value["accounts"].as_array_mut() {
                        accounts.iter_mut().for_each(upgrade_profile);
                    }
                }
                Some(version) if version > VERSION as u64 => {
                    return Err("The saved SIP accounts were written by a newer ZagSIP".into())
                }
                _ => {}
            }
            // An upgraded collection is written as the current version on the next save.
            let stored: Stored = serde_json::from_value(value).map_err(damaged)?;
            // The credential store reserves this separator for its account and purpose keys.
            if stored.accounts.iter().any(|a| a.id.contains(['|', '\0'])) {
                return Err(
                    "Invalid account ID in accounts.json. Restore the account file from a backup."
                        .into(),
                );
            }
            Ok(stored)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => migrate(directory),
        Err(e) => Err(format!("Cannot read the saved SIP accounts: {e}")),
    }
}

/// Version 1 profiles used `registrar` both as the server and as the identity domain. A
/// blank domain keeps that identity, so the profile registers exactly as before.
fn upgrade_profile(profile: &mut serde_json::Value) {
    if let Some(profile) = profile.as_object_mut() {
        if let Some(registrar) = profile.remove("registrar") {
            profile.insert("server".into(), registrar);
            profile.insert("domain".into(), "".into());
        }
    }
}

/// Copy the legacy profile and credential into the collection. The originals are removed
/// only after the collection is written, so a failure leaves them in place for a retry.
fn migrate(directory: &Path) -> Result<Stored, String> {
    let mut stored = Stored {
        version: VERSION,
        selected: None,
        accounts: vec![],
    };
    let raw = match fs::read(directory.join(LEGACY_FILE)) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(stored),
        Err(e) => return Err(format!("Cannot read the saved SIP account: {e}")),
    };
    let damaged = |e: serde_json::Error| {
        format!("The saved SIP account is damaged ({e}). Save the account again.")
    };
    let mut value = serde_json::from_slice(&raw).map_err(damaged)?;
    upgrade_profile(&mut value);
    let mut profile: AccountProfile = serde_json::from_value(value).map_err(damaged)?;
    let password = crate::secret::load_legacy(directory)
        .map_err(|e| format!("Cannot move the saved SIP password: {e}"))?;
    if let Some(password) = &password {
        crate::secret::save(directory, MIGRATED_ID, password)
            .map_err(|e| format!("Cannot move the saved SIP password: {e}"))?;
    }
    profile.name = default_name(&profile, &[]);
    stored.selected = Some(MIGRATED_ID.into());
    stored.accounts.push(Account {
        id: MIGRATED_ID.into(),
        profile,
        // Every migrated install shares the ID, never the instance.
        sip_instance: new_sip_instance(),
        credential_error: None,
    });
    if let Err(error) = write(directory, &stored) {
        if password.is_some() {
            let _ = crate::secret::remove(directory, MIGRATED_ID);
        }
        return Err(error);
    }
    // The collection now takes precedence over the originals; leftover cleanup is harmless.
    let _ = fs::remove_file(directory.join(LEGACY_FILE));
    let _ = crate::secret::remove_legacy(directory);
    Ok(stored)
}

/// Replace the collection atomically so a failed write never leaves a partial file. An
/// account saved before SIP outbound existed gets its instance ID with this write.
fn write(directory: &Path, stored: &Stored) -> Result<(), String> {
    let accounts = stored
        .accounts
        .iter()
        .cloned()
        .map(|mut account| {
            if account.sip_instance.is_empty() {
                account.sip_instance = new_sip_instance();
            }
            account.profile.has_password = false;
            account.profile.has_traversal_password = false;
            account.credential_error = None;
            account
        })
        .collect();
    let raw = serde_json::to_vec_pretty(&Stored {
        version: VERSION,
        selected: stored.selected.clone(),
        accounts,
    })
    .map_err(|e| e.to_string())?;
    let temporary = directory.join(format!("{FILE}.tmp"));
    fs::write(&temporary, raw)
        .and_then(|_| fs::rename(&temporary, directory.join(FILE)))
        .map_err(|e| format!("Cannot save the SIP accounts: {e}"))
}

/// A name in curly quotes, as shown in messages.
pub(crate) fn quoted(name: &str) -> String {
    format!("\u{201c}{name}\u{201d}")
}

fn unreadable(name: &str, error: String) -> String {
    format!(
        "Cannot read the saved password for {}: {error}",
        quoted(name)
    )
}

fn traversal_unreadable(name: &str, error: &str) -> String {
    format!(
        "Cannot read the saved TURN password for {}: {error}",
        quoted(name)
    )
}

fn traversal_missing(name: &str) -> String {
    format!(
        "Enter the TURN password for {}; no saved password is available",
        quoted(name)
    )
}

/// Fill in credential availability, which is never persisted.
fn with_credential(directory: &Path, mut account: Account) -> Account {
    match crate::secret::load(directory, &account.id) {
        Ok(secret) => account.profile.has_password = secret.is_some(),
        Err(error) => {
            account.profile.has_password = false;
            account.credential_error = Some(unreadable(&account.profile.name, error));
        }
    }
    match crate::secret::load_traversal(directory, &account.id) {
        Ok(secret) => account.profile.has_traversal_password = secret.is_some(),
        Err(error) => {
            account.profile.has_traversal_password = false;
            // Only an account that relays through TURN depends on this credential.
            if uses_traversal_credentials(&account.profile) && account.credential_error.is_none() {
                account.credential_error =
                    Some(traversal_unreadable(&account.profile.name, &error));
            }
        }
    }
    account
}

impl Accounts {
    pub fn is_selected(&self, id: &str) -> bool {
        self.selected.as_deref() == Some(id)
    }
}

/// The ID of the selected account, without reading any credential.
pub fn selected_id(directory: &Path) -> Result<Option<String>, String> {
    Ok(stored(directory)?.selected)
}

/// Select `id` for use from now on, including after restart.
pub fn select(directory: &Path, id: &str) -> Result<(), String> {
    let mut stored = stored(directory)?;
    if !stored.accounts.iter().any(|a| a.id == id) {
        return Err("This account no longer exists".into());
    }
    stored.selected = Some(id.into());
    write(directory, &stored)
}

/// Every saved account with its credential availability.
pub fn list(directory: &Path) -> Result<Accounts, String> {
    let stored = stored(directory)?;
    Ok(Accounts {
        selected: stored.selected,
        accounts: stored
            .accounts
            .into_iter()
            .map(|account| with_credential(directory, account))
            .collect(),
    })
}

/// The selected account, if one is selected.
pub fn selected(directory: &Path) -> Result<Option<Account>, String> {
    let stored = stored(directory)?;
    Ok(stored
        .accounts
        .into_iter()
        .find(|account| Some(&account.id) == stored.selected.as_ref())
        .map(|account| with_credential(directory, account)))
}

/// The selected profile, or an empty one when there is none or it cannot be read.
pub fn load(directory: &Path) -> AccountProfile {
    selected(directory)
        .ok()
        .flatten()
        .map(|account| account.profile)
        .unwrap_or_else(|| AccountProfile {
            transport: default_transport(),
            ..Default::default()
        })
}

/// The selected profile, distinguishing "none saved" (`None`) from saved accounts that
/// cannot be read back or whose password cannot be read.
pub fn saved(directory: &Path) -> Result<Option<AccountProfile>, String> {
    match selected(directory)? {
        Some(Account {
            credential_error: Some(error),
            ..
        }) => Err(error),
        account => Ok(account.map(|account| account.profile)),
    }
}

/// The domain in the account's SIP identity.
fn identity_domain(profile: &AccountProfile) -> &str {
    if profile.domain.is_empty() {
        &profile.server
    } else {
        &profile.domain
    }
}

/// Whether the identity domain differs from the server that receives requests.
fn separate_domain(profile: &AccountProfile) -> bool {
    !profile.domain.is_empty() && !profile.domain.eq_ignore_ascii_case(&profile.server)
}

/// The address of record shown for a profile before the engine reports one.
pub fn address(profile: &AccountProfile) -> String {
    format!("sip:{}@{}", profile.username, identity_domain(profile))
}

/// How the engine identifies and routes an account.
///
/// REGISTER is sent to `sip:domain;transport=…` and dialed numbers complete to
/// `sip:number@domain;transport=…`, both from `aor`. From and To carry the address of
/// record. Without a route, requests go to the domain's host and port. The route, when
/// present, is the single loose Route of REGISTER and INVITE and decides the next hop
/// and its transport. SIP outbound needs a route for its flow, so without a proxy it routes
/// through the server.
#[derive(Debug, PartialEq)]
pub struct Addressing {
    pub aor: String,
    pub auth_username: String,
    pub route: String,
}

pub fn addressing(profile: &AccountProfile) -> Addressing {
    let route = if !profile.outbound_proxy.is_empty() {
        // The engine appends `;lr` to every Route itself.
        profile
            .outbound_proxy
            .split(';')
            .filter(|param| !param.eq_ignore_ascii_case("lr"))
            .collect::<Vec<_>>()
            .join(";")
    } else if separate_domain(profile) || profile.sip_outbound {
        format!("sip:{};transport={}", profile.server, profile.transport)
    } else {
        String::new()
    };
    Addressing {
        aor: format!(
            "sip:{}@{};transport={}",
            profile.username,
            identity_domain(profile),
            profile.transport
        ),
        auth_username: if profile.auth_username.is_empty() {
            profile.username.clone()
        } else {
            profile.auth_username.clone()
        },
        route,
    }
}

fn value(value: &str, name: &str, required: bool) -> Result<(), String> {
    if (required && value.is_empty())
        || value.len() > 256
        || value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "\";<>".contains(c))
    {
        return Err(format!("{name} must be at most 256 characters without spaces, quotes, semicolons, or angle brackets"));
    }
    Ok(())
}

/// The engine receives the password through its own setter, so only line breaks and other
/// control characters are refused.
fn password(password: &str) -> Result<(), String> {
    secret_text(password, "Password")
}

fn secret_text(secret: &str, name: &str) -> Result<(), String> {
    if secret.is_empty() || secret.len() > 256 || secret.chars().any(char::is_control) {
        return Err(format!(
            "{name} must be at most 256 bytes without line breaks or other control characters"
        ));
    }
    Ok(())
}

/// Whether the account relays media through a TURN server, which needs a username and the
/// account's saved TURN password.
pub fn uses_traversal_credentials(profile: &AccountProfile) -> bool {
    match profile.media_traversal.as_str() {
        "turn" => true,
        "ice" => profile.ice_server_kind == "turn",
        _ => false,
    }
}

pub(crate) fn validate_encryption(profile: &AccountProfile) -> Result<(), String> {
    if !["off", "optional", "required"].contains(&profile.media_encryption.as_str()) {
        return Err("Choose audio encryption Off, Optional, or Required".into());
    }
    Ok(())
}

/// The engine's SRTP policy: 0 off, 1 optional, 2 required. An unknown value never
/// weakens to a lower policy; `validate_encryption` refuses it earlier.
#[cfg(feature = "embedded-engine")]
pub(crate) fn media_security(policy: &str) -> i32 {
    match policy {
        "off" => 0,
        "optional" => 1,
        _ => 2,
    }
}

pub(crate) fn validate_traversal(profile: &AccountProfile) -> Result<(), String> {
    let mode = profile.media_traversal.as_str();
    if !["off", "stun", "turn", "ice"].contains(&mode) {
        return Err("Choose media traversal Off, STUN, TURN, or ICE".into());
    }
    if !["udp", "tcp"].contains(&profile.traversal_transport.as_str()) {
        return Err("The TURN transport must be UDP or TCP".into());
    }
    if !["stun", "turn"].contains(&profile.ice_server_kind.as_str()) {
        return Err("Choose a STUN or TURN server for ICE".into());
    }
    if !profile.traversal_server.is_empty() && !host_port(&profile.traversal_server) {
        return Err(
            "Enter the media traversal server as host[:port], for example turn.example.com:3478"
                .into(),
        );
    }
    value(&profile.traversal_username, "TURN username", false)?;
    if profile.traversal_server.is_empty() {
        match mode {
            "stun" => return Err("Enter the STUN server, or turn media traversal off".into()),
            "turn" => return Err("Enter the TURN server, or turn media traversal off".into()),
            "ice" if profile.ice_server_kind == "turn" => {
                return Err("Enter the TURN server for ICE, or choose a STUN server".into())
            }
            _ => {}
        }
    }
    if uses_traversal_credentials(profile) && profile.traversal_username.is_empty() {
        return Err("Enter the TURN username".into());
    }
    Ok(())
}

/// How the engine gathers media addresses for an account. `server` is a STUN/TURN URI as
/// the engine decodes it and never carries credentials; the TURN password is passed to the
/// engine separately when `credentials` is set.
#[derive(Debug, Default, PartialEq)]
pub struct MediaNat {
    /// The engine's media NAT module (`stun`, `turn` or `ice`), or empty for none.
    pub module: &'static str,
    pub server: String,
    pub username: String,
    pub credentials: bool,
}

pub fn media_nat(profile: &AccountProfile) -> MediaNat {
    let server = &profile.traversal_server;
    match profile.media_traversal.as_str() {
        // The pinned stun module accepts only stun: URIs over UDP.
        "stun" => MediaNat {
            module: "stun",
            server: format!("stun:{server}"),
            ..Default::default()
        },
        // The pinned turn module allocates over UDP or TCP.
        "turn" => MediaNat {
            module: "turn",
            server: format!("turn:{server}?transport={}", profile.traversal_transport),
            username: profile.traversal_username.clone(),
            credentials: true,
        },
        // The pinned ice module gathers through stun: or turn: over UDP only, or offers host
        // candidates only without a server.
        "ice" => {
            let turn = profile.ice_server_kind == "turn";
            MediaNat {
                module: "ice",
                server: if server.is_empty() {
                    String::new()
                } else {
                    format!("{}:{server}", if turn { "turn" } else { "stun" })
                },
                username: if turn {
                    profile.traversal_username.clone()
                } else {
                    String::new()
                },
                credentials: turn,
            }
        }
        _ => MediaNat::default(),
    }
}

/// The engine maintains a SIP outbound flow only for the registrations it sends.
pub(crate) fn validate_sip_outbound(profile: &AccountProfile) -> Result<(), String> {
    if profile.sip_outbound && !profile.register_account {
        return Err(
            "SIP outbound needs registration. Turn on Register account or turn SIP outbound off."
                .into(),
        );
    }
    Ok(())
}

/// A new RFC 5626 instance ID, in the hyphenated lowercase form baresip writes as
/// `<urn:uuid:…>`.
fn new_sip_instance() -> String {
    Uuid::new_v4().hyphenated().to_string()
}

/// The account's saved RFC 5626 instance ID. An account saved before SIP outbound existed
/// and never saved since gets one now, saved before it is used, so it never changes.
pub fn sip_instance(directory: &Path, id: &str) -> Result<String, String> {
    let find = |stored: &Stored| {
        stored
            .accounts
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.sip_instance.clone())
            .ok_or_else(|| "This account no longer exists".to_owned())
    };
    let stored = stored(directory)?;
    let instance = find(&stored)?;
    if !instance.is_empty() {
        return Ok(instance);
    }
    write(directory, &stored)?;
    find(&self::stored(directory)?)
}

pub(crate) fn validate_expiry(seconds: u32) -> Result<(), String> {
    if !(1..=86400).contains(&seconds) {
        return Err("Requested registration expiry must be 1 to 86400 seconds".into());
    }
    Ok(())
}

pub(crate) fn validate(profile: &AccountProfile) -> Result<(), String> {
    validate_expiry(profile.registration_expiry_seconds)?;
    if profile.name.trim().chars().count() > 64 || profile.name.chars().any(char::is_control) {
        return Err("Account name must be at most 64 characters without control characters".into());
    }
    if profile.display_name.chars().count() > 64
        || profile
            .display_name
            .chars()
            .any(|c| c.is_control() || "\"\\<>".contains(c))
    {
        return Err("Display name must be at most 64 characters without quotes, backslashes, angle brackets, or control characters".into());
    }
    if profile.headers.len() > 64 {
        return Err("Use at most 64 custom headers".into());
    }
    for header in &profile.headers {
        validate_header(header)?;
    }
    if !host_port(&profile.server) {
        return Err(
            "Enter the server as host[:port], for example sip.example.com:5060 or [2001:db8::1]:5060"
                .into(),
        );
    }
    if !profile.domain.is_empty() && !host_port(&profile.domain) {
        return Err("Enter the domain as host[:port] without sip: or a username".into());
    }
    value(&profile.username, "SIP username", true)?;
    value(&profile.auth_username, "Authentication username", false)?;
    if profile.username.contains(['@', ':', '/', '?']) {
        return Err("Enter the SIP username without sip: or @domain".into());
    }
    if !["udp", "tcp", "tls"].contains(&profile.transport.as_str()) {
        return Err("Choose UDP, TCP, or TLS".into());
    }
    if !profile.outbound_proxy.is_empty() {
        proxy(&profile.outbound_proxy)?;
        if separate_domain(profile) {
            return Err("Every request goes through the outbound proxy, so a server separate from the domain would never be used. Leave the domain blank or remove the proxy.".into());
        }
    }
    validate_sip_outbound(profile)?;
    validate_encryption(profile)?;
    validate_traversal(profile)
}

/// A hostname, IPv4 address or bracketed IPv6 address, with an optional port.
fn host_port(value: &str) -> bool {
    let (host, port) = match value.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((ip, "")) if ip.parse::<std::net::Ipv6Addr>().is_ok() => (None, None),
            Some((ip, rest)) if ip.parse::<std::net::Ipv6Addr>().is_ok() => {
                match rest.strip_prefix(':') {
                    Some(port) => (None, Some(port)),
                    None => return false,
                }
            }
            _ => return false,
        },
        None => match value.split_once(':') {
            Some((host, port)) => (Some(host), Some(port)),
            None => (Some(value), None),
        },
    };
    let host_ok = host.map_or(true, |host| {
        host.len() <= 253
            // A fully qualified name may end in a dot.
            && host.strip_suffix('.').unwrap_or(host).split('.').all(|label| {
                (1..=63).contains(&label.len())
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    && !label.starts_with('-')
                    && !label.ends_with('-')
            })
    });
    let port_ok = match port {
        None => true,
        Some(port) => {
            !port.is_empty()
                && port.bytes().all(|b| b.is_ascii_digit())
                && port.parse::<u16>().is_ok_and(|port| port > 0)
        }
    };
    host_ok && port_ok
}

/// A `sip:host[:port]` URI with optional parameters, as the engine can route through it.
fn proxy(uri: &str) -> Result<(), String> {
    let invalid = || {
        "Enter the outbound proxy as sip:host[:port] with optional parameters such as ;transport=tcp"
            .to_string()
    };
    if uri.len() > 256 {
        return Err(invalid());
    }
    let scheme = |scheme: &str| {
        uri.get(..scheme.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(scheme))
    };
    if scheme("sips:") {
        return Err(
            "The SIP engine cannot route through sips: proxies; use sip:host;transport=tls".into(),
        );
    }
    if !scheme("sip:") {
        return Err(invalid());
    }
    let rest = &uri["sip:".len()..];
    let mut parts = rest.split(';');
    if !host_port(parts.next().unwrap_or_default()) {
        return Err(invalid());
    }
    for param in parts {
        let (name, value) = match param.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (param, None),
        };
        let paramchars = |s: &str| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.!~*'()[]/:&+$%".contains(&b))
        };
        if !paramchars(name) || value.is_some_and(|value| !paramchars(value)) {
            return Err(invalid());
        }
        if name.eq_ignore_ascii_case("transport")
            && !value.is_some_and(|value| {
                ["udp", "tcp", "tls"]
                    .iter()
                    .any(|t| value.eq_ignore_ascii_case(t))
            })
        {
            return Err("The outbound proxy transport must be udp, tcp, or tls".into());
        }
    }
    Ok(())
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// The first of `base`, `base 2`, `base 3`… that no other account uses.
fn unique_name(base: &str, others: &[&Account]) -> String {
    let taken = |name: &str| others.iter().any(|a| same_name(&a.profile.name, name));
    if !taken(base) {
        return base.into();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|name| !taken(name))
        .unwrap()
}

/// `username@domain`, numbered when another account already uses it.
fn default_name(profile: &AccountProfile, others: &[&Account]) -> String {
    let base: String = format!("{}@{}", profile.username, identity_domain(profile))
        .chars()
        .take(58)
        .collect();
    unique_name(&base, others)
}

/// Validate a profile and settle its name: blank takes `fallback`, otherwise it must not
/// match another account's name.
fn settle(
    mut profile: AccountProfile,
    others: &[&Account],
    fallback: impl FnOnce(&AccountProfile) -> String,
) -> Result<AccountProfile, String> {
    validate(&profile)?;
    profile.name = profile.name.trim().into();
    if profile.name.is_empty() {
        profile.name = fallback(&profile);
    } else if others
        .iter()
        .any(|a| same_name(&a.profile.name, &profile.name))
    {
        return Err(format!(
            "An account named {} already exists",
            quoted(&profile.name)
        ));
    }
    Ok(profile)
}

/// Save one account and return its ID. A blank password keeps that account's saved one.
pub fn save_account(directory: &Path, input: AccountInput) -> Result<String, String> {
    let mut stored = stored(directory)?;
    let id = match input.id.clone().or_else(|| stored.selected.clone()) {
        Some(id) => id,
        None if stored.accounts.is_empty() => return insert(directory, &mut stored, input, true),
        None => return Err("Choose which account to save".into()),
    };
    let Some(index) = stored.accounts.iter().position(|a| a.id == id) else {
        return Err("This account no longer exists".into());
    };
    let current = stored.accounts[index].profile.name.clone();
    let others: Vec<&Account> = stored.accounts.iter().filter(|a| a.id != id).collect();
    let profile = settle(input.profile, &others, |_| current)?;
    let previous = crate::secret::load(directory, &id);
    if input.password.is_empty() {
        // A blank password keeps the saved one, so it must be readable.
        if previous
            .as_ref()
            .map_err(|e| unreadable(&profile.name, e.clone()))?
            .is_none()
            && profile.register_account
        {
            return Err(format!(
                "Enter the SIP password for {}; no saved password is available",
                quoted(&profile.name)
            ));
        }
    } else {
        password(&input.password)?;
    }
    let traversal = traversal_input(&profile, &input.traversal_password)?;
    let previous_traversal = crate::secret::load_traversal(directory, &id);
    if traversal.is_empty() && uses_traversal_credentials(&profile) {
        // A blank TURN password keeps the saved one, so it must be readable.
        if previous_traversal
            .as_ref()
            .map_err(|e| traversal_unreadable(&profile.name, e))?
            .is_none()
        {
            return Err(traversal_missing(&profile.name));
        }
    }
    if !input.password.is_empty() {
        crate::secret::save(directory, &id, &input.password)?;
    }
    let restore_password = || {
        input.password.is_empty()
            || restore(
                &previous,
                |p| crate::secret::save(directory, &id, p),
                || crate::secret::remove(directory, &id),
            )
    };
    let restore_traversal = || {
        traversal.is_empty()
            || restore(
                &previous_traversal,
                |p| crate::secret::save_traversal(directory, &id, p),
                || crate::secret::remove_traversal(directory, &id),
            )
    };
    if !traversal.is_empty() {
        if let Err(error) = crate::secret::save_traversal(directory, &id, traversal) {
            let error = traversal_unsaved(&profile.name, &error);
            return Err(restore_result(error, restore_password(), true));
        }
    }
    stored.accounts[index].profile = profile;
    if let Err(error) = write(directory, &stored) {
        return Err(restore_result(
            error,
            restore_password(),
            restore_traversal(),
        ));
    }
    Ok(id)
}

/// The TURN password to save: checked when entered, and ignored when the account does not
/// relay through TURN, so no unused secret is stored.
fn traversal_input<'a>(profile: &AccountProfile, secret: &'a str) -> Result<&'a str, String> {
    if secret.is_empty() || !uses_traversal_credentials(profile) {
        return Ok("");
    }
    secret_text(secret, "TURN password")?;
    Ok(secret)
}

fn traversal_unsaved(name: &str, error: &str) -> String {
    format!(
        "Cannot save the TURN password for {}: {error}. Check the credential store and try again.",
        quoted(name)
    )
}

/// A replacement for a previously unreadable credential cannot be rolled back.
fn restore(
    previous: &Result<Option<String>, String>,
    save: impl FnOnce(&str) -> Result<(), String>,
    remove: impl FnOnce() -> Result<(), String>,
) -> bool {
    match previous {
        Ok(Some(previous)) => save(previous),
        Ok(None) => remove(),
        Err(_) => return false,
    }
    .is_ok()
}

fn restore_result(mut error: String, sip: bool, turn: bool) -> String {
    for (restored, kind) in [(sip, "SIP"), (turn, "TURN")] {
        if !restored {
            error.push_str(&format!(
                " Could not restore the previous {kind} password. Enter it again."
            ));
        }
    }
    error
}

/// Add an account with a new ID to `stored` and write it. The credential is written first
/// and withdrawn again if the collection cannot be saved.
fn insert(
    directory: &Path,
    stored: &mut Stored,
    input: AccountInput,
    activate: bool,
) -> Result<String, String> {
    let others: Vec<&Account> = stored.accounts.iter().collect();
    let profile = settle(input.profile, &others, |profile| {
        default_name(profile, &others)
    })?;
    if profile.register_account && input.password.is_empty() {
        return Err(format!(
            "Enter the SIP password for {}",
            quoted(&profile.name)
        ));
    }
    if !input.password.is_empty() {
        password(&input.password)?;
    }
    let traversal = traversal_input(&profile, &input.traversal_password)?;
    if traversal.is_empty() && uses_traversal_credentials(&profile) {
        return Err(format!(
            "Enter the TURN password for {}",
            quoted(&profile.name)
        ));
    }
    let id = Uuid::new_v4().simple().to_string();
    if !input.password.is_empty() {
        crate::secret::save(directory, &id, &input.password)?;
    }
    if !traversal.is_empty() {
        if let Err(error) = crate::secret::save_traversal(directory, &id, traversal) {
            let _ = crate::secret::remove(directory, &id);
            return Err(traversal_unsaved(&profile.name, &error));
        }
    }
    stored.accounts.push(Account {
        id: id.clone(),
        profile,
        sip_instance: new_sip_instance(),
        credential_error: None,
    });
    let previous = stored.selected.clone();
    if activate {
        stored.selected = Some(id.clone());
    }
    if let Err(error) = write(directory, stored) {
        stored.accounts.pop();
        stored.selected = previous;
        let _ = crate::secret::remove(directory, &id);
        let _ = crate::secret::remove_traversal(directory, &id);
        return Err(error);
    }
    Ok(id)
}

/// Add a new account and return its ID. It is selected only when it is the first one.
pub fn create(directory: &Path, input: AccountInput) -> Result<String, String> {
    let mut stored = stored(directory)?;
    let first = stored.accounts.is_empty();
    insert(directory, &mut stored, input, first)
}

/// Copy an account's settings into a new, unselected account named "… copy". The SIP and TURN
/// passwords are copied only when `copy_password` is set; otherwise the copy has none.
pub fn duplicate(directory: &Path, id: &str, copy_password: bool) -> Result<String, String> {
    let mut stored = stored(directory)?;
    let source = stored
        .accounts
        .iter()
        .find(|a| a.id == id)
        .ok_or("This account no longer exists")?;
    let mut profile = source.profile.clone();
    let others: Vec<&Account> = stored.accounts.iter().collect();
    let base: String = source.profile.name.chars().take(53).collect();
    profile.name = unique_name(&format!("{base} copy"), &others);
    let password = if copy_password {
        let name = &source.profile.name;
        crate::secret::load(directory, id).map_err(|e| unreadable(name, e))?
    } else {
        None
    };
    let traversal = if copy_password {
        // A TURN password that the source does not use is copied when readable, but an
        // unreadable one does not block the duplicate.
        match crate::secret::load_traversal(directory, id) {
            Ok(traversal) => traversal,
            Err(_) if !uses_traversal_credentials(&source.profile) => None,
            Err(e) => return Err(traversal_unreadable(&source.profile.name, &e)),
        }
    } else {
        None
    };
    if copy_password && password.is_none() && traversal.is_none() {
        return Err(format!(
            "{} has no saved password to copy",
            quoted(&source.profile.name)
        ));
    }
    let copy = Uuid::new_v4().simple().to_string();
    if let Some(password) = &password {
        crate::secret::save(directory, &copy, password)?;
    }
    if let Some(traversal) = &traversal {
        if let Err(error) = crate::secret::save_traversal(directory, &copy, traversal) {
            let _ = crate::secret::remove(directory, &copy);
            return Err(traversal_unsaved(&profile.name, &error));
        }
    }
    stored.accounts.push(Account {
        id: copy.clone(),
        profile,
        // A copy is a separate SIP instance.
        sip_instance: new_sip_instance(),
        credential_error: None,
    });
    if let Err(error) = write(directory, &stored) {
        let _ = crate::secret::remove(directory, &copy);
        let _ = crate::secret::remove_traversal(directory, &copy);
        return Err(error);
    }
    Ok(copy)
}

/// Remove an account and its saved SIP and TURN passwords. Deleting the selected account leaves
/// no account selected. The passwords are removed first; if that fails the account is kept.
pub fn delete(directory: &Path, id: &str) -> Result<(), String> {
    let mut stored = stored(directory)?;
    let index = stored
        .accounts
        .iter()
        .position(|a| a.id == id)
        .ok_or("This account no longer exists")?;
    let name = quoted(&stored.accounts[index].profile.name);
    crate::secret::remove_traversal(directory, id).map_err(|e| {
        format!("Cannot remove the TURN password for {name}: {e}. The account was kept; try again.")
    })?;
    crate::secret::remove(directory, id).map_err(|e| {
        format!("Cannot delete {name}: {e}. The account was kept, but any saved TURN password was removed; try again.")
    })?;
    stored.accounts.remove(index);
    if stored.selected.as_deref() == Some(id) {
        stored.selected = None;
    }
    write(directory, &stored).map_err(|e| {
        format!("The saved passwords for {name} were removed, but the account could not be deleted: {e}. Enter its passwords again or try again.")
    })
}

/// Save the selected account (or create the first one) and pass engine settings through.
pub fn save(
    directory: &Path,
    settings: &EngineSettings,
    input: AccountInput,
) -> Result<EngineSettings, String> {
    save_account(directory, input)?;
    Ok(settings.clone())
}

/// Validate custom SIP headers and reject duplicates of stack-owned headers.
pub fn validate_header(header: &Header) -> Result<(), String> {
    let name = header.name.as_str();
    if name.is_empty()
        || name.len() > 128
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-.!%*_+`'~".contains(&b))
    {
        return Err("Header names must be SIP tokens of at most 128 ASCII characters".into());
    }
    if [
        "via",
        "v",
        "from",
        "f",
        "to",
        "t",
        "call-id",
        "i",
        "cseq",
        "contact",
        "m",
        "content-length",
        "l",
        "content-type",
        "c",
        "max-forwards",
        "route",
        "record-route",
        "authorization",
        "proxy-authorization",
        "expires",
        "user-agent",
    ]
    .contains(&name.to_ascii_lowercase().as_str())
    {
        return Err(format!(
            "{name} is managed by the SIP engine and cannot be added as a custom header"
        ));
    }
    if header.value.len() > 4096 || header.value.chars().any(char::is_control) {
        return Err("Header values must be at most 4096 bytes without control characters".into());
    }
    Ok(())
}

/// Returns an account's credential only to the engine adapter, never in a serializable profile.
pub(crate) fn secret(directory: &Path, account: &Account) -> Result<String, String> {
    let name = &account.profile.name;
    let saved = crate::secret::load(directory, &account.id).map_err(|e| unreadable(name, e))?;
    if !account.profile.register_account {
        return Ok(saved.unwrap_or_default());
    }
    saved.ok_or_else(|| {
        format!(
            "Enter the SIP password for {}; no saved password is available",
            quoted(name)
        )
    })
}

/// Returns an account's TURN password only to the engine adapter: empty when the account does
/// not relay through TURN, and an actionable error when it does but none can be read.
pub(crate) fn traversal_secret(directory: &Path, account: &Account) -> Result<String, String> {
    if !uses_traversal_credentials(&account.profile) {
        return Ok(String::new());
    }
    let name = &account.profile.name;
    crate::secret::load_traversal(directory, &account.id)
        .map_err(|e| traversal_unreadable(name, &e))?
        .ok_or_else(|| traversal_missing(name))
}

/// Remove every saved credential of this application profile, keeping the account settings.
pub fn forget_password(directory: &Path) {
    if let Ok(stored) = stored(directory) {
        for account in &stored.accounts {
            let _ = crate::secret::remove(directory, &account.id);
            let _ = crate::secret::remove_traversal(directory, &account.id);
        }
    }
    let _ = crate::secret::remove_legacy(directory);
}

/// Hooks for exercising legacy data and credential-store failures in tests.
#[cfg(feature = "test-fixture")]
pub mod testing {
    use std::path::Path;
    /// Store a credential under the pre-multi-account target.
    pub fn seed_legacy_password(directory: &Path, password: &str) {
        crate::secret::save_legacy(directory, password);
    }
    /// Store one account's credential, as an earlier ZagSIP would have.
    pub fn seed_password(directory: &Path, id: &str, password: &str) {
        crate::secret::save(directory, id, password).unwrap();
    }
    /// The saved credential of one account.
    pub fn password(directory: &Path, account: &super::Account) -> Result<String, String> {
        super::secret(directory, account)
    }
    /// Remove one account's credential, as if it was lost from the store.
    pub fn forget(directory: &Path, id: &str) {
        crate::secret::remove(directory, id).unwrap();
    }
    /// The saved TURN password of one account, read straight from the store.
    pub fn traversal_password(directory: &Path, id: &str) -> Option<String> {
        crate::secret::load_traversal(directory, id).unwrap()
    }
    /// Store one account's TURN password directly.
    pub fn seed_traversal_password(directory: &Path, id: &str, password: &str) {
        crate::secret::save_traversal(directory, id, password).unwrap();
    }
    /// Make credential writes and deletions for this profile fail until called with `false`.
    pub fn fail_credential_writes(directory: &Path, fail: bool) {
        crate::secret::fail(directory, false, fail);
    }
    /// Make one account's TURN password reads (or writes) fail until called with `false`.
    pub fn fail_traversal_credential(directory: &Path, id: &str, reads: bool, fail: bool) {
        crate::secret::fail_traversal(directory, id, reads, fail);
    }
    /// Make credential reads for this profile fail until called with `false`.
    pub fn fail_credential_reads(directory: &Path, fail: bool) {
        crate::secret::fail(directory, true, fail);
    }
}
