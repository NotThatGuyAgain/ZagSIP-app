//! Open the app's own diagnostic directory without invoking a command shell.
use std::path::{Path, PathBuf};

pub(super) async fn open(directory: String) -> Result<(), String> {
    // Directory access, shell extensions, and launcher exit can all block. Keep
    // them off both the Slint event loop and Tokio's async worker threads.
    tokio::task::spawn_blocking(move || open_directory(&validate_directory(&directory)?))
        .await
        .map_err(|e| format!("Cannot open the log directory: {e}"))?
}

fn validate_directory(directory: &str) -> Result<PathBuf, String> {
    if directory.is_empty() || directory.contains('\0') {
        return Err("The log directory is unavailable. Check its path in Settings.".into());
    }
    let path = std::path::absolute(Path::new(directory)).map_err(|e| e.to_string())?;
    if !path.is_dir() {
        return Err("The log directory is unavailable. Check its path in Settings.".into());
    }
    Ok(path)
}

#[cfg(not(target_os = "windows"))]
fn open_directory(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let launcher = "/usr/bin/open";
    #[cfg(not(target_os = "macos"))]
    let launcher = "xdg-open";

    // An absolute path passed as one argument cannot become a launcher option.
    // Wait on the blocking pool so a successful spawn cannot hide a failed open.
    let status = std::process::Command::new(launcher)
        .arg(path)
        .status()
        .map_err(|e| format!("Cannot open the log directory with {launcher}: {e}"))?;
    launcher_result(launcher, status)
}

#[cfg(not(target_os = "windows"))]
fn launcher_result(launcher: &str, status: std::process::ExitStatus) -> Result<(), String> {
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "Cannot open the log directory: {launcher} returned {status}"
        ))
    }
}

#[cfg(target_os = "windows")]
fn open_directory(path: &Path) -> Result<(), String> {
    use std::{ffi::c_void, os::windows::ffi::OsStrExt, ptr};

    // Signatures and constants match Windows SDK shellapi.h / combaseapi.h /
    // objbase.h. No process exit code is involved: Explorer can reuse a window.
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> *mut c_void;
    }
    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
        fn CoUninitialize();
    }

    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let operation: Vec<u16> = "open".encode_utf16().chain(Some(0)).collect();
    // ShellExecuteW recommends STA COM initialization for shell extensions.
    // https://learn.microsoft.com/windows/win32/api/shellapi/nf-shellapi-shellexecutew
    // SAFETY: The reserved pointer is null and flags are documented COINIT
    // values (APARTMENTTHREADED | DISABLE_OLE1DDE).
    let initialized = unsafe { CoInitializeEx(ptr::null_mut(), 0x2 | 0x4) };
    if initialized < 0 {
        return Err(format!(
            "Cannot open the log directory: COM initialization failed (0x{:08X})",
            initialized as u32
        ));
    }
    // SAFETY: Both strings are NUL-terminated and live through the call. The
    // validated directory has no embedded NUL; optional arguments are null.
    // SW_SHOWNORMAL = 1. COM is initialized on this same blocking thread.
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            operation.as_ptr(),
            path.as_ptr(),
            ptr::null(),
            ptr::null(),
            1,
        ) as isize
    };
    // SAFETY: Balance every successful CoInitializeEx, including S_FALSE,
    // on the same thread, after the shell operation has returned.
    unsafe { CoUninitialize() };
    shell_result(result)
}

#[cfg(target_os = "windows")]
fn shell_result(result: isize) -> Result<(), String> {
    // ShellExecuteW's HINSTANCE-shaped result is documented as an INT_PTR:
    // values > 32 mean success; values <= 32 are shell operation errors.
    if result > 32 {
        Ok(())
    } else {
        Err(format!(
            "Cannot open the log directory: Windows shell error {result}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn returns_validation_failure_from_the_background_task() {
        let error = open(String::new()).await.unwrap_err();
        assert!(error.contains("log directory is unavailable"));
    }

    #[test]
    fn rejects_unavailable_directories_without_opening_any_windows() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("log.txt");
        std::fs::write(&file, "log").unwrap();
        for invalid in [
            String::new(),
            format!("{}\0ignored", root.path().display()),
            root.path().join("missing").to_string_lossy().into_owned(),
            file.to_string_lossy().into_owned(),
        ] {
            assert!(
                validate_directory(&invalid).is_err(),
                "accepted {invalid:?}"
            );
        }
        assert!(validate_directory(root.path().to_str().unwrap())
            .unwrap()
            .is_absolute());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn uses_shell_operation_result_instead_of_explorer_exit_status() {
        for failure in [0, 1, 2, 3, 5, 31, 32] {
            assert!(shell_result(failure).is_err());
        }
        for success in [33, 42, isize::MAX] {
            assert!(shell_result(success).is_ok());
        }
    }

    #[cfg(unix)]
    #[test]
    fn reports_launcher_failure_and_signal_exit() {
        use std::{os::unix::process::ExitStatusExt, process::ExitStatus};

        assert!(launcher_result("launcher", ExitStatus::from_raw(0)).is_ok());
        let error = launcher_result("launcher", ExitStatus::from_raw(7 << 8)).unwrap_err();
        assert!(error.contains("launcher"));
        assert!(error.contains('7'));
        assert!(launcher_result("launcher", ExitStatus::from_raw(9)).is_err());
    }
}
