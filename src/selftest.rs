//! Console diagnostics and self-test tool (`tf2ct`).
//!
//! Everything here runs without the GUI and without touching the user's live chat: the RCON
//! section only sends `echo` (a client-local command) and queries the `name` cvar.

use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::chat;
use crate::commands;
use crate::config::{self, AppConfig};
use crate::engine::{build_say_command, parse_name_reply};
use crate::lang;
use crate::monitor::{self, MonitorEvent};
use crate::morse;
use crate::rcon::{RconClient, RconEvent};
use crate::segment;
use crate::translate::{self, TranslateService};

pub fn cli_main(args: &[String]) -> i32 {
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("help");
    match cmd {
        "help" | "--help" | "-h" => {
            print_usage();
            0
        }
        "selftest" => {
            let net = args.iter().any(|a| a == "--net");
            run_selftest(net)
        }
        "e2e" => crate::e2e::run(),
        "replay" => {
            let Some(path) = args.get(1) else {
                eprintln!("usage: tf2ct replay <console.log> [--translate]");
                return 2;
            };
            let translate = args.iter().any(|a| a == "--translate");
            replay(PathBuf::from(path), translate)
        }
        "watch" => {
            let secs: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(15);
            watch(secs)
        }
        "provider" => {
            if args.len() < 5 {
                eprintln!("usage: tf2ct provider <google|mymemory|libretranslate|deepl> <src|auto> <tgt> <text...>");
                return 2;
            }
            provider_test(&args[1], &args[2], &args[3], &args[4..].join(" "))
        }
        "detect" => {
            let text = args[1..].join(" ");
            match lang::detect(&text) {
                Some(d) => {
                    println!("{} ({}) confidence {:.2} reliable={} script={}", d.name, d.code, d.confidence, d.reliable, d.script);
                    0
                }
                None => {
                    println!("no language detected");
                    1
                }
            }
        }
        "morse" => {
            if args.len() < 3 {
                eprintln!("usage: tf2ct morse encode|decode <text...>");
                return 2;
            }
            let text = args[2..].join(" ");
            let res = if args[1] == "encode" { morse::encode(&text) } else { morse::decode(&text) };
            match res {
                Ok(out) => {
                    println!("{out}");
                    0
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    1
                }
            }
        }
        "chat" => {
            let line = args[1..].join(" ");
            match chat::parse_chat_line(&line) {
                Some(m) => {
                    println!(
                        "channel={} dead={} spec={} player={:?} text={:?}",
                        m.channel.as_str(),
                        m.dead,
                        m.spec,
                        m.player,
                        m.text
                    );
                    0
                }
                None => {
                    println!("not a chat line");
                    1
                }
            }
        }
        "say" => {
            if args.len() < 3 {
                eprintln!("usage: tf2ct say <public|team|party> <text...>");
                return 2;
            }
            let Some(ch) = chat::Channel::from_str(&args[1]) else {
                eprintln!("unknown channel {}", args[1]);
                return 2;
            };
            say_test(ch, &args[2..].join(" "))
        }
        other => {
            eprintln!("unknown command '{other}'");
            print_usage();
            2
        }
    }
}

fn print_usage() {
    println!(
        "tf2ct - TF2 Chat Translator diagnostics\n\
         \n\
         tf2ct selftest [--net]                     run built-in checks (add --net for live providers)\n\
         tf2ct e2e                                  end-to-end pipeline test against a mock RCON server\n\
         tf2ct replay <console.log> [--translate]   parse a console.log (optionally translate real messages)\n\
         tf2ct watch <seconds>                      tail the configured console.log and print chat lines\n\
         tf2ct provider <id> <src|auto> <tgt> <text> translate once with one provider\n\
         tf2ct morse encode|decode <text>           Morse utilities\n\
         tf2ct detect <text>                        offline language detection\n\
         tf2ct chat <console line>                  parse one console line\n\
         tf2ct say public|team|party <text>         send a real chat message through RCON (use with care)\n"
    );
}

// ---------------------------------------------------------------------------------------------
// Selftest
// ---------------------------------------------------------------------------------------------

struct Checker {
    pass: u32,
    fail: u32,
    skip: u32,
}

