//! Source RCON client (TCP) implemented in-house and verified against a live TF2 client
//! (see docs/RESEARCH.md).
//!
//! Packet layout: 4-byte little-endian size, 4-byte id, 4-byte type, payload, NUL, NUL.
//! Types: SERVERDATA_AUTH = 3, SERVERDATA_AUTH_RESPONSE = 2, SERVERDATA_EXECCOMMAND = 2,
//! SERVERDATA_RESPONSE_VALUE = 0.
//!
//! TF2's client RCON replies to the auth packet with an empty type-0 packet followed by the
//! type-2 auth response; reading exactly `size` bytes after the 4-byte size header is what
//! keeps the stream in sync (a body is `size - 8` bytes including the two NULs).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const SERVERDATA_AUTH: i32 = 3;
pub const SERVERDATA_AUTH_RESPONSE: i32 = 2;
pub const SERVERDATA_EXECCOMMAND: i32 = 2;
#[allow(dead_code)]
pub const SERVERDATA_RESPONSE_VALUE: i32 = 0;

const PARTIAL_PACKET_WAIT: Duration = Duration::from_secs(5);
const READ_POLL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnState {
    Disconnected,
    Connecting,
    Authenticated,
    Failed(String),
    Lost(String),
}

impl ConnState {
    pub fn is_up(&self) -> bool {
        matches!(self, ConnState::Authenticated)
    }
}

#[derive(Debug, Clone)]
pub enum RconEvent {
    Connected { auth_ms: u128 },
    Failed(String),
    Lost(String),
    Sent { id: i32, command: String, at: Instant },
    Reply { id: i32, body: String, at: Instant },
    Malformed(String),
}

struct Outbound {
    id: i32,
    command: String,
}

pub struct RconClient {
    tx: Option<SyncSender<Outbound>>,
    stop: Arc<AtomicBool>,
    socket: Option<TcpStream>,
    inflight: Arc<AtomicUsize>,
    next_id: AtomicI32,
    sent: AtomicU64,
}

impl RconClient {
    pub fn new() -> Self {
        Self {
            tx: None,
            stop: Arc::new(AtomicBool::new(false)),
            socket: None,
            inflight: Arc::new(AtomicUsize::new(0)),
            next_id: AtomicI32::new(100),
            sent: AtomicU64::new(0),
        }
    }

    pub fn is_connected(&self) -> bool {
        self.tx.is_some()
    }

    pub fn inflight(&self) -> usize {
        self.inflight.load(Ordering::Relaxed)
    }

