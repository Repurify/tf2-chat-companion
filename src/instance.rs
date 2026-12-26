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
pub fn acquire() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
        use windows_sys::Win32::System::Threading::CreateMutexW;

        let name: Vec<u16> = MUTEX_NAME.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: the name is a valid NUL-terminated UTF-16 buffer for the duration of the call.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if handle.is_null() {
            // Could not create the mutex for an unexpected reason: do not block startup.
            return true;
        }
        // SAFETY: CreateMutexW sets the last error on this thread; read it immediately.
        let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already {
            // SAFETY: handle is a valid mutex handle we just opened; close our duplicate.
            unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
            return false;
        }
        // Deliberately keep the mutex handle open until the process exits; Windows releases
        // it automatically. Leaking one handle is harmless and avoids a static lifetime dance.
        std::mem::forget(handle);
        true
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