impl Checker {
    fn new() -> Self {
        Self { pass: 0, fail: 0, skip: 0 }
    }
    fn check(&mut self, name: &str, ok: bool, detail: impl AsRef<str>) {
        if ok {
            self.pass += 1;
            println!("[PASS] {name}{}", if detail.as_ref().is_empty() { String::new() } else { format!(" - {}", detail.as_ref()) });
        } else {
            self.fail += 1;
            println!("[FAIL] {name} - {}", detail.as_ref());
        }
    }
    fn skip(&mut self, name: &str, why: &str) {
        self.skip += 1;
        println!("[SKIP] {name} - {why}");
    }
}

fn run_selftest(net: bool) -> i32 {
    let mut c = Checker::new();
    let cfg = AppConfig::load();
    println!("== TF2 Chat Translator self-test ==");
    println!("data dir: {}", config::data_dir().display());
    println!("config:   {}", config::config_path().display());
    println!("tf2 dir:  {}", if cfg.tf2_dir.is_empty() { "(not detected)" } else { cfg.tf2_dir.as_str() });
    println!("console:  {} (exists: {})", cfg.console_log_path().display(), cfg.console_log_path().exists());
    println!("rcon:     {} (password saved: {})", cfg.connection().addr(), cfg.connection().password_saved);

    // 1. Morse
    c.check("morse encode HELLO WORLD", morse::encode("HELLO WORLD").unwrap_or_default() == ".... . .-.. .-.. --- / .-- --- .-. .-.. -..", "");
    c.check("morse roundtrip", morse::decode(&morse::encode("TEST 123. OK?").unwrap_or_default()).unwrap_or_default() == "TEST 123. OK?", "");
    c.check("morse auto-detect real", morse::looks_like_morse(".... . .-.. .-.. ---").as_deref() == Some("HELLO"), "");
    c.check("morse auto-detect ignores punctuation", morse::looks_like_morse("...").is_none() && morse::looks_like_morse("?!?!").is_none(), "");

    // 2. Chat parser
    let cases: &[(&str, Option<(&str, &str, &str)>)] = &[
        ("poopy :  hi there", Some(("public", "poopy", "hi there"))),
        ("(TEAM) Joe :  spy behind", Some(("team", "Joe", "spy behind"))),
        ("*DEAD* Влад :  пруфы?", Some(("public", "Влад", "пруфы?"))),
        ("*DEAD*(TEAM) Jen :  point", Some(("team", "Jen", "point"))),
        ("(Party) Friend :  hello", Some(("party", "Friend", "hello"))),
        ("sementary killed V1 with sniperrifle.", None),
        ("No caption found for 'scout.no01'", None),
        ("(Voice) Scout :  MEDIC!", None),
        ("map     : pl_badwater at: 0 x", None),
    ];
    let mut parser_ok = true;
    let mut bad = String::new();
    for (line, expect) in cases {
        let parsed = chat::parse_chat_line(line);
        let ok = match (expect, &parsed) {
            (None, None) => true,
            (Some((ch, pl, tx)), Some(m)) => m.channel.as_str() == *ch && m.player == *pl && m.text == *tx,
            _ => false,
        };
        if !ok {
            parser_ok = false;
            bad = format!("{line:?} -> {parsed:?}");
        }
    }
    c.check("chat parser formats", parser_ok, bad);

    // 3. Language detection
    let lang_cases = [
        ("Привет, как дела?", "ru"),
        ("Tu veux jouer avec nous?", "fr"),
        ("Kommst du mit uns spielen?", "de"),
        ("¿Quieres jugar con nosotros?", "es"),
        ("Vuoi giocare con noi?", "it"),
        ("Você quer jogar com a gente?", "pt"),
        ("Czy chcesz zagrać z nami?", "pl"),
        ("Bizimle oynamak ister misin?", "tr"),
        ("今日はいい天気ですね", "ja"),
        ("你好，你今天过得怎么样？", "zh"),
        ("안녕하세요 반갑습니다", "ko"),
        ("Привіт, як справи?", "uk"),
        ("Hello, how are you doing today?", "en"),
    ];
    let mut lang_ok = true;
    let mut lang_bad = String::new();
    for (text, expect) in lang_cases {
        match lang::detect(text) {
            Some(d) if d.code == expect => {}
            other => {
                lang_ok = false;
                lang_bad = format!("{text:?} expected {expect}, got {other:?}");
            }
        }
    }
    c.check("language detection (13 languages)", lang_ok, lang_bad);

    // 4. Segmentation
    let sc = cfg.segment_config();
    let long = "Hello! We're going to play on another server. Would you like to join us? We will wait for you there near the spawn point.";
    let plan = segment::plan("[RU] Player123", long, &sc);
    let seg_ok = plan.segments.len() >= 2
        && plan.segments.iter().all(|s| s.chars().count() <= sc.max_chars && s.len() <= sc.max_bytes)
        && plan.segments.iter().enumerate().all(|(i, s)| s.contains(&format!("({}/{})", i + 1, plan.segments.len())));
    c.check(
        "segmentation long message",
        seg_ok,
        format!("{} segments, max {} bytes", plan.segments.len(), plan.segments.iter().map(|s| s.len()).max().unwrap_or(0)),
    );
    let cyr = "Привет! ".repeat(25);
    let p2 = segment::plan("[RU] Игрок", &cyr, &sc);
    c.check(
        "segmentation Cyrillic byte budget",
        p2.segments.len() >= 2 && p2.segments.iter().all(|s| s.len() <= sc.max_bytes),
        format!("{} segments", p2.segments.len()),
    );
    let ja = "こんにちは！今日は一緒にゲームをしませんか？私たちはとても楽しい時間を過ごしています。あなたも参加してください。";
    let p3 = segment::plan("[JA] プレイヤー", ja, &sc);
    c.check("segmentation Japanese", p3.segments.len() >= 2 && p3.segments.iter().all(|s| s.chars().count() <= sc.max_chars), format!("{} segments", p3.segments.len()));
    let longname = "[RU] A_Really_Extremely_Long_Player_Name_That_Keeps_Going_And_Going_2026";
    let p4 = segment::plan(longname, long, &sc);
    c.check("segmentation long username", p4.prefix_shortened && p4.segments.iter().all(|s| s.len() <= sc.max_bytes), format!("prefix {:?}", p4.prefix_used));

    // 5. Commands
    let cmd_ok = matches!(commands::parse("/ru Hello, how are you?"), commands::Command::Lang { ref code, .. } if code == "ru")
        && matches!(commands::parse("/morse HELLO"), commands::Command::Morse { .. })
        && matches!(commands::parse("/exec autoexec.cfg"), commands::Command::Unknown { .. })
        && matches!(commands::parse("/help"), commands::Command::Help);
    c.check("slash command parsing + unknown rejection", cmd_ok, "");

    // 6. Secrets / config
    match (config::dpapi::encrypt_hex("selftest secret"), config::dpapi::decrypt_hex) {
        (Ok(enc), _) => {
            let ok = config::dpapi::decrypt_hex(&enc).map(|d| d == "selftest secret").unwrap_or(false);
            c.check("DPAPI secret roundtrip", ok, "");
        }
        _ => c.check("DPAPI secret roundtrip", false, "encrypt failed"),
    }
    c.check("wildcard host mapping", {
        let mut cc = AppConfig::default();
        cc.rcon_host = "0.0.0.0".into();
        cc.connection().addr() == "127.0.0.1:27015"
    }, "");

    // 7. Console log content (no live sending)
    let log = cfg.console_log_path();
    if log.exists() {
        match read_tail(&log, 512 * 1024) {
            Ok(text) => {
                let mut total = 0usize;
                let mut public = 0usize;
                let mut team = 0usize;
                let mut party = 0usize;
                for line in text.lines() {
                    if let Some(m) = chat::parse_chat_line(line) {
                        total += 1;
                        match m.channel {
                            chat::Channel::Public => public += 1,
                            chat::Channel::Team => team += 1,
                            chat::Channel::Party => party += 1,
                        }
                    }
                }
                c.check(
                    "console.log chat parsing (last 512 KiB)",
                    total > 0,
                    format!("{total} chat lines: {public} public, {team} team, {party} party"),
                );
            }
            Err(e) => c.check("console.log chat parsing", false, e),
        }
    } else {
        c.skip("console.log chat parsing", "console.log not found");
    }

    // 8. Live monitor start (read-only)
    {
        let (tx, rx) = mpsc::channel();
        let stop = monitor::spawn(log.clone(), true, tx);
        std::thread::sleep(Duration::from_millis(700));
        let mut running = false;
        while let Ok(ev) = rx.try_recv() {
            if let MonitorEvent::Status(st) = ev {
                running = st.running && st.exists;
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        c.check("console log monitor starts", running, format!("{}", log.display()));
    }

    // 9. TF2 process detection
    let tf2 = monitor::tf2_running();
    println!("[INFO] TF2 process running: {tf2}");

    // 10. RCON echo (client-local command; nothing reaches chat)
    let conn = cfg.connection();
    if conn.has_password() {
        let (tx, rx) = mpsc::channel();
        let mut client = RconClient::new();
        match client.connect(&conn.addr(), &conn.password, config::CONNECT_TIMEOUT, tx) {
            Ok(()) => {
                let mut echo_ok = false;
                let mut name_ok = false;
                if let Ok(id) = client.send("echo TF2CT_SELFTEST") {
                    let deadline = Instant::now() + Duration::from_secs(3);
                    while Instant::now() < deadline {
                        match rx.recv_timeout(Duration::from_millis(200)) {
                            Ok(RconEvent::Reply { id: rid, body, .. }) if rid == id => {
                                echo_ok = body.contains("TF2CT_SELFTEST");
                                break;
                            }
                            Ok(_) => {}
                            Err(_) => {}
                        }
                    }
                }
                if let Ok(id) = client.send("name") {
                    let deadline = Instant::now() + Duration::from_secs(2);
                    while Instant::now() < deadline {
                        match rx.recv_timeout(Duration::from_millis(200)) {
                            Ok(RconEvent::Reply { id: rid, body, .. }) if rid == id => {
                                name_ok = parse_name_reply(&body).is_some();
                                if name_ok {
                                    println!("[INFO] RCON name query returned the player name");
                                }
                                break;
                            }
                            Ok(_) => {}
                            Err(_) => {}
                        }
                    }
                }
                c.check("RCON auth + echo", echo_ok, conn.addr());
                c.check("RCON `name` cvar query", name_ok, "read-only, used to recognise own relay messages");
                client.disconnect();
            }
            Err(e) => c.check("RCON auth + echo", false, e),
        }
    } else {
        c.skip("RCON auth + echo", "no RCON password saved in config");
    }

    // 11. Providers (network)
    if net {
        let svc = TranslateService::new(std::env::temp_dir().join("tf2ct-selftest-cache.json"));
        for (src, tgt, text, label) in [
            ("auto", "en", "Привет, как дела?", "ru->en"),
            ("auto", "en", "Tu veux jouer avec nous?", "fr->en"),
            ("auto", "ru", "Hello, how are you?", "en->ru"),
            ("auto", "ja", "Good morning everyone", "en->ja"),
        ] {
            match svc.translate(&cfg, text, src, tgt) {
                Ok(r) => {
                    let non_empty = !r.text.trim().is_empty();
                    c.check(&format!("translate {label}"), non_empty, format!("[{}] {} -> {}", r.provider, text, r.text));
                }
                Err(e) => c.check(&format!("translate {label}"), false, e),
            }
        }
        // Long input handling with the provider's input limit
        let long = "This is a sentence about playing Team Fortress 2 together. ".repeat(12);
        match svc.translate(&cfg, long.trim(), "en", "de") {
            Ok(r) => c.check(
                "translate long input (segmented for provider limit)",
                r.text.split_whitespace().count() > 20,
                format!("[{}] {} chars -> {} chars", r.provider, long.trim().len(), r.text.len()),
            ),
            Err(e) => c.check("translate long input", false, e),
        }
        svc.flush();
    } else {
        c.skip("live translation providers", "run with --net to enable network checks");
    }

    println!("\nSummary: {} passed, {} failed, {} skipped", c.pass, c.fail, c.skip);
    if c.fail == 0 {
        0
    } else {
        1
    }
}

fn read_tail(path: &std::path::Path, max_bytes: u64) -> Result<String, String> {
    use std::io::{Seek, SeekFrom};
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let start = len.saturating_sub(max_bytes);
    f.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&buf).to_string())
}

