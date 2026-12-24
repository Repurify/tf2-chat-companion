//! Console.log monitoring: incremental tailing with truncation/rotation detection.
//!
//! TF2 writes `<tf>/console.log` (CRLF line endings) when console logging is enabled
//! (`-condebug` on the launch options, or a client build that logs by default). The monitor
//! starts at the current end of the file so old messages are never replayed, then reads new
//! bytes every 150 ms and emits complete lines.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct MonitorStatus {
    pub running: bool,
    pub path: String,
    pub exists: bool,
    pub file_size: u64,
    pub offset: u64,
    pub lines_read: u64,
    pub last_line_at: Option<String>,
    pub last_error: Option<String>,
    /// How many times the log file went missing/unreadable and reappeared. The watcher never
    /// drops the read position on these, so no chat lines are skipped.
    pub rewinds: u64,
}

impl Default for MonitorStatus {
    fn default() -> Self {
        Self {
            running: false,
            path: String::new(),
            exists: false,
            file_size: 0,
            offset: 0,
            lines_read: 0,
            last_line_at: None,
            last_error: None,
            rewinds: 0,
        }
    }
}

#[derive(Debug, Clone)]
pub enum MonitorEvent {
    Line(String),
    Status(MonitorStatus),
}

const POLL: Duration = Duration::from_millis(150);
/// Never read more than this per tick, so a huge pre-existing log cannot stall the monitor.
const MAX_READ_PER_TICK: usize = 2 * 1024 * 1024;

/// Starts a monitor thread. Returns the stop flag; setting it ends the thread.
pub fn spawn(path: PathBuf, start_at_end: bool, tx: Sender<MonitorEvent>) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    std::thread::Builder::new()
        .name("console-monitor".into())
        .spawn(move || {
            crate::sys::lower_current_thread_priority();
            let mut status = MonitorStatus {
                running: true,
                path: path.to_string_lossy().to_string(),
                ..Default::default()
            };
            let mut offset: u64 = 0;
            let mut carry: Vec<u8> = Vec::new();
            let mut was_missing = false;
            let mut last_status = Instant::now() - Duration::from_secs(10);

            if start_at_end {
                if let Ok(meta) = std::fs::metadata(&path) {
                    offset = meta.len();
                }
            }

            while !stop_thread.load(Ordering::Relaxed) {
                match std::fs::metadata(&path) {
                    Ok(meta) => {
                        status.exists = true;
                        status.file_size = meta.len();
                        if was_missing {
                            // The file came back after being temporarily unreadable (TF2 had
                            // the log open, AV scanner, ...). Keep the offset: everything
                            // written meanwhile is read next, nothing is skipped. If the file
                            // came back *shorter* it was recreated - the truncation branch
                            // below restarts from the top.
                            was_missing = false;
                            status.rewinds += 1;
                        }
                        if meta.len() < offset {
                            // Truncated (TF2 recreated console.log): start from the top.
                            offset = 0;
                            carry.clear();
                        }
                        if meta.len() > offset {
                            match tail_once(&path, &mut offset, &mut carry, &tx, &mut status) {
                                Ok(()) => {
                                    status.last_error = None;
                                }
                                Err(e) => {
                                    status.last_error = Some(e);
                                }
                            }
                        }
                    }
                    Err(e) => {
                        let not_found = e.kind() == std::io::ErrorKind::NotFound;
                        status.exists = !not_found;
                        status.last_error = Some(format!("metadata failed: {e}"));
                        if not_found && !was_missing {
                            was_missing = true;
                        }
                        // Never reset the offset here: dropping an unread position on a
                        // transient metadata/open failure silently skipped live chat lines.
                    }
                }
                status.offset = offset;
                if last_status.elapsed() >= Duration::from_millis(500) {
                    let _ = tx.send(MonitorEvent::Status(status.clone()));
                    last_status = Instant::now();
                }
                std::thread::sleep(POLL);
            }
            status.running = false;
            let _ = tx.send(MonitorEvent::Status(status));
        })
        .expect("spawn console-monitor thread");
    stop
}

fn tail_once(
    path: &Path,
    offset: &mut u64,
    carry: &mut Vec<u8>,
    tx: &Sender<MonitorEvent>,
    status: &mut MonitorStatus,
) -> Result<(), String> {
    let mut file = File::open(path).map_err(|e| format!("open failed: {e}"))?;
    file.seek(SeekFrom::Start(*offset)).map_err(|e| format!("seek failed: {e}"))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut read_total = 0usize;
    loop {
        if read_total >= MAX_READ_PER_TICK {
            break;
        }
        let n = file.read(&mut buf).map_err(|e| format!("read failed: {e}"))?;
        if n == 0 {
            break;
        }
        read_total += n;
        *offset += n as u64;
        carry.extend_from_slice(&buf[..n]);
        // Emit every complete line.
        let mut start = 0usize;
        let mut idx = 0usize;
        while idx < carry.len() {
            if carry[idx] == b'\n' {
                let mut end = idx;
                if end > start && carry[end - 1] == b'\r' {
                    end -= 1;
                }
                let line = String::from_utf8_lossy(&carry[start..end]).to_string();
                status.lines_read += 1;
                status.last_line_at = Some(chrono::Local::now().format("%H:%M:%S").to_string());
                let _ = tx.send(MonitorEvent::Line(line));
                start = idx + 1;
            }
            idx += 1;
        }
        if start > 0 {
            carry.drain(0..start);
        }
        if carry.len() > 1024 * 1024 {
            // A single line larger than 1 MiB is not a chat line; drop it.
            carry.clear();
        }
    }
    Ok(())
}

