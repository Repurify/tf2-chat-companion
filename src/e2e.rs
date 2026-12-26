//! End-to-end test of the real engine against a mock TF2 RCON server and a temporary
//! console.log. Runs in an isolated data directory (APPDATA is redirected to a temp folder),
//! so it never touches the user's config, history, chat or running game.
//!
//! Run with: `tf2ct e2e`

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::config::{AppConfig, AutoMessage};
use crate::engine::{self, EngineHandle, EngineMsg, SharedState, UiCmd};
use crate::history::HistoryStore;

struct Checker {
    pass: u32,
    fail: u32,
}

impl Checker {
    fn check(&mut self, name: &str, ok: bool, detail: impl AsRef<str>) {
        let d = detail.as_ref();
        if ok {
            self.pass += 1;
            println!("[PASS] {name}{}", if d.is_empty() { String::new() } else { format!(" - {d}") });
        } else {
            self.fail += 1;
            println!("[FAIL] {name} - {d}");
        }
    }
}

struct MockState {
    commands: Mutex<Vec<String>>,
    connections: AtomicUsize,
    /// When > 0, the mock closes the connection after replying to this many more commands.
    drop_countdown: AtomicUsize,
}

struct MockRcon {
    port: u16,
    state: Arc<MockState>,
}

impl MockRcon {
    fn start() -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let state = Arc::new(MockState {
            commands: Mutex::new(Vec::new()),
            connections: AtomicUsize::new(0),
            drop_countdown: AtomicUsize::new(0),
        });
        let st = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(s) => {
                        let st2 = st.clone();
                        std::thread::spawn(move || handle_conn(s, st2));
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(MockRcon { port, state })
    }

    fn commands(&self) -> Vec<String> {
        self.state.commands.lock().unwrap().clone()
    }

    fn say_commands(&self) -> Vec<String> {
        self.commands()
            .into_iter()
            .filter(|c| c.starts_with("say ") || c.starts_with("say_team ") || c.starts_with("say_party "))
            .collect()
    }

    fn set_drop_after(&self, n: usize) {
        self.state.drop_countdown.store(n, Ordering::SeqCst);
    }
}

fn write_packet(s: &mut TcpStream, id: i32, ptype: i32, body: &str) -> std::io::Result<()> {
    let bytes = body.as_bytes();
    let size = (8 + bytes.len() + 2) as i32;
    s.write_all(&size.to_le_bytes())?;
    s.write_all(&id.to_le_bytes())?;
    s.write_all(&ptype.to_le_bytes())?;
    s.write_all(bytes)?;
    s.write_all(&[0, 0])?;
    s.flush()
}