// ---------------------------------------------------------------------------------------------
// replay / watch / provider / say
// ---------------------------------------------------------------------------------------------

fn replay(path: PathBuf, translate: bool) -> i32 {
    // console.log can contain legacy single-byte player names; decode lossily like the monitor.
    let text = match std::fs::read(&path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).to_string(),
        Err(e) => {
            eprintln!("could not read {}: {e}", path.display());
            return 1;
        }
    };
    let mut total = 0usize;
    let mut public = 0usize;
    let mut team = 0usize;
    let mut party = 0usize;
    let mut samples: Vec<chat::ChatMessage> = Vec::new();
    let mut foreign: Vec<chat::ChatMessage> = Vec::new();
    for line in text.lines() {
        if let Some(m) = chat::parse_chat_line(line) {
            total += 1;
            match m.channel {
                chat::Channel::Public => public += 1,
                chat::Channel::Team => team += 1,
                chat::Channel::Party => party += 1,
            }
            if let Some(d) = lang::detect(&m.text) {
                if d.code != "en" && foreign.len() < 12 {
                    foreign.push(m.clone());
                }
            }
            samples.push(m);
            if samples.len() > 16 {
                samples.remove(0);
            }
        }
    }
    println!(
        "{}: {total} chat lines parsed ({public} public, {team} team, {party} party)",
        path.display()
    );
    println!("-- last messages --");
    for m in &samples {
        println!("[{}]{} {}: {}", m.channel.as_str(), if m.dead { " (dead)" } else { "" }, m.player, m.text);
    }
    if translate {
        let cfg = AppConfig::load();
        let svc = TranslateService::new(std::env::temp_dir().join("tf2ct-replay-cache.json"));
        println!("-- translations of detected foreign messages (not sent anywhere) --");
        for m in &foreign {
            let Some(det) = lang::detect(&m.text) else { continue };
            match svc.translate(&cfg, &m.text, "auto", &cfg.target_lang) {
                Ok(r) => println!(
                    "[{}→{} via {}] {} => {}",
                    det.code,
                    cfg.target_lang,
                    r.provider,
                    m.text,
                    r.text
                ),
                Err(e) => println!("[{}] {} => ERROR {e}", det.code, m.text),
            }
        }
    }
    0
}