    /// Connects and authenticates. Blocks for at most `timeout * 2`; call from a worker thread.
    pub fn connect(
        &mut self,
        address: &str,
        password: &str,
        timeout: Duration,
        events: mpsc::Sender<RconEvent>,
    ) -> Result<(), String> {
        self.disconnect();

        let addr = resolve(address)?;
        let started = Instant::now();
        let stream = TcpStream::connect_timeout(&addr, timeout)
            .map_err(|e| format!("Could not reach TF2 at {addr}: {e}"))?;
        let _ = stream.set_read_timeout(Some(READ_POLL));
        let _ = stream.set_write_timeout(Some(timeout));
        let _ = stream.set_nodelay(true);

        let mut writer_stream = stream.try_clone().map_err(|e| e.to_string())?;
        let mut reader_stream = stream.try_clone().map_err(|e| e.to_string())?;

        // ---- authentication (id 1) ----
        send_packet(&mut writer_stream, 1, SERVERDATA_AUTH, password)
            .map_err(|e| format!("Sending the RCON auth packet failed: {e}"))?;

        let mut authenticated = false;
        let deadline = Instant::now() + timeout.max(Duration::from_secs(3));
        while Instant::now() < deadline {
            match read_packet(&mut reader_stream) {
                Ok(Some((id, packet_type, _body))) => {
                    if packet_type == SERVERDATA_AUTH_RESPONSE {
                        if id == -1 {
                            return Err("RCON authentication failed: wrong password".to_string());
                        }
                        authenticated = true;
                        break;
                    }
                }
                Ok(None) => continue,
                Err(e) => return Err(format!("Reading the RCON auth response failed: {e}")),
            }
        }
        if !authenticated {
            return Err(
                "Timed out waiting for the RCON auth response - TF2 accepts one RCON client at a time, so close/stop any other RCON tool and retry"
                    .to_string(),
            );
        }

        // ---- background writer / reader ----
        let (tx, rx) = mpsc::sync_channel::<Outbound>(2048);
        let stop = Arc::new(AtomicBool::new(false));
        let inflight = Arc::new(AtomicUsize::new(0));

        {
            let stop = stop.clone();
            let inflight = inflight.clone();
            let ev = events.clone();
            std::thread::Builder::new()
                .name("rcon-writer".into())
                .spawn(move || {
                    while let Ok(item) = rx.recv() {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        inflight.fetch_add(1, Ordering::Relaxed);
                        match send_packet(&mut writer_stream, item.id, SERVERDATA_EXECCOMMAND, &item.command) {
                            Ok(()) => {
                                let _ = ev.send(RconEvent::Sent {
                                    id: item.id,
                                    command: item.command,
                                    at: Instant::now(),
                                });
                            }
                            Err(e) => {
                                let _ = inflight.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                                    Some(v.saturating_sub(1))
                                });
                                let _ = ev.send(RconEvent::Lost(format!("Sending a command failed: {e}")));
                                stop.store(true, Ordering::Relaxed);
                                break;
                            }
                        }
                    }
                    let _ = writer_stream.shutdown(std::net::Shutdown::Both);
                })
                .map_err(|e| format!("Could not start the RCON writer thread: {e}"))?;
        }

        {
            let stop = stop.clone();
            let inflight = inflight.clone();
            let ev = events.clone();
            std::thread::Builder::new()
                .name("rcon-reader".into())
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        match read_packet(&mut reader_stream) {
                            Ok(Some((id, kind, body))) => {
                                let _ = inflight.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                                    Some(v.saturating_sub(1))
                                });
                                if kind == SERVERDATA_AUTH_RESPONSE || kind == SERVERDATA_RESPONSE_VALUE {
                                    let _ = ev.send(RconEvent::Reply { id, body, at: Instant::now() });
                                } else {
                                    let _ = ev.send(RconEvent::Malformed(format!(
                                        "unexpected packet type {kind} (id {id})"
                                    )));
                                }
                            }
                            Ok(None) => {}
                            Err(e) => {
                                if !stop.load(Ordering::Relaxed) {
                                    let _ = ev.send(RconEvent::Lost(format!("Connection lost: {e}")));
                                }
                                stop.store(true, Ordering::Relaxed);
                                break;
                            }
                        }
                    }
                    let _ = reader_stream.shutdown(std::net::Shutdown::Both);
                })
                .map_err(|e| format!("Could not start the RCON reader thread: {e}"))?;
        }

        self.socket = Some(stream);
        self.tx = Some(tx);
        self.stop = stop;
        self.inflight = inflight;

        let _ = events.send(RconEvent::Connected { auth_ms: started.elapsed().as_millis() });
        Ok(())
    }

    /// Queues a command. Returns the packet id used, or an error when not connected.
    pub fn send(&self, command: &str) -> Result<i32, String> {
        let tx = self.tx.as_ref().ok_or("Not connected to TF2 RCON")?;
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return Err("Empty command".to_string());
        }
        let id = (self.next_id.fetch_add(1, Ordering::Relaxed) & 0x3FFF_FFFF).max(100);
        tx.send(Outbound { id, command: trimmed.to_string() })
            .map_err(|_| "RCON connection is closed".to_string())?;
        self.sent.fetch_add(1, Ordering::Relaxed);
        Ok(id)
    }

    pub fn disconnect(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(socket) = self.socket.take() {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
        self.tx = None;
        self.inflight.store(0, Ordering::Relaxed);
    }
}

impl Default for RconClient {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for RconClient {
    fn drop(&mut self) {
        self.disconnect();
    }
}

fn resolve(address: &str) -> Result<SocketAddr, String> {
    if let Ok(addr) = address.parse::<SocketAddr>() {
        return Ok(addr);
    }
    let addrs: Vec<SocketAddr> = address
        .to_socket_addrs()
        .map_err(|e| format!("Invalid RCON address '{address}': {e}"))?
        .collect();
    addrs
        .into_iter()
        .find(|a| a.is_ipv4())
        .ok_or_else(|| format!("Could not resolve an IPv4 address for '{address}'"))
}

pub fn send_packet(stream: &mut TcpStream, id: i32, packet_type: i32, body: &str) -> std::io::Result<()> {
    let body_bytes = body.as_bytes();
    let size = (4 + 4 + body_bytes.len() + 1 + 1) as i32;
    stream.write_all(&size.to_le_bytes())?;
    stream.write_all(&id.to_le_bytes())?;
    stream.write_all(&packet_type.to_le_bytes())?;
    stream.write_all(body_bytes)?;
    stream.write_all(b"\0\0")?;
    stream.flush()
}

fn is_timeout(e: &std::io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock)
}