fn read_full(s: &mut TcpStream, buf: &mut [u8]) -> bool {
    let mut n = 0;
    let start = Instant::now();
    while n < buf.len() {
        match s.read(&mut buf[n..]) {
            Ok(0) => return false,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {
                if start.elapsed() > Duration::from_secs(40) {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
    true
}

fn handle_conn(mut s: TcpStream, state: Arc<MockState>) {
    let _ = s.set_read_timeout(Some(Duration::from_millis(150)));
    state.connections.fetch_add(1, Ordering::SeqCst);
    loop {
        let mut hdr = [0u8; 4];
        if !read_full(&mut s, &mut hdr) {
            return;
        }
        let size = i32::from_le_bytes(hdr);
        if !(10..=65536).contains(&size) {
            return;
        }
        let mut payload = vec![0u8; size as usize];
        if !read_full(&mut s, &mut payload) {
            return;
        }
        let id = i32::from_le_bytes(payload[0..4].try_into().unwrap());
        let ptype = i32::from_le_bytes(payload[4..8].try_into().unwrap());
        let body_end = payload[8..].iter().position(|&b| b == 0).unwrap_or(payload.len() - 8);
        let body = String::from_utf8_lossy(&payload[8..8 + body_end]).to_string();
        if ptype == 3 {
            let ok = body == "e2e-pass";
            let _ = write_packet(&mut s, if ok { id } else { -1 }, 0, "");
            let _ = write_packet(&mut s, if ok { id } else { -1 }, 2, "");
            if !ok {
                return;
            }
        } else if ptype == 2 {
            state.commands.lock().unwrap().push(body.clone());
            let _ = write_packet(&mut s, id, 0, "");
            let cd = state.drop_countdown.load(Ordering::SeqCst);
            if cd > 0 {
                state.drop_countdown.store(cd - 1, Ordering::SeqCst);
                if cd == 1 {
                    // Simulate the game closing the RCON connection mid-delivery.
                    std::thread::sleep(Duration::from_millis(80));
                    return;
                }
            }
        } else {
            let _ = write_packet(&mut s, id, 0, "");
        }
    }
}

fn no_progress(s: &str) -> String {
    format!("{}...", s.chars().take(90).collect::<String>())
}

/// Rough ASCII fold used to simulate TF2 echoing an own translated message with non-ASCII
/// characters stripped ("français" -> "francais").
fn ascii_fold(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            other => other,
        })
        .collect()
}

fn append_lines(log: &Path, lines: &[&str]) {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(log).unwrap();
    for l in lines {
        writeln!(f, "{l}").unwrap();
    }
    f.flush().unwrap();
}

fn snapshot(handle: &EngineHandle) -> SharedState {
    handle.shared.lock().map(|s| s.clone()).unwrap_or_default()
}

fn wait_until<F: Fn() -> bool>(f: F, timeout_ms: u64) -> bool {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    f()
}

pub fn run() -> i32 {
    let tmp = std::env::temp_dir().join(format!("tf2ct-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    // Redirect the app data directory (config/history/cache) to the temp folder.
    std::env::set_var("APPDATA", &tmp);
    let log_path: PathBuf = tmp.join("console.log");
    std::fs::write(&log_path, "").unwrap();
    // Pre-seed the SteamID → name cache so party-chat tests do not depend on the Steam
    // community XML endpoint.
    let data_dir = tmp.join("TF2ChatCompanion");
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::write(
        data_dir.join("names.json"),
        r#"{"U:1:11111":"PartyPal","U:1:22222":"TestPlayer"}"#,
    )
    .unwrap();
    // Pre-seed one alias history entry: it must NOT be shown as an alias or listed by /aliases.
    std::fs::write(
        data_dir.join("aliases.json"),
        r#"{"U:1:70000000001":["OldTestName","TestPlayer"]}"#,
    )
    .unwrap();

    let mock = match MockRcon::start() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("could not start mock RCON: {e}");
            return 1;
        }
    };
    println!("== TF2 Chat Companion end-to-end test (mock RCON on port {}, temp log {}) ==", mock.port, log_path.display());

    let mut cfg = AppConfig::default();
    cfg.player_aliases
        .insert("U:1:70000000001".into(), "TestCustom".into());
    cfg.console_log = log_path.to_string_lossy().to_string();
    cfg.rcon_host = "127.0.0.1".into();
    cfg.rcon_port = mock.port;
    cfg.set_rcon_password("e2e-pass").unwrap();
    cfg.provider_primary = "google".into();
    cfg.provider_fallback = true;
    cfg.min_interval_ms = 250;
    cfg.burst_max = 8;
    cfg.burst_window_ms = 1000;
    cfg.queue_max = 40;
    cfg.relay_enabled = true;
    cfg.relay_channel = "party".into();
    cfg.out_channel = "public".into();
    cfg.own_name = "TestPlayer".into();
    cfg.ignore_tab = true;
    cfg.ignore_list = "IgnoredVictim\nU:1:11111".into();
    cfg.morse_auto = true;
    cfg.morse_relay = true;
    cfg.dedupe_window_ms = 150;
    cfg.echo_suppress_window_ms = 15000;
    cfg.set_encryption_key("e2e-shared-key").unwrap();
    cfg.encrypt_relay = true;
    let _ = cfg.save();
    let handle = engine::spawn(cfg.clone());
    let mut c = Checker { pass: 0, fail: 0 };

    // ---- 1. connection + monitor -----------------------------------------------------
    let connected = wait_until(|| {
        let s = snapshot(&handle);
        s.rcon_connected && s.monitor.running
    }, 8000);
    let s = snapshot(&handle);
    c.check(
        "engine connects RCON and starts console monitor",
        connected,
        format!("rcon_connected={} monitor={} rcon_detail={}", s.rcon_connected, s.monitor.running, s.rcon_detail),
    );

    // ---- 2. incoming Russian -> translation -> say_party relay ------------------------
    append_lines(&log_path, &["Влад :  Привет, как дела?"]);
    let got = wait_until(|| !mock.say_commands().is_empty(), 15000);
    let first = mock.say_commands().first().cloned().unwrap_or_default();
    c.check(
        "incoming Russian is detected, translated and relayed to party chat",
        got && first.starts_with("say_party \"[RU] Влад: ") && first.ends_with('"') && first.len() > 30,
        no_progress(&first),
    );
    let relayed_text = first
        .trim_start_matches("say_party \"")
        .trim_end_matches('"')
        .to_string();

    // ---- 3. incoming English is not translated ---------------------------------------
    let say_before = mock.say_commands().len();
    let skipped_before = snapshot(&handle).counters.english_skipped;
    append_lines(&log_path, &["Player :  hello everyone, how are you doing today"]);
    std::thread::sleep(Duration::from_millis(1500));
    let skipped_after = snapshot(&handle).counters.english_skipped;
    c.check(
        "incoming English is skipped (not translated)",
        mock.say_commands().len() == say_before && skipped_after > skipped_before,
        format!("skipped {} -> {}", skipped_before, skipped_after),
    );

    // English slang that whatlang mislabels as Italian/Portuguese must still count as English.
    let say_before = mock.say_commands().len();
    let skipped_before = snapshot(&handle).counters.english_skipped;
    append_lines(
        &log_path,
        &[
            "SlangGuy :  so tuff",
            "SlangGuy :  no but what the hell was that",
        ],
    );
    std::thread::sleep(Duration::from_millis(1800));
    let skipped_after = snapshot(&handle).counters.english_skipped;
    c.check(
        "English slang ('so tuff', 'no but what the hell...') is skipped, not translated",
        mock.say_commands().len() == say_before && skipped_after >= skipped_before + 2,
        format!("skipped {} -> {}", skipped_before, skipped_after),
    );

    // ---- 4. duplicate lines are collapsed --------------------------------------------
    let say_before = mock.say_commands().len();
    append_lines(&log_path, &["DupGuy :  Привет, как дела?", "DupGuy :  Привет, как дела?"]);
    std::thread::sleep(Duration::from_millis(2500));
    let dup_cmds = mock.say_commands().len() - say_before;
    c.check("duplicate console lines produce one relay", dup_cmds == 1, format!("{dup_cmds} commands sent"));

    // ---- 5. loop prevention: own output echoed back is never translated --------------
    let say_before = mock.say_commands().len();
    append_lines(
        &log_path,
        &[
            &format!("TestPlayer :  {relayed_text}"),
            &format!("OtherGuy :  {relayed_text}"),
        ],
    );
    std::thread::sleep(Duration::from_millis(1500));
    c.check(
        "loop prevention: relayed output is not translated again",
        mock.say_commands().len() == say_before,
        format!("{} new commands", mock.say_commands().len() - say_before),
    );

    // ---- 6. incoming Morse is decoded and relayed ------------------------------------
    let say_before = mock.say_commands().len();
    append_lines(&log_path, &["MorseGuy :  .... . .-.. .-.. ---"]);
    let morse_ok = wait_until(|| mock.say_commands().len() > say_before, 5000);
    let morse_cmd = mock.say_commands().get(say_before).cloned().unwrap_or_default();
    c.check(
        "incoming Morse is decoded and relayed to party chat",
        morse_ok && morse_cmd == "say_party \"[MORSE DECODED] MorseGuy: HELLO\"",
        no_progress(&morse_cmd),
    );

    // ---- 7. /ru outgoing command ------------------------------------------------------
    let say_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/ru Good night, see you tomorrow".into())));
    let ru_ok = wait_until(|| mock.say_commands().len() > say_before, 15000);
    let ru_cmd = mock.say_commands().get(say_before).cloned().unwrap_or_default();
    let ru_body = ru_cmd.trim_start_matches("say \"").trim_end_matches('"');
    let has_cyrillic = ru_body.chars().any(|ch| ('\u{0400}'..='\u{04FF}').contains(&ch));
    c.check(
        "/ru translates and sends to public chat with correct quotes",
        ru_ok && ru_cmd.starts_with("say \"") && has_cyrillic && !ru_cmd.starts_with("say \"/ru"),
        no_progress(&ru_cmd),
    );

    // ---- 8. /morse outgoing command ---------------------------------------------------
    let say_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/morse HELLO".into())));
    let m_ok = wait_until(|| mock.say_commands().len() > say_before, 5000);
    let m_cmd = mock.say_commands().get(say_before).cloned().unwrap_or_default();
    c.check("/morse encodes and sends publicly", m_ok && m_cmd == "say \".... . .-.. .-.. ---\"", no_progress(&m_cmd));

    // ---- 8b. /commands typed in TF2's own chat are executed ---------------------------
    let say_before = mock.say_commands().len();
    append_lines(&log_path, &["TestPlayer :  /morse SOS", "TestPlayer :  /exec quit", "TestPlayer :  just chatting with my team"]);
    std::thread::sleep(Duration::from_millis(2500));
    let own_cmds: Vec<String> = mock.say_commands().into_iter().skip(say_before).collect();
    c.check(
        "own-player chat command /morse SOS runs; /exec and plain chat are ignored",
        own_cmds.len() == 1 && own_cmds[0] == "say \"... --- ...\"",
        format!("{own_cmds:?}"),
    );

    // ---- 8b2. own identity from console `status` lines (RCON status reply can be empty) ----
    // A status player list printed to console.log must link our name to our SteamID, and a
    // party-chat command coming in with that SteamID must then run as an own-chat command.
    append_lines(
        &log_path,
        &[
            "# userid name                uniqueid            connected ping loss state",
            "#     2 \"TestPlayer\"        [U:1:70000000001]    10:00       50    0 active",
        ],
    );
    std::thread::sleep(Duration::from_millis(500));
    let say_before = mock.say_commands().len();
    append_lines(
        &log_path,
        &["[PartyClientDbg] [Chat] [U:1:70000000001] [k_eTFPartyChatType_MemberChat (1)]: /morse SOS"],
    );
    let own_party_cmd = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before)
                .any(|c| c.contains("\"... --- ...\""))
        },
        6000,
    );
    c.check(
        "own identity is learned from console status lines; party-chat command then runs",
        own_party_cmd,
        format!("say_party morse SOS: {own_party_cmd}"),
    );

    // ---- 8b3. /aliases lists custom aliases only (not alias history) --------------------
    let say_before_alias = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/aliases".into())));
    let alias_said = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before_alias)
                .any(|c| c.starts_with("say_party ") && c.contains("[Aliases]") && c.contains("TestPlayer") && c.contains("TestCustom") && !c.contains("OldTestName"))
        },
        5000,
    );
    c.check(
        "/aliases lists only custom aliases (not alias history) in party chat",
        alias_said,
        format!("{:?}", mock.say_commands().into_iter().skip(say_before_alias).collect::<Vec<_>>()),
    );

    // ---- 8c. channel-suffixed commands (/morse-team, /morse-party) --------------------
    let say_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/morse-team SOS".into())));
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/morse-party HELLO".into())));
    let suffixes_ok = wait_until(|| mock.say_commands().len() >= say_before + 2, 6000);
    std::thread::sleep(Duration::from_millis(300));
    let suff: Vec<String> = mock.say_commands().into_iter().skip(say_before).collect();
    c.check(
        "/morse-team sends to team chat, /morse-party to party chat",
        suffixes_ok && suff.iter().any(|c| c == "say_team \"... --- ...\"") && suff.iter().any(|c| c == "say_party \".... . .-.. .-.. ---\""),
        format!("{suff:?}"),
    );

    // ---- 8d. party chat via the tf_mm_partyclient_debug log lines ----------------------
    let say_before = mock.say_commands().len();
    append_lines(
        &log_path,
        &["[PartyClientDbg] [Chat] [U:1:11111] [k_eTFPartyChatType_MemberChat (1)]: Привет, как дела?"],
    );
    let party_ok = wait_until(
        || mock.say_commands().iter().skip(say_before).any(|c| c.starts_with("say_party \"[RU] PartyPal: ")),
        15000,
    );
    let party_cmd = mock.say_commands().into_iter().skip(say_before).next().unwrap_or_default();
    c.check(
        "party chat (debug log line) is translated and relayed with the resolved persona name",
        party_ok,
        no_progress(&party_cmd),
    );

    // Learn our own SteamID from our own party-chat echo, then run a command typed in party chat.
    let say_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/morse-party SOS".into())));
    let sent = wait_until(|| mock.say_commands().len() > say_before, 5000);
    let sent_cmd = mock.say_commands().into_iter().skip(say_before).next().unwrap_or_default();
    std::thread::sleep(Duration::from_millis(200));
    // The GC echoes our own party chat message back through the party client debug log.
    append_lines(
        &log_path,
        &["[PartyClientDbg] [Chat] [U:1:22222] [k_eTFPartyChatType_MemberChat (1)]: ... --- ..."],
    );
    std::thread::sleep(Duration::from_millis(700));
    let say_before2 = mock.say_commands().len();
    append_lines(
        &log_path,
        &["[PartyClientDbg] [Chat] [U:1:22222] [k_eTFPartyChatType_MemberChat (1)]: /morse HELLO"],
    );
    let own_party_cmd = wait_until(|| mock.say_commands().len() > say_before2, 8000);
    let own_party_out = mock.say_commands().into_iter().skip(say_before2).next().unwrap_or_default();
    c.check(
        "own /command typed in party chat runs (own SteamID learned from the party echo)",
        sent && sent_cmd == "say_party \"... --- ...\"" && own_party_cmd && own_party_out == "say \".... . .-.. .-.. ---\"",
        format!("echo={sent_cmd:?} own-party-cmd={own_party_out:?}"),
    );

    // ---- 8e. shared-key encryption (/encrypt + incoming ENC1) --------------------------
    let say_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/encrypt meet at spawn".into())));
    let enc_sent = wait_until(|| mock.say_commands().len() > say_before, 6000);
    let enc_cmd = mock.say_commands().into_iter().skip(say_before).next().unwrap_or_default();
    let enc_token = enc_cmd
        .strip_prefix("say \"")
        .map(|x| x.trim_end_matches('"'))
        .unwrap_or("");
    let enc_ok = enc_token.starts_with("ENC1.")
        && crate::crypto::decrypt("e2e-shared-key", enc_token)
            .map(|p| p == "meet at spawn")
            .unwrap_or(false);
    c.check(
        "/encrypt sends an ENC1 token that decrypts with the same shared key",
        enc_sent && enc_ok,
        format!("{enc_cmd:?}"),
    );

    // Long /encrypt message: split into several ENC1 token messages, each decryptable.
    let say_before = mock.say_commands().len();
    let long_plain = "this is a fairly long secret message that will not fit into one tf2 chat line okay";
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput(format!("/encrypt {long_plain}"))));
    let long_sent = wait_until(|| mock.say_commands().len() >= say_before + 2, 8000);
    std::thread::sleep(Duration::from_millis(200));
    let long_cmds: Vec<String> = mock.say_commands().into_iter().skip(say_before).collect();
    let long_tokens: Vec<String> = long_cmds
        .iter()
        .filter_map(|c| c.strip_prefix("say \"").map(|x| x.trim_end_matches('"').to_string()))
        .filter(|t| t.starts_with("ENC1."))
        .collect();
    let decrypted: String = long_tokens
        .iter()
        .filter_map(|t| crate::crypto::decrypt("e2e-shared-key", t).ok())
        .collect();
    let each_fits = long_tokens.iter().all(|t| t.chars().count() <= 127);
    c.check(
        "long /encrypt message is split into several ENC1 tokens that decrypt back",
        long_sent && long_tokens.len() >= 2 && decrypted == long_plain && each_fits,
        format!("tokens={} fits={each_fits} decrypted={decrypted:?}", long_tokens.len()),
    );

    // /encrypt-<lang>: translate into the language first, then encrypt the translation.
    let say_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/encrypt-ru hello".into())));
    let el_sent = wait_until(|| mock.say_commands().len() > say_before, 12000);
    let el_cmd = mock.say_commands().into_iter().skip(say_before).next().unwrap_or_default();
    let el_token = el_cmd
        .strip_prefix("say \"")
        .map(|x| x.trim_end_matches('"'))
        .unwrap_or("");
    let el_plain = crate::crypto::decrypt("e2e-shared-key", el_token).unwrap_or_default();
    let el_cyrillic = el_plain.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c));
    c.check(
        "/encrypt-ru translates to Russian first, then sends an ENC1 token of the translation",
        el_sent && el_token.starts_with("ENC1.") && el_cyrillic && el_plain != "hello",
        format!("token={} plain={el_plain:?}", &el_token.chars().take(16).collect::<String>()),
    );

    // Same command typed in TF2 chat itself (own-player line in console.log).
    let say_before = mock.say_commands().len();
    append_lines(&log_path, &["TestPlayer :  /encrypt typed in chat"]);
    let chat_enc = wait_until(|| mock.say_commands().len() > say_before, 6000);
    let chat_enc_cmd = mock.say_commands().into_iter().skip(say_before).next().unwrap_or_default();
    let chat_token = chat_enc_cmd
        .strip_prefix("say \"")
        .map(|x| x.trim_end_matches('"'))
        .unwrap_or("");
    let chat_enc_ok = chat_token.starts_with("ENC1.")
        && crate::crypto::decrypt("e2e-shared-key", chat_token)
            .map(|p| p == "typed in chat")
            .unwrap_or(false);
    c.check(
        "own-player chat line /encrypt is accepted and sends a decryptable ENC1 token",
        chat_enc && chat_enc_ok,
        format!("{chat_enc_cmd:?}"),
    );

    // Another player sending the exact same token right after us is NOT an own echo: it must
    // still be decrypted and relayed to party chat.
    let say_before = mock.say_commands().len();
    let repeat_line = format!("OtherPal :  {chat_token}");
    append_lines(&log_path, &[repeat_line.as_str()]);
    let other_relay = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before)
                .any(|c| c.starts_with("say_party \"[ENC] OtherPal: typed in chat"))
        },
        8000,
    );
    c.check(
        "same ENC1 token from another player is not suppressed as own echo (decrypted + relayed)",
        other_relay,
        format!("relayed={other_relay}"),
    );

    // /decrypt <token> from the feed: decrypts and posts "[DEC] <text>" to party chat + feed entry.
    let say_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput(format!("/decrypt {chat_token}"))));
    let dec_sent = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before)
                .any(|c| c.starts_with("say_party \"[DEC] typed in chat"))
        },
        8000,
    );
    let dec_feed = HistoryStore::load(&crate::config::history_path(), 500)
        .entries()
        .iter()
        .any(|e| e.channel == "party" && e.translated.as_deref().map(|t| t.starts_with("[DEC] typed in chat")).unwrap_or(false));
    c.check(
        "feed /decrypt decrypts the token, posts [DEC] text to party chat and shows a feed entry",
        dec_sent && dec_feed,
        format!("sent={dec_sent} entry={dec_feed}"),
    );

    // ---- 8c. Sticky mode: +morse-team / -morse-team, +encrypt-party -------------------
    let say_before = mock.say_commands().len();
    append_lines(&log_path, &["TestPlayer :  +morse-team"]);
    let sticky_on = wait_until(|| snapshot(&handle).sticky == "+morse \u{2192} team", 6000);
    let sticky_confirm = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before)
                .any(|c| c == "say_team \"[Auto Morse On]\"")
        },
        6000,
    );
    c.check(
        "own chat line +morse-team enables sticky mode and confirms [Auto Morse On] in team chat",
        sticky_on && sticky_confirm,
        format!("sticky={:?} sent={:?}", snapshot(&handle).sticky, mock.say_commands().get(say_before)),
    );

    let say_before = mock.say_commands().len();
    append_lines(&log_path, &["TestPlayer :  sos now"]);
    let sticky_say = wait_until(|| mock.say_commands().len() > say_before, 8000);
    let sticky_cmd = mock.say_commands().get(say_before).cloned().unwrap_or_default();
    c.check(
        "sticky +morse-team sends the next own chat message as Morse to team chat",
        sticky_say && sticky_cmd.starts_with("say_team \"... --- ..."),
        no_progress(&sticky_cmd),
    );

    let say_before = mock.say_commands().len();
    append_lines(&log_path, &["TestPlayer :  /morse HELLO"]);
    let slash_bypass = wait_until(
        || mock.say_commands().iter().skip(say_before).any(|c| c == "say \".... . .-.. .-.. ---\""),
        8000,
    );
    c.check(
        "slash commands still work while sticky mode is on",
        slash_bypass,
        no_progress(&mock.say_commands().get(say_before).cloned().unwrap_or_default()),
    );

    append_lines(&log_path, &["TestPlayer :  -morse-team"]);
    let sticky_off = wait_until(|| snapshot(&handle).sticky.is_empty(), 6000);
    let off_confirm = wait_until(
        || {
            mock.say_commands()
                .iter()
                .rev()
                .take(4)
                .any(|c| c == "say_team \"[Auto Morse Off]\"")
        },
        6000,
    );
    let say_before = mock.say_commands().len();
    append_lines(&log_path, &["TestPlayer :  just chatting again"]);
    std::thread::sleep(Duration::from_millis(1600));
    c.check(
        "own chat line -morse-team turns sticky mode off, confirms [Auto Morse Off], own chat is skipped again",
        sticky_off && off_confirm && mock.say_commands().len() == say_before,
        format!("sticky={:?} off_confirm={off_confirm} extra={}", snapshot(&handle).sticky, mock.say_commands().len().saturating_sub(say_before)),
    );

    // sticky toggled from the feed compose box
    let say_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("+encrypt-party".into())));
    let sticky_enc = wait_until(|| snapshot(&handle).sticky == "+encrypt \u{2192} party", 4000);
    let enc_confirm = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before)
                .any(|c| c == "say_party \"[Auto Encrypt On]\"")
        },
        4000,
    );
    let say_before = mock.say_commands().len();
    append_lines(&log_path, &["TestPlayer :  meet at spawn"]);
    let enc_say = wait_until(|| mock.say_commands().len() > say_before, 8000);
    let enc_cmd = mock.say_commands().get(say_before).cloned().unwrap_or_default();
    let enc_tok = enc_cmd.strip_prefix("say_party \"").map(|x| x.trim_end_matches('"')).unwrap_or("");
    let enc_ok = enc_tok.starts_with("ENC1.")
        && crate::crypto::decrypt("e2e-shared-key", enc_tok).map(|p| p == "meet at spawn").unwrap_or(false);
    c.check(
        "sticky +encrypt-party (from the feed box) encrypts own chat messages to party chat",
        sticky_enc && enc_confirm && enc_say && enc_ok,
        no_progress(&enc_cmd),
    );
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("-encrypt-party".into())));
    let enc_off = wait_until(|| snapshot(&handle).sticky.is_empty(), 4000);
    c.check(
        "compose box -encrypt-party turns sticky mode off",
        enc_off,
        format!("sticky={:?}", snapshot(&handle).sticky),
    );

    let say_before = mock.say_commands().len();
    let their_token = crate::crypto::encrypt("e2e-shared-key", "enemy heavy at the bridge").unwrap();
    let their_line = format!("EnemyPal :  {their_token}");
    append_lines(&log_path, &[their_line.as_str()]);
    let dec_ok = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before)
                .any(|c| c.starts_with("say_party \"[ENC] EnemyPal: enemy heavy at the bridge"))
        },
        6000,
    );
    let dec_cmd = mock.say_commands().into_iter().skip(say_before).next().unwrap_or_default();
    c.check(
        "incoming ENC1 message is decrypted and relayed to party chat as [ENC] Name: text",
        dec_ok,
        no_progress(&dec_cmd),
    );

    // Wrong key: the message must not be relayed and no translation may happen.
    let say_before = mock.say_commands().len();
    let foreign_token = crate::crypto::encrypt("someone-elses-key", "secret stuff").unwrap();
    let foreign_line = format!("OtherPal :  {foreign_token}");
    append_lines(&log_path, &[foreign_line.as_str()]);
    std::thread::sleep(Duration::from_millis(1200));
    let wrong_key_quiet = mock.say_commands().len() == say_before;
    c.check(
        "ENC1 message encrypted with a different key is not relayed or translated",
        wrong_key_quiet,
        format!("extra say commands: {}", mock.say_commands().len().saturating_sub(say_before)),
    );

    // ---- 8d. identity retry: short "oui" must become "yes" ----------------------------
    // Google's auto-detect labels "oui" as English and returns it unchanged; the engine then
    // retries with the offline-detected source (fr) and gets the real translation.
    let say_before = mock.say_commands().len();
    append_lines(&log_path, &["FrenchPal :  oui"]);
    let oui_ok = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before)
                .any(|c| c.to_lowercase().contains("say_party \"[fr] frenchpal: yes"))
        },
        15000,
    );
    let oui_cmd = mock.say_commands().get(say_before).cloned().unwrap_or_default();
    c.check(
        "short 'oui' is translated to 'yes' (identity retry with detected source)",
        oui_ok,
        no_progress(&oui_cmd),
    );

    // ---- 8e. echo of own translated message (accents stripped) is not re-sent ------------
    // Typing "/fr-team you speak french?" sends the French translation once. TF2 then echoes the
    // sent line back into console.log as an own chat line, with non-ASCII stripped
    // ("francais"). With sticky mode active, that echo must NOT be translated and sent again
    // (the "sent 2x" bug).
    append_lines(&log_path, &["TestPlayer :  +fr-team"]);
    let sticky_fr = wait_until(|| snapshot(&handle).sticky.starts_with("+fr"), 6000);
    let _ = wait_until(
        || {
            mock.say_commands()
                .iter()
                .rev()
                .take(5)
                .any(|c| c.starts_with("say_team \"[Auto Translating To French"))
        },
        6000,
    );
    let say_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/fr-team you speak french?".into())));
    let first_sent = wait_until(|| mock.say_commands().len() > say_before, 12000);
    let first_cmd = mock.say_commands().get(say_before).cloned().unwrap_or_default();
    let translated = first_cmd
        .strip_prefix("say_team \"")
        .map(|x| x.trim_end_matches('"'))
        .unwrap_or("")
        .to_string();
    let say_after_first = mock.say_commands().len();
    let echo_line = format!("TestPlayer :  {}", ascii_fold(&translated));
    append_lines(&log_path, &[echo_line.as_str()]);
    std::thread::sleep(Duration::from_millis(3000));
    let extra = mock.say_commands().len().saturating_sub(say_after_first);
    c.check(
        "own translated message echoed back with accents stripped is not re-sent (sticky on)",
        sticky_fr && first_sent && !translated.is_empty() && extra == 0,
        format!("first={first_cmd:?} echo={echo_line:?} extra={extra}"),
    );
    append_lines(&log_path, &["TestPlayer :  -fr-team"]);
    let _ = wait_until(|| snapshot(&handle).sticky.is_empty(), 6000);

    // ---- 8f. English mis-detected as Czech ("YES I DO") must not be relayed as [CS] -----
    // whatlang confidently (0.63) reads short all-caps English like "YES I DO" as Czech; the
    // translator itself reports English, so the message must be dropped, not relayed.
    let say_before = mock.say_commands().len();
    let skipped_before = snapshot(&handle).counters.english_skipped;
    append_lines(&log_path, &["CapsGuy :  YES I DO"]);
    let caps_dropped = wait_until(|| snapshot(&handle).counters.english_skipped > skipped_before, 12000);
    std::thread::sleep(Duration::from_millis(400));
    c.check(
        "English mis-detected as Czech (YES I DO) is dropped instead of relayed as [CS]",
        caps_dropped && mock.say_commands().len() == say_before,
        format!("dropped={caps_dropped} extra={}", mock.say_commands().len().saturating_sub(say_before)),
    );

    // ---- 8g. Arabic for TF2: outgoing Arabic -> reversed presentation forms -------------
    let say_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("مرحبا".into())));
    let is_confirm = |c: &str| -> bool {
        c.starts_with("say_team \"[Auto ") || c.starts_with("say_party \"[Auto ") || c.starts_with("say \"[Auto ")
            || c.contains("\"[Help: see the Commands page")
    };
    let ar_sent = wait_until(
        || mock.say_commands().iter().skip(say_before).any(|c| !is_confirm(c)),
        6000,
    );
    let ar_cmd = mock
        .say_commands()
        .iter()
        .skip(say_before)
        .find(|c| !is_confirm(c))
        .cloned()
        .unwrap_or_default();
    let ar_fixed_ok = ar_cmd.starts_with("say \"")
        && ar_cmd.contains("\u{FE8E}\u{FE92}\u{FEA3}\u{FEAE}\u{FEE3}");
    c.check(
        "outgoing Arabic is converted to reversed presentation forms for TF2",
        ar_sent && ar_fixed_ok,
        format!("{ar_cmd:?}"),
    );
    // Incoming presentation-form text (from another app instance) is converted back to logical
    // Arabic before detection/translation/feed.
    let fixed_in = crate::arabic::fix_for_tf2("كيف حالك");
    let in_line = format!("ArabicPal :  {fixed_in}");
    append_lines(&log_path, &[in_line.as_str()]);
    let ar_in = wait_until(
        || {
            HistoryStore::load(&crate::config::history_path(), 500)
                .entries()
                .iter()
                .any(|e| {
                    e.player == "ArabicPal"
                        && e.original == "كيف حالك"
                        && e.src_lang.as_deref() == Some("ar")
                })
        },
        12000,
    );
    // wait for the translation/relay to finish too (so the notice settles before the next test)
    let ar_relayed = wait_until(|| mock.say_commands().iter().any(|c| c.contains("[AR] ArabicPal")), 15000);
    c.check(
        "incoming presentation-form message is converted back to logical Arabic",
        ar_in && ar_relayed,
        format!("entry={ar_in} relayed={ar_relayed}"),
    );

    // ---- 9. utility commands: result in app, short [..] confirmation in party chat -----
    let say_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/decode .... . .-.. .-.. ---".into())));
    let dec_conf = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before)
                .any(|c| c == "say_party \"[Decoded: HELLO]\"")
        },
        5000,
    );
    c.check("/decode returns HELLO and confirms [Decoded: HELLO] in party chat", dec_conf, "");

    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/detect hola amigo".into())));
    let det_conf = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before)
                .any(|c| c.starts_with("say_party \"[Detected: Spanish"))
        },
        5000,
    );
    c.check("/detect reports Spanish and confirms [Detected: Spanish (es)] in party chat", det_conf, "");

    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/help".into())));
    let help_conf = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before)
                .any(|c| c.contains("\"[Help] ") && c.starts_with("say_party "))
        },
        5000,
    );
    let ht = crate::commands::help_text();
    c.check(
        "/help posts the compact command list to party chat and the help text lists commands",
        help_conf && ht.contains("/morse") && !ht.contains("/auto") && ht.contains("/trashtalk") && ht.contains("/aliases") && ht.contains("/oldeng"),
        "",
    );

    std::thread::sleep(Duration::from_millis(600));
    let say_before_unknown = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/exec quit".into())));
    std::thread::sleep(Duration::from_millis(250));
    let exec_notice = snapshot(&handle).notice;
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/rcon_password hunter2".into())));
    std::thread::sleep(Duration::from_millis(600));
    let rcon_notice = snapshot(&handle).notice;
    std::thread::sleep(Duration::from_millis(400));
    let leak = mock.say_commands().iter().skip(say_before_unknown).any(|c| {
        let lc = c.to_lowercase();
        lc.contains("exec") || lc.contains("rcon_password") || lc.contains("hunter2")
    });
    c.check(
        "unknown /exec and /rcon_password are rejected and never sent",
        exec_notice.contains("Unknown command") && rcon_notice.contains("Unknown command") && !leak,
        format!("exec='{}' rcon='{}' leak={leak}", no_progress(&exec_notice), no_progress(&rcon_notice)),
    );

    // ---- 10. multi-part delivery, arrival order, no interleaving ---------------------
    let say_before = mock.say_commands().len();
    let long_ru = "Привет, друзья! Мы собираемся играть на другом сервере сегодня вечером, и мы очень хотим, чтобы ты присоединился к нам. Мы будем ждать тебя возле точки появления. Пожалуйста, напиши нам, когда будешь готов.";
    append_lines(
        &log_path,
        &[
            &format!("LongPlayer :  {long_ru}"),
            "SecondPlayer :  Tu veux jouer avec nous?",
            "ThirdPlayer :  Kommst du mit uns spielen?",
        ],
    );
    let done = wait_until(|| snapshot(&handle).queue.is_empty() && mock.say_commands().len() > say_before, 25000);
    std::thread::sleep(Duration::from_millis(400));
    let batch: Vec<String> = mock
        .say_commands()
        .into_iter()
        .skip(say_before)
        .filter(|c| {
            !(c.starts_with("say_team \"[Auto ") || c.starts_with("say_party \"[Auto ") || c.starts_with("say \"[Auto "))
        })
        .collect();
    let n_long = batch.iter().take_while(|c| c.contains("[RU] LongPlayer")).count();
    let inner = |c: &str| -> String {
        c.trim_start_matches("say_party \"")
            .trim_start_matches("say_team \"")
            .trim_start_matches("say \"")
            .trim_end_matches('"')
            .to_string()
    };
    // Every outgoing chat text must respect TF2's documented 127-character limit (ours also
    // applies a 4-character safety margin and the UTF-8 byte budget).
    let limits_ok = batch.iter().all(|c| {
        let b = inner(c);
        b.chars().count() <= 127 && b.len() <= 127
    });
    let order_ok = batch.len() == n_long + 2
        && n_long >= 2
        && batch[..n_long].iter().enumerate().all(|(i, c)| c.contains(&format!("({}/{})", i + 1, n_long)))
        && batch[n_long].starts_with("say_party \"[FR] SecondPlayer: ")
        && batch[n_long + 1].starts_with("say_party \"[DE] ThirdPlayer: ")
        && limits_ok;
    c.check(
        "concurrent players: complete multi-part group first, arrival order kept, chunks not interleaved",
        done && order_ok,
        format!(
            "batch of {}: first group {n_long} parts, then FR, then DE -> {}",
            batch.len(),
            batch.iter().take(4).map(|c| no_progress(c)).collect::<Vec<_>>().join(" | ")
        ),
    );
    if n_long >= 2 {
        println!(
            "       chat text lengths (chars/bytes): {:?}",
            batch[..n_long].iter().map(|c| { let b = inner(c); (b.chars().count(), b.len()) }).collect::<Vec<_>>()
        );
    }

    // ---- 11. disconnect mid-delivery, preserve group, resume without duplicates ------
    let say_before = mock.say_commands().len();
    mock.set_drop_after(1);
    let long_en = "/fr Good evening everyone, we are going to play on another server tonight and we would really like you to join us there. We will wait for you near the spawn point, so please tell us when you are ready to come and play with us.";
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput(long_en.into())));
    let interrupted = wait_until(|| snapshot(&handle).interrupted, 20000);
    let during = mock.say_commands().len() - say_before;
    let queued = snapshot(&handle).queue.len();
    c.check(
        "RCON disconnect mid-delivery is detected and the queue pauses",
        interrupted && during <= 2 && queued >= 1,
        format!("interrupted={interrupted}, {during} command(s) before loss, {queued} group(s) preserved"),
    );
    // Resume: reconnects automatically (2 s retry) and continues from the next segment.
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::ResumeQueue));
    let resumed = wait_until(|| {
        let s = snapshot(&handle);
        !s.interrupted && s.queue.is_empty() && mock.say_commands().len() >= say_before + 2
    }, 25000);
    std::thread::sleep(Duration::from_millis(400));
    let after: Vec<String> = mock.say_commands().into_iter().skip(say_before).collect();
    let bodies: Vec<String> = after.iter().map(|c| c.trim_start_matches("say \"").trim_end_matches('"').to_string()).collect();
    let total_unique = {
        let mut b = bodies.clone();
        b.sort();
        b.dedup();
        b.len()
    };
    let no_dup = total_unique == bodies.len();
    // Outgoing messages are never numbered ((1/2) counters are only for relayed incoming
    // messages in party chat); the resumed segments must simply be plain, distinct chunks.
    let plain_ok = bodies.len() >= 2 && bodies.iter().all(|b| !b.starts_with('(') && b.len() > 20);
    c.check(
        "resume after reconnect sends only the remaining segments, no duplicates, unnumbered",
        resumed && no_dup && plain_ok,
        format!("{after:?}"),
    );

    // ---- 11b. /deathsay: own death in the killfeed posts a creative excuse ----------------
    let say_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/deathsay on".into())));
    let ds_on = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before)
                .any(|c| c == "say_party \"[Auto Death Excuses On]\"")
        },
        5000,
    );
    let say_after_on = mock.say_commands().len();
    append_lines(&log_path, &["EnemyGuy killed TestPlayer with scattergun."]);
    let ds_said = wait_until(|| mock.say_commands().len() > say_after_on, 6000);
    let ds_cmd = mock.say_commands().get(say_after_on).cloned().unwrap_or_default();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/deathsay off".into())));
    let ds_off = wait_until(
        || {
            mock.say_commands()
                .iter()
                .rev()
                .take(3)
                .any(|c| c == "say_party \"[Auto Death Excuses Off]\"")
        },
        5000,
    );
    c.check(
        "/deathsay toggles on, posts a death excuse naming the killer to public chat, toggles off",
        ds_on && ds_said && ds_cmd == "say \"EnemyGuy, y-y-you're hacking!\"" && ds_off,
        format!("cmd={ds_cmd:?} on={ds_on} off={ds_off}"),
    );

    // ---- 11c. /trashtalk burst: 4 quick kills -> one group line instead of 4 -----------
    let say_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/trashtalk on".into())));
    let tt_on = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before)
                .any(|c| c == "say_party \"[Auto Trash Talk On]\"")
        },
        5000,
    );
    let say_after_on = mock.say_commands().len();
    append_lines(
        &log_path,
        &[
            "TestPlayer killed VictimOne with scattergun.",
            "TestPlayer killed VictimTwo with scattergun.",
            "TestPlayer killed VictimThree with scattergun.",
            "TestPlayer killed VictimFour with scattergun.",
        ],
    );
    let tt_said = wait_until(|| mock.say_commands().len() > say_after_on, 12000);
    std::thread::sleep(Duration::from_millis(500));
    let tt_batch: Vec<String> = mock.say_commands().into_iter().skip(say_after_on).collect();
    let group_ok = tt_batch.len() == 1
        && tt_batch[0].starts_with("say \"")
        && tt_batch[0].contains("VictimOne")
        && tt_batch[0].contains("VictimFour")
        && tt_batch[0].contains('4');
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/trashtalk off".into())));
    let tt_off = wait_until(
        || {
            mock.say_commands()
                .iter()
                .rev()
                .take(3)
                .any(|c| c == "say_party \"[Auto Trash Talk Off]\"")
        },
        5000,
    );
    c.check(
        "/trashtalk burst: 4 quick kills produce ONE group trash-talk line naming them",
        tt_on && tt_said && group_ok && tt_off,
        format!("batch={:?}", tt_batch.iter().map(|c| no_progress(c)).collect::<Vec<_>>()),
    );

    // ---- 11d. domination trash talk: 4 unanswered kills on the same victim -------------
    let say_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/trashtalk on".into())));
    let _ = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before)
                .any(|c| c == "say_party \"[Auto Trash Talk On]\"")
        },
        5000,
    );
    let say_after_on = mock.say_commands().len();
    append_lines(
        &log_path,
        &[
            "TestPlayer killed DomVictim with scattergun.",
            "TestPlayer killed DomVictim with scattergun.",
            "TestPlayer killed DomVictim with scattergun.",
            "TestPlayer killed DomVictim with scattergun.",
        ],
    );
    let dom_said = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_after_on)
                .any(|c| c == "say \"domination on DomVictim. that's 4. sit down.\"")
        },
        8000,
    );
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/trashtalk off".into())));
    let _ = wait_until(
        || {
            mock.say_commands()
                .iter()
                .rev()
                .take(3)
                .any(|c| c == "say_party \"[Auto Trash Talk Off]\"")
        },
        5000,
    );
    c.check(
        "domination trash talk: 4 unanswered kills on the same victim post a domination line",
        dom_said,
        format!("cmds={:?}", mock.say_commands().into_iter().skip(say_after_on).collect::<Vec<_>>()),
    );
    // Let the remaining single-kill burst flush (0.9 s after the last kill) before the next
    // section captures its say_commands() baseline.
    std::thread::sleep(Duration::from_millis(1500));

    // ---- 11d1. player-credited world kill resets the domination counter ----------------
    let ww_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/trashtalk on".into())));
    let _ = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(ww_before)
                .any(|c| c == "say_party \"[Auto Trash Talk On]\"")
        },
        5000,
    );
    let ww_after_on = mock.say_commands().len();
    append_lines(
        &log_path,
        &[
            "TestPlayer killed WorldVictim with scattergun.",
            "TestPlayer killed WorldVictim with scattergun.",
            "WorldVictim killed TestPlayer with world.",
            "TestPlayer killed WorldVictim with scattergun.",
            "TestPlayer killed WorldVictim with scattergun.",
        ],
    );
    std::thread::sleep(Duration::from_millis(1300));
    // Every possible domination-pool line for this victim (seq covers the pool rotation).
    let ww_dom_lines: std::collections::HashSet<String> = (0..64u64)
        .map(|seq| format!("say \"{}\"", crate::trashtalk::domination_line("WorldVictim", seq)))
        .collect();
    let ww_no_false_dom = mock
        .say_commands()
        .iter()
        .skip(ww_after_on)
        .all(|c| !ww_dom_lines.contains(c));
    let ww_before_dom = mock.say_commands().len();
    append_lines(
        &log_path,
        &[
            "TestPlayer killed WorldVictim with scattergun.",
            "TestPlayer killed WorldVictim with scattergun.",
        ],
    );
    let ww_real_dom = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(ww_before_dom)
                .any(|c| ww_dom_lines.contains(c))
        },
        5000,
    );
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/trashtalk off".into())));
    let _ = wait_until(
        || {
            mock.say_commands()
                .iter()
                .rev()
                .take(3)
                .any(|c| c == "say_party \"[Auto Trash Talk Off]\"")
        },
        5000,
    );
    c.check(
        "player-credited world kill resets the domination counter (no false dom; 4 real kills still dom)",
        ww_no_false_dom && ww_real_dom,
        format!(
            "no_false={ww_no_false_dom} real_dom={ww_real_dom} said={:?}",
            mock.say_commands().into_iter().skip(ww_after_on).collect::<Vec<_>>()
        ),
    );
    std::thread::sleep(Duration::from_millis(300));

    // ---- 11d2. -faces flags: face+word only, mutually exclusive with plain modes ---------
    let face_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/trashtalk on".into())));
    let _ = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(face_before)
                .any(|c| c == "say_party \"[Auto Trash Talk On]\"")
        },
        5000,
    );
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/trashtalk-faces on".into())));
    let faces_switched = wait_until(
        || {
            let tail: Vec<String> = mock.say_commands().into_iter().skip(face_before).collect();
            tail.iter().any(|c| c == "say_party \"[Auto Trash Talk Off]\"")
                && tail.iter().any(|c| c == "say_party \"[Auto Trash Talk Faces On]\"")
        },
        5000,
    );
    let face_after_on = mock.say_commands().len();
    append_lines(&log_path, &["TestPlayer killed FaceVictim with scattergun."]);
    let face_said = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(face_after_on)
                .any(|c| c.starts_with("say \"("))
        },
        8000,
    );
    std::thread::sleep(Duration::from_millis(400));
    let face_batch: Vec<String> = mock.say_commands().into_iter().skip(face_after_on).collect();
    let face_ok = face_said
        && face_batch.iter().any(|c| {
            c.starts_with("say \"(") && c.split_whitespace().count() >= 3 && !c.contains("FaceVictim")
        });
    // Bare /trashtalk while the faces variant is on must turn it OFF (not switch to plain).
    let before_bare_off = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/trashtalk".into())));
    let bare_off = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(before_bare_off)
                .any(|c| c == "say_party \"[Auto Trash Talk Faces Off]\"")
        },
        5000,
    );
    std::thread::sleep(Duration::from_millis(400));
    let bare_off_tail: Vec<String> = mock.say_commands().into_iter().skip(before_bare_off).collect();
    let bare_off_ok = bare_off
        && !bare_off_tail
            .iter()
            .any(|c| c.contains("[Auto Trash Talk On]") || c.contains("[Auto Trash Talk Faces On]"));
    // Now both are off: bare /trashtalk turns plain trash talk on.
    let before_bare_on = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/trashtalk".into())));
    let bare_on = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(before_bare_on)
                .any(|c| c == "say_party \"[Auto Trash Talk On]\"")
        },
        5000,
    );
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/trashtalk off".into())));
    let _ = wait_until(
        || {
            mock.say_commands()
                .iter()
                .rev()
                .take(3)
                .any(|c| c == "say_party \"[Auto Trash Talk Off]\"")
        },
        5000,
    );
    // death-say faces flag
    let death_before = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/deathsay on".into())));
    let _ = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(death_before)
                .any(|c| c == "say_party \"[Auto Death Excuses On]\"")
        },
        5000,
    );
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/deathsay-faces on".into())));
    let death_switched = wait_until(
        || {
            let tail: Vec<String> = mock.say_commands().into_iter().skip(death_before).collect();
            tail.iter().any(|c| c == "say_party \"[Auto Death Excuses Off]\"")
                && tail.iter().any(|c| c == "say_party \"[Auto Death Excuses Faces On]\"")
        },
        5000,
    );
    let death_after_on = mock.say_commands().len();
    append_lines(&log_path, &["EnemyGuy killed TestPlayer with scattergun."]);
    let death_face_said = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(death_after_on)
                .any(|c| c.starts_with("say \"("))
        },
        8000,
    );
    std::thread::sleep(Duration::from_millis(400));
    let death_batch: Vec<String> = mock.say_commands().into_iter().skip(death_after_on).collect();
    let death_face_ok = death_face_said
        && death_batch.iter().any(|c| {
            c.starts_with("say \"(") && c.split_whitespace().count() >= 3 && !c.contains("EnemyGuy")
        });
    // Bare /deathsay while death-faces is on must turn it OFF, not enable plain.
    let before_death_bare_off = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/deathsay".into())));
    let death_bare_off = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(before_death_bare_off)
                .any(|c| c == "say_party \"[Auto Death Excuses Faces Off]\"")
        },
        5000,
    );
    std::thread::sleep(Duration::from_millis(400));
    let death_bare_off_tail: Vec<String> = mock
        .say_commands()
        .into_iter()
        .skip(before_death_bare_off)
        .collect();
    let death_bare_off_ok = death_bare_off
        && !death_bare_off_tail.iter().any(|c| {
            c.contains("[Auto Death Excuses On]") || c.contains("[Auto Death Excuses Faces On]")
        });
    let before_death_bare_on = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/deathsay".into())));
    let death_bare_on = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(before_death_bare_on)
                .any(|c| c == "say_party \"[Auto Death Excuses On]\"")
        },
        5000,
    );
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/deathsay off".into())));
    let _ = wait_until(
        || {
            mock.say_commands()
                .iter()
                .rev()
                .take(3)
                .any(|c| c == "say_party \"[Auto Death Excuses Off]\"")
        },
        5000,
    );
    c.check(
        "/trashtalk-faces and /deathsay-faces send face+word only and mutually exclude plain modes",
        faces_switched && face_ok && bare_off_ok && bare_on && death_switched && death_face_ok && death_bare_off_ok && death_bare_on,
        format!(
            "switched={faces_switched} face_ok={face_ok} bare_off={bare_off_ok} bare_on={bare_on} death_switched={death_switched} death_face_ok={death_face_ok} death_bare_off={death_bare_off_ok} death_bare_on={death_bare_on} faces={face_batch:?} deaths={death_batch:?}"
        ),
    );
    std::thread::sleep(Duration::from_millis(1400));

    // ---- 11e. Players tab ignore list: kills/deaths involving ignored names or IDs --------
    let say_before_ign = mock.say_commands().len();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/trashtalk on".into())));
    let _ = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before_ign)
                .any(|c| c == "say_party \"[Auto Trash Talk On]\"")
        },
        5000,
    );
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/deathsay on".into())));
    let _ = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before_ign)
                .any(|c| c == "say_party \"[Auto Death Excuses On]\"")
        },
        5000,
    );
    let say_after_ign_on = mock.say_commands().len();
    append_lines(&log_path, &["TestPlayer killed IgnoredVictim with scattergun."]);
    std::thread::sleep(Duration::from_millis(1400));
    let ignored_kill_silent = mock
        .say_commands()
        .iter()
        .skip(say_after_ign_on)
        .all(|c| !c.starts_with("say \""));
    append_lines(&log_path, &["PartyPal killed TestPlayer with scattergun."]);
    std::thread::sleep(Duration::from_millis(1200));
    let ignored_death_silent = mock
        .say_commands()
        .iter()
        .skip(say_after_ign_on)
        .all(|c| !c.starts_with("say \""));
    let say_before_normal = mock.say_commands().len();
    append_lines(&log_path, &["TestPlayer killed NormalVictim with scattergun."]);
    let normal_said = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(say_before_normal)
                .any(|c| c.starts_with("say \""))
        },
        5000,
    );
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/trashtalk off".into())));
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::UserInput("/deathsay off".into())));
    let _ = wait_until(
        || {
            mock.say_commands()
                .iter()
                .rev()
                .take(4)
                .any(|c| c == "say_party \"[Auto Trash Talk Off]\"")
        },
        5000,
    );
    c.check(
        "ignore list (Players tab) skips killsay for an ignored name and deathsay for an ignored SteamID, normal kills still talk",
        ignored_kill_silent && ignored_death_silent && normal_said,
        format!(
            "kill_silent={ignored_kill_silent} death_silent={ignored_death_silent} normal={normal_said} said={:?}",
            mock.say_commands().into_iter().skip(say_after_ign_on).collect::<Vec<_>>()
        ),
    );

    // ---- 12. translation failure: nothing incomplete is sent -------------------------
    let mut broken = cfg.clone();
    broken.provider_primary = "deepl".into();
    broken.provider_fallback = false;
    broken.deepl_key_dpapi = None;
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::ApplyConfig(Box::new(broken))));
    std::thread::sleep(Duration::from_millis(400));
    let say_before = mock.say_commands().len();
    let failed_before = snapshot(&handle).counters.failed;
    append_lines(&log_path, &["FailGuy :  Это сообщение не должно отправиться"]);
    let failed = wait_until(|| snapshot(&handle).counters.failed > failed_before, 12000);
    std::thread::sleep(Duration::from_millis(600));
    let err_notice = snapshot(&handle).notice;
    c.check(
        "translation failure: no incomplete output sent, failure recorded",
        failed && mock.say_commands().len() == say_before && snapshot(&handle).queue.is_empty(),
        format!("notice: {}", no_progress(&err_notice)),
    );
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::ApplyConfig(Box::new(cfg.clone()))));
    std::thread::sleep(Duration::from_millis(300));

    // ---- 12b. Auto-Message tab: saved message sends every interval, stops when disabled --
    let mut am_cfg = cfg.clone();
    am_cfg.auto_messages = vec![AutoMessage {
        id: 1,
        enabled: true,
        text: "AutoMessage e2e ping".into(),
        interval_secs: 1,
        channel: "party".into(),
    }];
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::ApplyConfig(Box::new(am_cfg))));
    let am_before = mock.say_commands().len();
    let am_ok = wait_until(
        || {
            mock.say_commands()
                .iter()
                .skip(am_before)
                .filter(|c| c.as_str() == "say_party \"AutoMessage e2e ping\"")
                .count()
                >= 2
        },
        7000,
    );
    let am_count = mock
        .say_commands()
        .iter()
        .skip(am_before)
        .filter(|c| c.as_str() == "say_party \"AutoMessage e2e ping\"")
        .count();
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::ApplyConfig(Box::new(cfg.clone()))));
    std::thread::sleep(Duration::from_millis(350));
    let am_off_before = mock.say_commands().len();
    std::thread::sleep(Duration::from_millis(1600));
    let am_stopped = mock
        .say_commands()
        .iter()
        .skip(am_off_before)
        .all(|c| !c.contains("AutoMessage e2e ping"));
    c.check(
        "Auto-Message sends its saved message every interval on the chosen channel and stops when disabled",
        am_ok && am_count >= 2 && am_stopped,
        format!("sent={am_count} stopped={am_stopped}"),
    );

    // ---- 13. restart: the feed is cleared, old log lines are not replayed -------------
    let _ = handle.tx.send(EngineMsg::Ui(UiCmd::Shutdown));
    std::thread::sleep(Duration::from_millis(400));
    let store_before = HistoryStore::load(&crate::config::history_path(), 500);
    let sent_entries = store_before.entries().iter().filter(|e| e.status == "sent").count();
    let say_before = mock.say_commands().len();
    let handle2 = engine::spawn(cfg.clone());
    wait_until(|| snapshot(&handle2).rcon_connected && snapshot(&handle2).monitor.running, 8000);
    std::thread::sleep(Duration::from_millis(1800));
    let replayed = mock.say_commands().len() - say_before;
    let store_after = HistoryStore::load(&crate::config::history_path(), 500);
    c.check(
        "restart: feed is cleared (history.jsonl emptied at startup), old console.log lines not replayed",
        sent_entries >= 2 && store_after.len() == 0 && replayed == 0,
        format!(
            "before: entries={}, sent={} | after: entries={}, replayed={}",
            store_before.len(),
            sent_entries,
            store_after.len(),
            replayed
        ),
    );
    let _ = handle2.tx.send(EngineMsg::Ui(UiCmd::Shutdown));

    println!("\nE2E summary: {} passed, {} failed", c.pass, c.fail);
    let _ = mock.state.connections.load(Ordering::SeqCst);
    if c.fail == 0 {
        0
    } else {
        1
    }
}