fn watch(secs: u64) -> i32 {
    let cfg = AppConfig::load();
    let path = cfg.console_log_path();
    println!("watching {} for {secs}s (no messages are sent)", path.display());
    let (tx, rx) = mpsc::channel();
    let stop = monitor::spawn(path, true, tx);
    let deadline = Instant::now() + Duration::from_secs(secs);
    let mut last_status: Option<String> = None;
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(MonitorEvent::Line(line)) => {
                if let Some(m) = chat::parse_chat_line(&line) {
                    let now = chrono::Local::now().format("%H:%M:%S");
                    println!("[{now}] [{}]{} {}: {}", m.channel.as_str(), if m.dead { " (dead)" } else { "" }, m.player, m.text);
                }
            }
            Ok(MonitorEvent::Status(st)) => {
                let s = format!("running={} exists={} size={} offset={} lines={}", st.running, st.exists, st.file_size, st.offset, st.lines_read);
                if last_status.as_deref() != Some(s.as_str()) {
                    println!("[status] {s}");
                    last_status = Some(s);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    println!("done");
    0
}

fn provider_test(provider: &str, src: &str, tgt: &str, text: &str) -> i32 {
    let cfg = AppConfig::load();
    let req = translate::TranslateRequest { text: text.to_string(), src: src.to_string(), tgt: tgt.to_string() };
    match translate::translate_with(provider, &cfg, &req) {
        Ok(r) => {
            println!("provider={} detected={:?}\ntext={}", r.provider, r.detected_src, r.text);
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

fn say_test(channel: chat::Channel, text: &str) -> i32 {
    let cfg = AppConfig::load();
    let conn = cfg.connection();
    if !conn.has_password() {
        eprintln!("no RCON password saved");
        return 1;
    }
    let cmd = build_say_command(channel, text, cfg.use_quotes);
    println!("sending: {cmd}");
    let (tx, rx) = mpsc::channel();
    let mut client = RconClient::new();
    if let Err(e) = client.connect(&conn.addr(), &conn.password, config::CONNECT_TIMEOUT, tx) {
        eprintln!("connect failed: {e}");
        return 1;
    }
    let id = match client.send(&cmd) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("send failed: {e}");
            return 1;
        }
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let Ok(RconEvent::Reply { id: rid, body, .. }) = rx.recv_timeout(Duration::from_millis(200)) {
            if rid == id {
                println!("client reply: {:?}", body.trim());
                if body.to_ascii_lowercase().contains("unknown command") {
                    println!("client rejected the command");
                    client.disconnect();
                    return 1;
                }
                println!("accepted by the TF2 client (delivery to other players is not confirmable)");
                client.disconnect();
                return 0;
            }
        }
    }
    println!("no reply within 3 s - command may still have been processed");
    client.disconnect();
    1
}