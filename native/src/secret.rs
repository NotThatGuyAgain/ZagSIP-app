//! Password storage is separate from JSON profiles. Never reads legacy accounts files.
//!
//! Each credential is keyed by the application-profile directory plus the account ID, so
//! two accounts (or two app profiles) never share a secret. An account's TURN password has
//! its own key next to its SIP password. Windows persists credentials in
//! Credential Manager. Other platforms keep them in memory only: they do not survive a
//! restart and must be entered again after launch.
use std::path::Path;

/// The credential target for one account, or the pre-multi-account target when `account`
/// is `None`.
fn target(directory: &Path, account: Option<&str>) -> String {
    let directory = directory
        .canonicalize()
        .unwrap_or_else(|_| directory.into())
        .to_string_lossy()
        .to_lowercase();
    match account {
        // '|' keeps an account target distinct from another directory's legacy target.
        Some(account) => format!("ZagSIP/account/{directory}|{account}"),
        None => format!("ZagSIP/account/{directory}"),
    }
}

#[cfg(all(windows, not(feature = "test-fixture")))]
mod platform {
    use std::{ffi::c_void, ptr};
    #[repr(C)]
    struct Credential {
        flags: u32,
        kind: u32,
        target: *mut u16,
        comment: *mut u16,
        written: [u32; 2],
        size: u32,
        blob: *mut u8,
        persist: u32,
        attributes: u32,
        attribute: *mut c_void,
        alias: *mut u16,
        user: *mut u16,
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn CredWriteW(value: *const Credential, flags: u32) -> i32;
        fn CredReadW(target: *const u16, kind: u32, flags: u32, out: *mut *mut Credential) -> i32;
        fn CredFree(value: *mut c_void);
        fn CredDeleteW(target: *const u16, kind: u32, flags: u32) -> i32;
    }
    fn wide(target: &str) -> Vec<u16> {
        target.encode_utf16().chain(Some(0)).collect()
    }
    pub fn save(target: &str, secret: &str) -> Result<(), String> {
        let mut target = wide(target);
        let mut blob = secret.as_bytes().to_vec();
        let credential = Credential {
            flags: 0,
            kind: 1,
            target: target.as_mut_ptr(),
            comment: ptr::null_mut(),
            written: [0; 2],
            size: blob.len() as u32,
            blob: blob.as_mut_ptr(),
            persist: 2,
            attributes: 0,
            attribute: ptr::null_mut(),
            alias: ptr::null_mut(),
            user: ptr::null_mut(),
        };
        let ok = unsafe { CredWriteW(&credential, 0) };
        blob.fill(0);
        if ok == 0 {
            Err(format!(
                "Cannot save the password in Windows Credential Manager: {}",
                std::io::Error::last_os_error()
            ))
        } else {
            Ok(())
        }
    }
    pub fn load(target: &str) -> Result<Option<String>, String> {
        let target = wide(target);
        let mut credential = ptr::null_mut();
        if unsafe { CredReadW(target.as_ptr(), 1, 0, &mut credential) } == 0 {
            let error = std::io::Error::last_os_error();
            return if error.raw_os_error() == Some(1168) {
                Ok(None)
            } else {
                Err(format!("Cannot read the saved credential: {error}"))
            };
        }
        let value = unsafe {
            String::from_utf8(
                std::slice::from_raw_parts((*credential).blob, (*credential).size as usize)
                    .to_vec(),
            )
        };
        unsafe { CredFree(credential.cast()) };
        value
            .map(Some)
            .map_err(|_| "The saved credential is damaged; enter the password again".into())
    }
    pub fn remove(target: &str) -> Result<(), String> {
        if unsafe { CredDeleteW(wide(target).as_ptr(), 1, 0) } == 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(1168) {
                return Err(format!(
                    "Cannot remove the password from Windows Credential Manager: {error}"
                ));
            }
        }
        Ok(())
    }
}
#[cfg(any(not(windows), feature = "test-fixture"))]
mod platform {
    use std::{
        collections::{HashMap, HashSet},
        sync::{LazyLock, Mutex},
    };
    static SECRETS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);
    /// Target prefixes whose writes and deletions fail, for exercising recovery paths.
    pub(super) static FAILING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
    /// Target prefixes whose reads fail.
    pub(super) static FAILING_READS: LazyLock<Mutex<HashSet<String>>> =
        LazyLock::new(Default::default);
    fn check(failing: &Mutex<HashSet<String>>, target: &str) -> Result<(), String> {
        if failing
            .lock()
            .unwrap()
            .iter()
            .any(|prefix| target.starts_with(prefix.as_str()))
        {
            return Err("The credential store is unavailable".into());
        }
        Ok(())
    }
    pub fn save(target: &str, secret: &str) -> Result<(), String> {
        check(&FAILING, target)?;
        SECRETS.lock().unwrap().insert(target.into(), secret.into());
        Ok(())
    }
    pub fn load(target: &str) -> Result<Option<String>, String> {
        check(&FAILING_READS, target)?;
        Ok(SECRETS.lock().unwrap().get(target).cloned())
    }
    pub fn remove(target: &str) -> Result<(), String> {
        check(&FAILING, target)?;
        SECRETS.lock().unwrap().remove(target);
        Ok(())
    }
}

