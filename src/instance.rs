//! Single-instance guard.
//!
//! Two copies of the companion running at once both tail console.log and both answer the
//! same slash commands, so every reply/trash-talk line is sent twice. A Windows named mutex
//! keeps the second launch from starting: it exits immediately and brings the existing
//! window to the front.

/// One named mutex per Windows session. `Local\` keeps it scoped to the logged-in user's
/// session, so a second Windows user could still run their own copy.
const MUTEX_NAME: &str = "Local\\TF2ChatCompanion_SingleInstance";
const WINDOW_TITLE: &str = "TF2 Chat Companion";

/// Returns true when this process owns the single-instance mutex (i.e. it should run).
/// Returns false when another instance already holds it.
///
/// A self-update launches the new exe with `--updated` while the old process is still exiting
/// (and still holding the mutex for a few ms). In that case retry for a short grace period
/// instead of treating the old process as a duplicate and exiting — otherwise the app would
/// "vanish" right after updating. Normal second launches still exit immediately.
pub fn acquire() -> bool {
    #[cfg(windows)]
    {
        use std::time::{Duration, Instant};
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
        use windows_sys::Win32::System::Threading::CreateMutexW;

        // `--updated` is the explicit flag from the new updater; the `.exe.old` sibling catches
        // launches from older builds whose updater did not pass a flag: the OLD process still
        // holds the mutex for a few ms while it exits, so retry briefly instead of quitting.
        let updated_launch = std::env::args().any(|a| a == "--updated")
            || std::env::current_exe()
                .map(|p| p.with_extension("exe.old").exists())
                .unwrap_or(false);
        let name: Vec<u16> = MUTEX_NAME.encode_utf16().chain(std::iter::once(0)).collect();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            // SAFETY: the name is a valid NUL-terminated UTF-16 buffer for the duration of the call.
            let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
            if handle.is_null() {
                // Could not create the mutex for an unexpected reason: do not block startup.
                return true;
            }
            // SAFETY: CreateMutexW sets the last error on this thread; read it immediately.
            let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            if !already {
                // Keep the mutex handle open until the process exits; Windows releases it
                // automatically. Leaking one handle is harmless and avoids a static dance.
                std::mem::forget(handle);
                return true;
            }
            // SAFETY: handle is a valid mutex handle we just opened; close our duplicate.
            unsafe { CloseHandle(handle) };
            if !updated_launch || Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Brings the already-running instance's window to the foreground, if it can be found.
pub fn focus_existing() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
        };

        let title: Vec<u16> = WINDOW_TITLE.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: both pointers are null/valid NUL-terminated UTF-16 strings.
        let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
        if !hwnd.is_null() {
            // SAFETY: hwnd came from FindWindowW and is checked non-null.
            unsafe {
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutex_name_is_session_local_and_window_title_matches() {
        assert!(MUTEX_NAME.starts_with("Local\\"));
        assert_eq!(WINDOW_TITLE, "TF2 Chat Companion");
    }
}