fn fill(stream: &mut TcpStream, buf: &mut [u8], idle_ok: bool) -> std::io::Result<bool> {
    let mut read = 0;
    let started = Instant::now();
    while read < buf.len() {
        match stream.read(&mut buf[read..]) {
            Ok(0) => {
                return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "connection closed by TF2"))
            }
            Ok(n) => read += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) if is_timeout(&e) => {
                if read == 0 && idle_ok {
                    return Ok(false);
                }
                if started.elapsed() >= PARTIAL_PACKET_WAIT {
                    return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "incomplete RCON packet"));
                }
            }
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

/// Reads one packet; `Ok(None)` when nothing arrived before the read timeout.
pub fn read_packet(stream: &mut TcpStream) -> std::io::Result<Option<(i32, i32, String)>> {
    let mut size_buf = [0u8; 4];
    if !fill(stream, &mut size_buf, true)? {
        return Ok(None);
    }
    let size = i32::from_le_bytes(size_buf);
    if size < 10 || size > 65536 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("invalid RCON packet size: {size}"),
        ));
    }
    let mut payload = vec![0u8; size as usize];
    fill(stream, &mut payload, false)?;
    let id = i32::from_le_bytes(payload[0..4].try_into().unwrap());
    let packet_type = i32::from_le_bytes(payload[4..8].try_into().unwrap());
    let body_end = payload[8..]
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(payload.len() - 8);
    let body = String::from_utf8_lossy(&payload[8..8 + body_end]).to_string();
    Ok(Some((id, packet_type, body)))
}

/// Never write a password into the activity log, whatever gets sent later.
pub fn redact(command: &str) -> String {
    let lower = command.trim_start().to_ascii_lowercase();
    if lower.starts_with("rcon_password") {
        "rcon_password ***".to_string()
    } else {
        command.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn packet(id: i32, packet_type: i32, body: &str) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(((4 + 4 + body.len() + 2) as i32).to_le_bytes());
        out.extend(id.to_le_bytes());
        out.extend(packet_type.to_le_bytes());
        out.extend(body.as_bytes());
        out.extend([0, 0]);
        out
    }

    fn fake_server(password: &'static str) -> (String, mpsc::Sender<RconEvent>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let (id, _, body) = read_packet(&mut s).unwrap().unwrap();
            if body != password {
                s.write_all(&packet(-1, SERVERDATA_AUTH_RESPONSE, "")).unwrap();
                return;
            }
            // TF2's exact auth pattern: an empty type-0 packet first, then the auth response.
            s.write_all(&packet(id, SERVERDATA_RESPONSE_VALUE, "")).unwrap();
            s.write_all(&packet(id, SERVERDATA_AUTH_RESPONSE, "")).unwrap();
            while let Ok(Some((id, _, body))) = read_packet(&mut s) {
                s.write_all(&packet(id, SERVERDATA_RESPONSE_VALUE, &format!("ok:{body}"))).unwrap();
            }
            std::thread::sleep(Duration::from_secs(5));
        });
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for _e in rx {}
        });
        (addr, tx)
    }

    #[test]
    fn authenticates_with_tf2_two_packet_reply_and_pipelines_replies() {
        let (addr, ev) = fake_server("pw");
        let mut c = RconClient::new();
        c.connect(&addr, "pw", Duration::from_millis(500), ev).unwrap();
        assert!(c.is_connected());
        let a = c.send("echo a").unwrap();
        let b = c.send("echo b").unwrap();
        assert_ne!(a, b);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(c.inflight(), 0);
        c.disconnect();
        assert!(!c.is_connected());
    }

    #[test]
    fn rejects_wrong_password() {
        let (addr, ev) = fake_server("pw");
        let mut c = RconClient::new();
        let err = c.connect(&addr, "nope", Duration::from_millis(500), ev).unwrap_err();
        assert!(err.contains("wrong password"), "{err}");
        assert!(!c.is_connected());
    }

    #[test]
    fn reports_unreachable_port() {
        let mut c = RconClient::new();
        let (tx, _rx) = mpsc::channel();
        let err = c.connect("127.0.0.1:1", "pw", Duration::from_millis(200), tx).unwrap_err();
        assert!(err.contains("Could not reach"), "{err}");
    }

    #[test]
    fn redacts_passwords() {
        assert_eq!(redact("rcon_password hunter2"), "rcon_password ***");
        assert_eq!(redact("say_party hello"), "say_party hello");
    }
}