/// True when a process with this executable name is running (e.g. `tf_win64.exe`).
pub fn process_running(exe_name: &str) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        };
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap.is_null() {
                return false;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let target = exe_name.to_lowercase();
            let mut found = false;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    let len = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                    if name.to_lowercase() == target {
                        found = true;
                        break;
                    }
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
            found
        }
    }
    #[cfg(not(windows))]
    {
        let _ = exe_name;
        false
    }
}

/// TF2's 64-bit client process name (the 32-bit `hl2.exe` is accepted too).
pub fn tf2_running() -> bool {
    process_running("tf_win64.exe") || process_running("hl2.exe")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::mpsc;

    #[test]
    fn tails_new_lines_and_ignores_old_ones() {
        let dir = std::env::temp_dir().join("tf2ct-monitor-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("console.log");
        std::fs::write(&path, "old line one\r\nold line two\r\n").unwrap();

        let (tx, rx) = mpsc::channel();
        let stop = spawn(path.clone(), true, tx);
        std::thread::sleep(Duration::from_millis(350));

        let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(f, "Влад :  привет").unwrap();
        writeln!(f, "Player :  hello").unwrap();
        f.flush().unwrap();

        let mut lines = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && lines.len() < 2 {
            if let Ok(MonitorEvent::Line(l)) = rx.recv_timeout(Duration::from_millis(200)) {
                lines.push(l);
            }
        }
        stop.store(true, Ordering::Relaxed);
        assert_eq!(lines, vec!["Влад :  привет".to_string(), "Player :  hello".to_string()]);

        // Old lines must not be replayed.
        let mut extra = Vec::new();
        while let Ok(MonitorEvent::Line(l)) = rx.try_recv() {
            extra.push(l);
        }
        assert!(extra.is_empty(), "{extra:?}");
    }

    #[test]
    fn detects_truncation_and_reappearance() {
        let dir = std::env::temp_dir().join("tf2ct-monitor-trunc-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("console.log");
        std::fs::write(&path, "").unwrap();
        let (tx, rx) = mpsc::channel();
        let stop = spawn(path.clone(), true, tx);
        std::thread::sleep(Duration::from_millis(300));

        // Grow the file, then truncate it and write a short line.
        std::fs::write(&path, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n").unwrap();
        std::thread::sleep(Duration::from_millis(300));
        std::fs::write(&path, "new :  after truncation\r\n").unwrap();

        let mut lines = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Ok(MonitorEvent::Line(l)) = rx.recv_timeout(Duration::from_millis(200)) {
                lines.push(l);
                if lines.iter().any(|l: &String| l.contains("after truncation")) {
                    break;
                }
            }
        }
        stop.store(true, Ordering::Relaxed);
        assert!(lines.iter().any(|l| l == "new :  after truncation"), "{lines:?}");
    }

    #[test]
    fn transient_missing_resumes_without_skipping() {
        let dir = std::env::temp_dir().join("tf2ct-monitor-gap-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("console.log");
        std::fs::write(&path, "seed :  old\r\n").unwrap();
        let (tx, rx) = mpsc::channel();
        let stop = spawn(path.clone(), true, tx);
        std::thread::sleep(Duration::from_millis(300));

        let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(f, "A :  first new line").unwrap();
        f.flush().unwrap();
        let mut got: Vec<String> = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !got.iter().any(|l| l.contains("first new line")) {
            if let Ok(MonitorEvent::Line(l)) = rx.recv_timeout(Duration::from_millis(100)) {
                got.push(l);
            }
        }
        assert!(got.iter().any(|l| l.contains("first new line")), "{got:?}");

        // Simulate a transient metadata/open failure: the file is briefly unavailable while
        // more lines are written, then reappears with all of them.
        let parked = dir.join("console.log.parked");
        std::fs::rename(&path, &parked).unwrap();
        {
            let mut pf = std::fs::OpenOptions::new().append(true).open(&parked).unwrap();
            writeln!(pf, "B :  during the gap").unwrap();
            writeln!(pf, "C :  during the gap").unwrap();
            pf.flush().unwrap();
        }
        std::thread::sleep(Duration::from_millis(400));
        std::fs::rename(&parked, &path).unwrap();

        let mut lines: Vec<String> = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline && lines.len() < 2 {
            if let Ok(MonitorEvent::Line(l)) = rx.recv_timeout(Duration::from_millis(100)) {
                lines.push(l);
            }
        }
        stop.store(true, Ordering::Relaxed);
        assert!(lines.iter().any(|l| l.contains("B :  during the gap")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("C :  during the gap")), "{lines:?}");
    }

    #[test]
    fn missing_file_is_reported_not_fatal() {
        let dir = std::env::temp_dir().join("tf2ct-monitor-missing");
        let path = dir.join("does-not-exist.log");
        let (tx, rx) = mpsc::channel();
        let stop = spawn(path, true, tx);
        std::thread::sleep(Duration::from_millis(300));
        let mut saw_status = false;
        while let Ok(ev) = rx.try_recv() {
            if let MonitorEvent::Status(s) = ev {
                saw_status = true;
                assert!(!s.exists);
            }
        }
        stop.store(true, Ordering::Relaxed);
        assert!(saw_status);
    }

    #[test]
    fn current_process_is_detected() {
        // Our own test executable is running, so the process snapshot must work.
        let me = std::env::current_exe().unwrap();
        let name = me.file_name().unwrap().to_string_lossy().to_string();
        assert!(process_running(&name), "process {name} not found");
        assert!(!process_running("definitely-not-a-real-process-xyz.exe"));
    }
}