pub(crate) fn load(directory: &Path, account: &str) -> Result<Option<String>, String> {
    platform::load(&target(directory, Some(account)))
}
pub(crate) fn save(directory: &Path, account: &str, secret: &str) -> Result<(), String> {
    platform::save(&target(directory, Some(account)), secret)
}
pub(crate) fn remove(directory: &Path, account: &str) -> Result<(), String> {
    platform::remove(&target(directory, Some(account)))
}
/// The account ID with the suffix that keys its media traversal (TURN) password. Account IDs
/// never contain '|', so this cannot name another account's SIP password.
fn traversal(account: &str) -> String {
    format!("{account}|media-traversal")
}
pub(crate) fn load_traversal(directory: &Path, account: &str) -> Result<Option<String>, String> {
    platform::load(&target(directory, Some(&traversal(account))))
}
pub(crate) fn save_traversal(directory: &Path, account: &str, secret: &str) -> Result<(), String> {
    platform::save(&target(directory, Some(&traversal(account))), secret)
}
pub(crate) fn remove_traversal(directory: &Path, account: &str) -> Result<(), String> {
    platform::remove(&target(directory, Some(&traversal(account))))
}
/// The credential saved before accounts had IDs; read once during migration.
pub(crate) fn load_legacy(directory: &Path) -> Result<Option<String>, String> {
    platform::load(&target(directory, None))
}
pub(crate) fn remove_legacy(directory: &Path) -> Result<(), String> {
    platform::remove(&target(directory, None))
}

#[cfg(feature = "test-fixture")]
pub(crate) fn save_legacy(directory: &Path, secret: &str) {
    platform::save(&target(directory, None), secret).unwrap();
}
/// Make every credential write and deletion (or every read) for this profile directory fail,
/// or succeed again.
#[cfg(feature = "test-fixture")]
pub(crate) fn fail(directory: &Path, reads: bool, fail: bool) {
    fail_target(target(directory, None), reads, fail);
}
/// Make reads (or writes and deletions) of one account's TURN password fail, or succeed again.
#[cfg(feature = "test-fixture")]
pub(crate) fn fail_traversal(directory: &Path, account: &str, reads: bool, fail: bool) {
    fail_target(target(directory, Some(&traversal(account))), reads, fail);
}
#[cfg(feature = "test-fixture")]
fn fail_target(prefix: String, reads: bool, fail: bool) {
    let failing = if reads {
        &platform::FAILING_READS
    } else {
        &platform::FAILING
    };
    let mut failing = failing.lock().unwrap();
    if fail {
        failing.insert(prefix);
    } else {
        failing.remove(&prefix);
    }
}
