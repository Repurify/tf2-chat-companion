//! The engine: one thread owns the whole pipeline.
//!
//!   console.log lines ──▶ ChatMessageParser ──▶ loop prevention ──▶ Morse detector
//!        │                                                              │
//!        ▼                                                              ▼
//!   LanguageDetector ──▶ translation worker threads ──▶ MessageSegmenter ──▶ MessageQueue
//!                                                                                 │
//!                                            DeliveryTracker ◀── RCONClient ◀── ChatMessageSender
//!
//! The UI talks to the engine through `UiCmd` messages and reads `SharedState` + history
//! updates. Translation runs on two worker threads so the engine loop never blocks on HTTP.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::chat::{self, Channel};
use crate::commands::{self, Command};
use crate::config::{self, AppConfig};
use crate::crypto;
use crate::history::{self, HistoryEntry, HistoryStore};
use crate::lang;
use crate::layout;
use crate::match_info;
use crate::monitor::{self, MonitorEvent, MonitorStatus};
use crate::morse;
use crate::rcon::{RconClient, RconEvent};
use crate::segment;
use crate::translate::{TranslateResult, TranslateService};

// ---------------------------------------------------------------------------------------------
// Messages and shared state
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum UiCmd {
    /// Text typed into the compose bar / CLI.
    UserInput(String),
    /// Preferences changed in the UI (already saved to disk by the UI).
    ApplyConfig(Box<AppConfig>),
    ReconnectRcon,
    PauseQueue,
    ResumeQueue,
    /// Drop every queued message group.
    ClearQueue,
    DiscardGroup(u64),
    /// Re-queue a group from its history entry.
    RetryGroup(u64),
    /// Retranslate a failed entry.
    RetryEntry(u64),
    StartMonitor,
    StopMonitor,
    /// Drop the in-memory + on-disk translation cache.
    ClearCache,
    /// Empty the message feed / history (memory + history.jsonl).
    ClearHistory,
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum EngineMsg {
    Ui(UiCmd),
    Monitor(MonitorEvent),
    Translated { id: u64, result: Result<TranslateResult, String> },
    Rcon(RconEvent),
    /// SteamID3 → persona name lookup finished (party chat lines carry a SteamID only).
    NameResolved { steam_id: String, name: Option<String> },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Counters {
    pub received: u64,
    pub translated: u64,
    pub sent_messages: u64,
    pub sent_segments: u64,
    pub failed: u64,
    pub english_skipped: u64,
}

#[derive(Debug, Clone, Default)]
pub struct QueueView {
    pub id: u64,
    pub player: String,
    pub channel: String,
    pub total: usize,
    pub submitted: usize,
    pub status: String,
    pub preview: String,
}

#[derive(Debug, Clone, Default)]
pub struct SharedState {
    pub tf2_running: bool,
    pub rcon_connected: bool,
    pub rcon_connecting: bool,
    pub rcon_detail: String,
    pub rcon_error: Option<String>,
    pub monitor: MonitorStatus,
    pub provider_primary: String,
    pub provider_used: Option<String>,
    pub own_name: String,
    pub paused: bool,
    pub interrupted: bool,
    pub queue: Vec<QueueView>,
    pub counters: Counters,
    pub notice: String,
    pub notice_error: bool,
    pub notice_seq: u64,
    pub cache_len: usize,
    pub active_translations: usize,
    /// Active sticky mode label, e.g. "+ru → public" (empty = none).
    pub sticky: String,
    /// Live server / match info for the Server tab.
    pub live: match_info::LiveInfo,
}

/// Player-name comparison that ignores case and zero-width/bidi decorations. Some TF2 names
/// carry invisible characters and console.log, the RCON `name` reply and the `status` list do
/// not always agree on them, so strip them on both sides before comparing.
fn norm_name(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !matches!(
                *c,
                '\u{200B}'..='\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2060}'..='\u{206F}'
                    | '\u{FEFF}'
                    | '\u{00AD}'
                    | '\u{180E}'
            )
        })
        .map(|c| match c as u32 {
            // fullwidth ASCII (e.g. "Player") -> ASCII
            0xFF01..=0xFF5E => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            0x3000 => ' ',
            _ => c,
        })
        .flat_map(|c| c.to_lowercase())
        .collect::<String>()
        .trim()
        .to_string()
}

/// Compare two player names tolerating zero-width decoration and channel-spoof tags such as
/// "(TEAM) Name" (some players decorate their in-game name with invisible chars + a fake
/// channel tag, which then shows up inside console.log chat lines).
fn same_player_name(a: &str, b: &str) -> bool {
    fn strip_tags(s: &str) -> String {
        let mut t = s.trim();
        loop {
            let mut changed = false;
            for tag in [
                "(team)",
                "(party)",
                "(dead)",
                "(voice)",
                "(spectator)",
                "*dead*",
                "*spec*",
            ] {
                if let Some(r) = t.strip_prefix(tag) {
                    t = r.trim_start();
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        t.to_string()
    }
    let na = norm_name(a);
    let nb = norm_name(b);
    na == nb || strip_tags(&na) == strip_tags(&nb)
}

pub struct EngineHandle {
    pub tx: Sender<EngineMsg>,
    pub shared: Arc<Mutex<SharedState>>,
    pub entries: Receiver<HistoryEntry>,
}

// ---------------------------------------------------------------------------------------------
// Internal types
// ---------------------------------------------------------------------------------------------

struct TranslateJob {
    id: u64,
    text: String,
    src: String,
    tgt: String,
    cfg: Arc<AppConfig>,
}

enum JobKind {
    Incoming { player: String, #[allow(dead_code)] channel: Channel, lang_code: String, mixed: bool },
    Outgoing { lang: String },
    /// `/encrypt-<lang> ...`: translate first, then encrypt the translation and send the token.
    EncryptAfterTranslate { channel: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RconState {
    Disconnected,
    Connecting,
    Connected,
}

struct Group {
    id: u64,
    entry_id: u64,
    channel: Channel,
    segments: Vec<String>,
    /// Segments submitted to RCON (includes the in-flight one).
    submitted: usize,
    /// Segments whose command was accepted by the client.
    confirmed: usize,
    created: Instant,
    player: String,
    preview: String,
    /// True while the translation is still running; the placeholder keeps the arrival order
    /// in the queue and is skipped by the sender until its segments are attached.
    awaiting: bool,
    /// Own command replies (/ru, /fr, /morse, ...) jump ahead of the relay backlog.
    priority: bool,
}

#[derive(Clone)]
struct InFlight {
    group_id: u64,
    #[allow(dead_code)]
    seg_idx: usize,
    rcon_id: i32,
    command: String,
    cmd_prefix: bool,
    at: Instant,
}

/// One own kill waiting in the trash-talk burst buffer.
#[derive(Clone)]
struct PendingKill {
    victim: String,
    /// Killfeed weapon token (market_gardener, obj_sentrygun3, tf_projectile_pipe_remote, ...).
    weapon: String,
    class: Option<&'static str>,
    /// Killfeed `(crit)` suffix.
    crit: bool,
    /// Kill was a crit, a headshot or a one-shot weapon kill (group trigger).
    crit_like: bool,
    /// Kill was a crit/headshot with a headshot-capable weapon (sniper rifle, The Classic,
    /// huntsman, ambassador) - only these get the headshot-specific trash-talk lines.
    headshot: bool,
}

struct RateLimiter {
    tokens: f64,
    last: Instant,
}

impl RateLimiter {
    fn new(cfg: &AppConfig) -> Self {
        Self { tokens: cfg.burst_max.max(1) as f64, last: Instant::now() }
    }
    fn on_config_change(&mut self, cfg: &AppConfig) {
        self.tokens = self.tokens.min(cfg.burst_max.max(1) as f64);
    }
    fn allow(&mut self, cfg: &AppConfig) -> bool {
        let burst = cfg.burst_max.max(1) as f64;
        let window_ms = cfg.burst_window_ms.max(500) as f64;
        let elapsed = self.last.elapsed().as_millis() as f64;
        self.tokens = (self.tokens + elapsed * (burst / window_ms)).min(burst);
        self.last = Instant::now();
        self.tokens >= 1.0
    }
    fn consume(&mut self) {
        self.tokens = (self.tokens - 1.0).max(0.0);
    }
}

// ---------------------------------------------------------------------------------------------
// Public helpers
// ---------------------------------------------------------------------------------------------

/// Starts the engine thread and its translation workers.
pub fn spawn(cfg: AppConfig) -> EngineHandle {
    let (engine_tx, engine_rx) = mpsc::channel::<EngineMsg>();
    let (entry_tx, entry_rx) = mpsc::channel::<HistoryEntry>();
    let shared = Arc::new(Mutex::new(SharedState::default()));
    let svc = Arc::new(TranslateService::new(config::cache_path()));
    let (job_tx, job_rx) = mpsc::channel::<TranslateJob>();
    let job_rx = Arc::new(Mutex::new(job_rx));

    for i in 0..2 {
        let rx = job_rx.clone();
        let tx = engine_tx.clone();
        let svc = svc.clone();
        let _ = std::thread::Builder::new()
            .name(format!("translate-{i}"))
            .spawn(move || {
                crate::sys::lower_current_thread_priority();
                loop {
                let job = {
                    let guard = match rx.lock() {
                        Ok(g) => g,
                        Err(_) => break,
                    };
                    match guard.recv() {
                        Ok(j) => j,
                        Err(_) => break,
                    }
                };
                // English typed with the Russian keyboard layout active ("ME STEAM CRUSHED
                // ЬН ЕЕУФЬ КСРГЫРУВ" = "MY STEAM"): a translator only returns nonsense for it.
                // Map the keys back to QWERTY instead and use the recovered English directly.
                let en_layout = layout::cyrillic_words_look_like_en_layout(&job.text);
                let mut result = if en_layout {
                    let fixed = layout::ru_to_en(&job.text);
                    let tgt_norm = lang::normalize_code(&job.tgt);
                    if tgt_norm == "en" || job.tgt.is_empty() {
                        Ok(TranslateResult { text: fixed, provider: "layout".into(), detected_src: Some("ru".into()) })
                    } else {
                        svc.translate(&job.cfg, &fixed, "en", &job.tgt).map(|mut r| {
                            r.provider = format!("{}+layout", r.provider);
                            r
                        })
                    }
                } else {
                    svc.translate(&job.cfg, &job.text, &job.src, &job.tgt)
                };
                // Google's auto-detect sometimes claims a short foreign word is already English
                // ("oui" -> detected "en", returned unchanged). When the "translation" is just
                // the original text back and our offline detector is confident it is another
                // language, retry once with that language as the explicit source.
                if let Ok(r) = &result {
                    let unchanged = r.text.trim().eq_ignore_ascii_case(job.text.trim());
                    if unchanged && job.src == "auto" {
                        let tgt_norm = lang::normalize_code(&job.tgt);
                        if let Some(det) = lang::detect(&job.text) {
                            if det.confidence >= 0.5 && det.code != tgt_norm {
                                if let Ok(r2) = svc.translate(&job.cfg, &job.text, &det.code, &job.tgt) {
                                    let same = r2.text.trim().eq_ignore_ascii_case(job.text.trim());
                                    if !same {
                                        result = Ok(r2);
                                    }
                                }
                            }
                        }
                    }
                }
                // Still unchanged: the text is not real words for the translator. A very common
                // case is English typed with the Russian keyboard layout active ("ЬМ ЕЕУФЬ"
                // instead of "MY STEAM"); mapping the keys back to QWERTY recovers the English.
                if let Ok(r) = &result {
                    let unchanged = r.text.trim().eq_ignore_ascii_case(job.text.trim());
                    // Only recover when the Cyrillic is NOT real Russian words: a real Russian
                    // message the provider refused to translate (e.g. filtered profanity)
                    // stays unchanged and must never be turned into "JYB PKST//" gibberish.
                    if unchanged && layout::has_cyrillic(&job.text) && !layout::looks_like_russian_text(&job.text) {
                        let fixed = layout::ru_to_en(&job.text);
                        if fixed != job.text && layout::looks_like_english(&fixed) {
                            let mut r2 = r.clone();
                            r2.text = fixed;
                            r2.provider = format!("{}+layout", r2.provider);
                            result = Ok(r2);
                        }
                    }
                }
                // Casual chat casing: mirror the original's first letter case in the output.
                if let Ok(r) = result.as_mut() {
                    let adjusted = casual_first(r.text.clone(), &job.text);
                    if adjusted != r.text {
                        r.text = adjusted;
                    }
                }
                if tx.send(EngineMsg::Translated { id: job.id, result }).is_err() {
                    break;
                }
                }
            });
    }

    // The feed starts empty on every launch: the previous session's history.jsonl is dropped
    // at startup so a restart never shows old messages (or re-processes them from a stale id).
    let _ = std::fs::write(config::history_path(), "");
    let history = HistoryStore::load(&config::history_path(), cfg.history_max.max(50));
    let next_id = history.entries().iter().map(|e| e.id).max().unwrap_or(0);
    let engine = Engine {
        cfg: cfg.clone(),
        shared: shared.clone(),
        history,
        entry_tx,
        next_id,
        pending_jobs: HashMap::new(),
        job_tx,
        svc,
        rcon: Arc::new(Mutex::new(RconClient::new())),
        rcon_state: RconState::Disconnected,
        rcon_detail: cfg.connection().addr(),
        rcon_error: None,
        rcon_attempt_at: Instant::now(),
        rcon_connect_started: None,
        rcon_generation: 0,
        name_query_id: None,
        own_name: cfg.own_name.clone(),
        groups: VecDeque::new(),
        next_group_id: 0,
        inflight: None,
        next_send_at: Instant::now(),
        limiter: RateLimiter::new(&cfg),
        recent_in: VecDeque::new(),
        recent_out: VecDeque::new(),
        paused: false,
        interrupted: false,
        monitor_stop: None,
        monitor_status: MonitorStatus { path: cfg.console_log_path().to_string_lossy().to_string(), ..Default::default() },
        last_log_activity: Instant::now(),
        last_log_cvar_at: Instant::now() - Duration::from_secs(60),
        names: load_names(),
        name_failed: HashSet::new(),
        pending_names: Vec::new(),
        name_lookups_inflight: HashSet::new(),
        prio_entries: HashSet::new(),
        trash_talk_seq: 0,
        trash_burst: Vec::new(),
        trash_burst_last: Instant::now() - Duration::from_secs(60),
        death_say_seq: 0,
        death_say_last: Instant::now() - Duration::from_secs(60),
        own_steam_id: None,
        status_query_id: None,
        status_query_at: Instant::now(),
        status_buf: String::new(),
        last_status_query: Instant::now() - Duration::from_secs(60),
        last_name_query: Instant::now() - Duration::from_secs(60),
        self_tx: engine_tx.clone(),
        tf2_running: false,
        last_tf2_check: Instant::now() - Duration::from_secs(10),
        counters: Counters::default(),
        notice: String::new(),
        notice_error: false,
        notice_seq: 0,
        provider_used: None,
        last_compact: Instant::now(),
        sticky: None,
        server_info: match_info::ServerInfo::default(),
        status_rows: HashMap::new(),
        lobby: match_info::LobbyInfo::default(),
        lobby_query_id: None,
        lobby_query_at: Instant::now(),
        lobby_buf: String::new(),
        lobby_known: false,
        last_lobby_query: Instant::now() - Duration::from_secs(60),
        getpos_id: None,
        getpos_sent_at: Instant::now(),
        last_getpos_query: Instant::now() - Duration::from_millis(200),
        getpos_prev: None,
        self_pos: None,
        self_angles: None,
        speed2d: 0.0,
        speed3d: 0.0,
        speed_vz: 0.0,
        me_class: None,
        me_class_weapon: String::new(),
        me_weapons: Vec::new(),
        me_kills: 0,
        me_deaths: 0,
        me_streak: 0,
        me_best_streak: 0,
        dom: match_info::DomTracker::default(),
        player_class: HashMap::new(),
        player_kd: HashMap::new(),
        feed_kills: VecDeque::new(),
        feed_events: VecDeque::new(),
    };
    let _ = std::thread::Builder::new().name("engine".into()).spawn(move || {
        crate::sys::lower_current_thread_priority();
        engine.run(engine_rx);
    });

    EngineHandle { tx: engine_tx, shared, entries: entry_rx }
}

/// Folds one char for the echo fingerprint: lowercase Latin letters lose their diacritics and
/// every other non-alphanumeric char becomes a separator. TF2 has been observed echoing an
/// own translated message back with the non-ASCII characters stripped ("tu parles français ?"
/// arrives in console.log as "tu parles francais ?"), so the echo fingerprint must ignore
/// accents and punctuation or the echo is mistaken for a fresh own chat message (and, with
/// sticky mode on, re-sent a second time).
fn fp_fold_push(c: char, out: &mut String) {
    let lc = c.to_lowercase().next().unwrap_or(c);
    match lc {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => out.push('a'),
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => out.push('e'),
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => out.push('i'),
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => out.push('o'),
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => out.push('u'),
        'ý' | 'ÿ' | 'ŷ' => out.push('y'),
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => out.push('c'),
        'ñ' | 'ń' | 'ņ' | 'ň' => out.push('n'),
        'ś' | 'ŝ' | 'ş' | 'š' => out.push('s'),
        'ź' | 'ż' | 'ž' => out.push('z'),
        'ŕ' | 'ř' => out.push('r'),
        'ĺ' | 'ļ' | 'ľ' | 'ł' => out.push('l'),
        'ť' | 'ţ' | 'ŧ' => out.push('t'),
        'ď' | 'đ' | 'ð' => out.push('d'),
        'ğ' | 'ĝ' | 'ġ' | 'ģ' => out.push('g'),
        'ķ' => out.push('k'),
        'ĥ' | 'ħ' => out.push('h'),
        'ŵ' => out.push('w'),
        'ĵ' => out.push('j'),
        'ё' => out.push('е'),
        'ß' => out.push_str("ss"),
        'æ' => out.push_str("ae"),
        'œ' => out.push_str("oe"),
        c => out.push(c),
    }
}

/// Chat messages are casual: when the original text starts with a lowercase letter, drop the
/// capital the translator put at the start of its output ("oui tu dois faire ca" ->
/// "yes you have to do that"), so relayed translations read like normal chat instead of a
/// formal sentence. Original starting with a capital (or all caps) leaves the translation as-is.
fn casual_first(output: String, original: &str) -> String {
    let first_orig = original.chars().find(|c| c.is_alphabetic());
    let Some(first_orig) = first_orig else {
        return output;
    };
    if !first_orig.is_lowercase() {
        return output;
    }
    let mut out = String::with_capacity(output.len());
    let mut done = false;
    for c in output.chars() {
        if !done && c.is_alphabetic() {
            done = true;
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn normalize_fp(text: &str) -> String {
    let mut out = String::new();
    let mut sep = true;
    for c in text.chars() {
        let lc = c.to_lowercase().next().unwrap_or(c);
        if lc.is_alphanumeric() {
            fp_fold_push(lc, &mut out);
            sep = false;
        } else if !sep {
            out.push(' ');
            sep = true;
        }
    }
    out.trim_end().to_string()
}

fn preview_of(text: &str, max_chars: usize) -> String {
    let collapsed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else {
        let mut s: String = collapsed.chars().take(max_chars).collect();
        s.push('…');
        s
    }
}

/// Builds the TF2 console command that sends `text` to `channel`.
/// Double quotes are replaced by apostrophes (TF2 does this itself for chat messages) and
/// control characters are stripped so chat content can never break out of the command string.
pub fn build_say_command(channel: Channel, text: &str, use_quotes: bool) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| match c {
            '"' => '\'',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let cleaned = cleaned.trim();
    if use_quotes {
        format!("{} \"{}\"", channel.say_command(), cleaned)
    } else {
        format!("{} {}", channel.say_command(), cleaned)
    }
}

/// Parses the RCON `status` player list lines:
///   `#    123 "Player Name"     [U:1:123456]    09:51   130   0 active`
pub fn parse_status_players(body: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in body.lines() {
        let line = line.trim_start();
        if !line.starts_with('#') {
            continue;
        }
        let Some(q1) = line.find('"') else { continue };
        let rest = &line[q1 + 1..];
        let Some(q2) = rest.find('"') else { continue };
        let name = rest[..q2].trim();
        let after = &rest[q2 + 1..];
        let Some(b1) = after.find("[U:1:") else { continue };
        let after2 = &after[b1 + 5..];
        let Some(b2) = after2.find(']') else { continue };
        let account = &after2[..b2];
        if !account.is_empty() && account.chars().all(|c| c.is_ascii_digit()) && !name.is_empty() {
            out.push((format!("U:1:{}", account), name.to_string()));
        }
    }
    out
}

/// SteamID3 (`U:1:123456`, bracket-less) → SteamID64.
pub fn steam64_from_steamid3(sid: &str) -> Option<u64> {
    let s = sid.trim().trim_start_matches('[').trim_end_matches(']');
    let account: u64 = match s.strip_prefix("U:1:") {
        Some(rest) => rest.parse().ok()?,
        None => s.parse().ok()?,
    };
    Some(76_561_197_960_265_728u64 + account)
}

/// Extracts the persona name from Steam's public profile XML (no API key needed).
pub fn parse_steam_xml_name(body: &str) -> Option<String> {
    let start_tag = "<steamID>";
    let i = body.find(start_tag)?;
    let rest = &body[i + start_tag.len()..];
    let end = rest.find("</steamID>")?;
    let mut name = rest[..end].trim().to_string();
    if let Some(r) = name.strip_prefix("<![CDATA[") {
        name = r.trim_end_matches("]]>").to_string();
    }
    let name = name.trim().to_string();
    if name.is_empty() || name.eq_ignore_ascii_case("null") {
        None
    } else {
        Some(name)
    }
}

/// Fetches the Steam persona name for a SteamID3 from the public profile XML endpoint.
fn fetch_steam_name(sid: &str) -> Option<String> {
    let steam64 = steam64_from_steamid3(sid)?;
    let url = format!("https://steamcommunity.com/profiles/{steam64}/?xml=1");
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(8))
        .user_agent(crate::translate::UA)
        .build();
    let resp = agent.get(&url).call().ok()?;
    let body = resp.into_string().ok()?;
    parse_steam_xml_name(&body)
}

fn names_path() -> std::path::PathBuf {
    config::data_dir().join("names.json")
}

fn load_names() -> HashMap<String, String> {
    std::fs::read_to_string(names_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_names(names: &HashMap<String, String>) {
    if let Ok(json) = serde_json::to_string(names) {
        let _ = std::fs::write(names_path(), json);
    }
}

/// Extracts the player name from the reply to the `name` cvar query.
/// TF2 briefly reports placeholder names ("unnamed", "Player", ...) for the local player around
/// deaths / respawns / map changes. Never learn or follow those as our own name.
pub fn is_placeholder_own_name(name: &str) -> bool {
    let t = name.trim();
    if t.is_empty() || t.chars().count() < 2 {
        return true;
    }
    matches!(
        t.to_ascii_lowercase().as_str(),
        "unnamed" | "player" | "player one" | "player1" | "player 1" | "unknown" | "none" | "null" | "disconnected"
    )
}

pub fn parse_name_reply(body: &str) -> Option<String> {
    let after_eq = match body.find('=') {
        Some(i) => &body[i + 1..],
        None => body,
    };
    let start = after_eq.find('"')?;
    let rest = &after_eq[start + 1..];
    let end = rest.find('"')?;
    let name = rest[..end].trim();
    if name.is_empty() || name.eq_ignore_ascii_case("name") {
        None
    } else {
        Some(name.to_string())
    }
}

// ---------------------------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------------------------

struct Engine {
    cfg: AppConfig,
    shared: Arc<Mutex<SharedState>>,
    history: HistoryStore,
    entry_tx: Sender<HistoryEntry>,
    next_id: u64,
    pending_jobs: HashMap<u64, JobKind>,
    job_tx: Sender<TranslateJob>,
    svc: Arc<TranslateService>,
    rcon: Arc<Mutex<RconClient>>,
    rcon_state: RconState,
    rcon_detail: String,
    rcon_error: Option<String>,
    rcon_attempt_at: Instant,
    rcon_connect_started: Option<Instant>,
    rcon_generation: u64,
    name_query_id: Option<i32>,
    own_name: String,
    groups: VecDeque<Group>,
    next_group_id: u64,
    inflight: Option<InFlight>,
    next_send_at: Instant,
    limiter: RateLimiter,
    recent_in: VecDeque<(String, String, Instant)>,
    recent_out: VecDeque<(String, Instant)>,
    paused: bool,
    interrupted: bool,
    monitor_stop: Option<Arc<AtomicBool>>,
    monitor_status: MonitorStatus,
    /// Last time console.log grew (or a line arrived), used to detect a dead log target.
    last_log_activity: Instant,
    /// Last time `con_logfile` was sent over RCON.
    last_log_cvar_at: Instant,
    /// SteamID3 ("U:1:...") → persona name cache for party chat lines.
    names: HashMap<String, String>,
    /// SteamIDs whose lookup failed (do not retry every message).
    name_failed: HashSet<String>,
    /// Party chat messages waiting for their SteamID → name lookup.
    pending_names: Vec<chat::ChatMessage>,
    name_lookups_inflight: HashSet<String>,
    /// History entry ids of own command replies queued with priority.
    prio_entries: HashSet<u64>,
    /// Auto trash talk: rotation counter and the current burst of own kills waiting to be
    /// announced (group line for 4+ kills or 3+ with a crit / one-shot, else one line per kill).
    trash_talk_seq: u64,
    trash_burst: Vec<PendingKill>,
    trash_burst_last: Instant,
    /// Auto death excuses: rotation counter and last-sent time (killfeed).
    death_say_seq: u64,
    death_say_last: Instant,
    /// The local player's own SteamID3, once learned from an own party-chat echo or by
    /// matching the resolved name against the `name` cvar.
    own_steam_id: Option<String>,
    /// RCON `status` request used to map party-chat SteamIDs to player names without HTTP.
    status_query_id: Option<i32>,
    status_query_at: Instant,
    status_buf: String,
    last_status_query: Instant,
    last_name_query: Instant,
    self_tx: Sender<EngineMsg>,
    tf2_running: bool,
    last_tf2_check: Instant,
    counters: Counters,
    notice: String,
    notice_error: bool,
    notice_seq: u64,
    provider_used: Option<String>,
    last_compact: Instant,
    /// Sticky mode: while set, every plain message the local player types is sent through it.
    sticky: Option<commands::StickySpec>,
    // ---- Server tab live data ----
    server_info: match_info::ServerInfo,
    /// sid -> (row, last seen) from `status` lines in console.log.
    status_rows: HashMap<String, (match_info::StatusRow, Instant)>,
    lobby: match_info::LobbyInfo,
    lobby_query_id: Option<i32>,
    lobby_query_at: Instant,
    lobby_buf: String,
    lobby_known: bool,
    last_lobby_query: Instant,
    getpos_id: Option<i32>,
    getpos_sent_at: Instant,
    last_getpos_query: Instant,
    getpos_prev: Option<(Instant, [f64; 3])>,
    self_pos: Option<[f64; 3]>,
    self_angles: Option<[f64; 3]>,
    speed2d: f32,
    speed3d: f32,
    speed_vz: f32,
    me_class: Option<&'static str>,
    me_class_weapon: String,
    me_weapons: Vec<String>,
    me_kills: u32,
    me_deaths: u32,
    me_streak: u32,
    me_best_streak: u32,
    /// Killfeed-reconstructed dominations/revenge (TF2's 4-unanswered-kill rule).
    dom: match_info::DomTracker,
    /// normalized player name -> class guess (from killfeed weapons).
    player_class: HashMap<String, String>,
    /// normalized player name -> (kills, deaths) from killfeed.
    player_kd: HashMap<String, (u32, u32)>,
    feed_kills: VecDeque<match_info::KillView>,
    feed_events: VecDeque<String>,
}

impl Engine {
    fn run(mut self, rx: Receiver<EngineMsg>) {
        // Console monitoring always runs while the app is open - there is no on/off switch.
        self.start_monitor();
        self.rcon_attempt_at = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_millis(60)) {
                Ok(EngineMsg::Ui(UiCmd::Shutdown)) => break,
                Ok(msg) => self.handle(msg),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            self.tick();
            self.publish();
        }
        self.stop_monitor();
        if let Ok(mut c) = self.rcon.lock() {
            c.disconnect();
        }
        self.svc.flush();
    }

    // ---- helpers -----------------------------------------------------------------------

    fn alloc_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn upsert(&mut self, entry: HistoryEntry) {
        self.history.upsert(entry.clone());
        let _ = self.entry_tx.send(entry);
        if self.last_compact.elapsed() > Duration::from_secs(20)
            && self.history.len() > self.cfg.history_max + 20
        {
            self.history.compact();
            self.last_compact = Instant::now();
        }
    }

    fn set_notice(&mut self, text: impl Into<String>, error: bool) {
        self.notice = text.into();
        self.notice_error = error;
        self.notice_seq += 1;
        self.dbg(&format!("notice: {}", self.notice));
    }

    fn set_provider_used(&mut self, provider: String) {
        self.provider_used = Some(provider);
    }

    fn dbg(&self, msg: &str) {
        if !self.cfg.debug_log {
            return;
        }
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(config::log_path())
        {
            let _ = writeln!(f, "{} {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), msg);
        }
    }

    fn publish(&mut self) {
        let queue: Vec<QueueView> = self
            .groups
            .iter()
            .map(|g| {
                let status = if g.awaiting {
                    "translating"
                } else {
                    match &self.inflight {
                        Some(inf) if inf.group_id == g.id => "sending",
                        _ => "waiting",
                    }
                };
                QueueView {
                    id: g.id,
                    player: g.player.clone(),
                    channel: g.channel.label().to_string(),
                    total: g.segments.len(),
                    submitted: g.submitted.min(g.segments.len()),
                    status: status.to_string(),
                    preview: g.preview.clone(),
                }
            })
            .collect();
        if let Ok(mut s) = self.shared.lock() {
            s.tf2_running = self.tf2_running;
            s.rcon_connected = self.rcon_state == RconState::Connected;
            s.rcon_connecting = self.rcon_state == RconState::Connecting;
            s.rcon_detail = self.rcon_detail.clone();
            s.rcon_error = self.rcon_error.clone();
            s.monitor = self.monitor_status.clone();
            s.provider_primary = self.cfg.provider_primary.clone();
            s.provider_used = self.provider_used.clone();
            s.own_name = self.own_name.clone();
            s.paused = self.paused;
            s.interrupted = self.interrupted;
            s.queue = queue;
            s.counters = self.counters.clone();
            s.notice = self.notice.clone();
            s.notice_error = self.notice_error;
            s.notice_seq = self.notice_seq;
            s.cache_len = self.svc.cache_len();
            s.active_translations = self.pending_jobs.len();
            s.sticky = self.sticky_label();
            s.live = self.build_live();
        }
    }

    /// Snapshots the Server tab live data from the engine's internal state.
    fn build_live(&self) -> match_info::LiveInfo {
        let mut team_by_sid: HashMap<&str, String> = HashMap::new();
        for m in &self.lobby.members {
            let label = match_info::team_label(&m.team);
            if !label.is_empty() {
                team_by_sid.insert(m.sid.as_str(), label);
            }
        }
        let own_key = norm_name(&self.own_name);
        let own_sid = self.own_steam_id.clone();
        let mut players: Vec<match_info::PlayerView> = Vec::new();
        for (row, _) in self.status_rows.values() {
            let key = norm_name(&row.name);
            let (kills, deaths) = self.player_kd.get(&key).copied().unwrap_or((0, 0));
            players.push(match_info::PlayerView {
                sid: row.sid.clone(),
                name: row.name.clone(),
                connected: row.connected.clone(),
                ping: row.ping.clone(),
                state: row.state.clone(),
                team: team_by_sid.get(row.sid.as_str()).cloned().unwrap_or_default(),
                is_me: own_sid.as_deref() == Some(row.sid.as_str()) || (!own_key.is_empty() && key == own_key),
                class_guess: self.player_class.get(&key).cloned().unwrap_or_default(),
                kills,
                deaths,
                dominates: self.dom.dominates(&row.name),
                dominated_by: self.dom.dominated_by(&row.name),
            });
        }
        // Lobby members missing from the status list (very new joins, pending invites).
        for m in &self.lobby.members {
            if players.iter().any(|p| p.sid == m.sid) {
                continue;
            }
            let name = self.names.get(&m.sid).cloned().unwrap_or_else(|| m.sid.clone());
            let key = norm_name(&name);
            let (kills, deaths) = self.player_kd.get(&key).copied().unwrap_or((0, 0));
            players.push(match_info::PlayerView {
                sid: m.sid.clone(),
                name: name.clone(),
                connected: String::new(),
                ping: String::new(),
                state: if m.pending { "pending".into() } else { "lobby".into() },
                team: match_info::team_label(&m.team),
                is_me: own_sid.as_deref() == Some(m.sid.as_str()) || (!own_key.is_empty() && key == own_key),
                class_guess: self.player_class.get(&key).cloned().unwrap_or_default(),
                kills,
                deaths,
                dominates: self.dom.dominates(&name),
                dominated_by: self.dom.dominated_by(&name),
            });
        }
        players.sort_by(|a, b| {
            a.team.cmp(&b.team).then_with(|| {
                let pa: i32 = a.ping.parse().unwrap_or(9999);
                let pb: i32 = b.ping.parse().unwrap_or(9999);
                pa.cmp(&pb).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            })
        });
        match_info::LiveInfo {
            server: self.server_info.clone(),
            players,
            lobby_id: self.lobby.id.clone(),
            lobby_pending: self.lobby.pending,
            lobby_known: self.lobby_known,
            me: match_info::MeInfo {
                class_guess: self.me_class.map(|c| c.to_string()),
                class_weapon: self.me_class_weapon.clone(),
                weapons: self.me_weapons.clone(),
                kills: self.me_kills,
                deaths: self.me_deaths,
                streak: self.me_streak,
                best_streak: self.me_best_streak,
                dominating: self.dom.dominates(&self.own_name),
                dominated_by: self.dom.dominated_by(&self.own_name),
            },
            speed: match_info::SpeedReadout {
                speed2d: self.speed2d,
                speed3d: self.speed3d,
                vz: self.speed_vz,
                pos: self.self_pos.map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]),
                angles: self.self_angles.map(|a| [a[0] as f32, a[1] as f32, a[2] as f32]),
                ready: self.self_pos.is_some(),
            },
            kills: self.feed_kills.iter().cloned().collect(),
            events: self.feed_events.iter().cloned().collect(),
        }
    }

    fn handle(&mut self, msg: EngineMsg) {
        match msg {
            EngineMsg::Ui(cmd) => self.handle_ui(cmd),
            EngineMsg::Monitor(MonitorEvent::Line(line)) => {
                self.last_log_activity = Instant::now();
                self.on_line(&line);
            }
            EngineMsg::Monitor(MonitorEvent::Status(st)) => {
                if st.offset != self.monitor_status.offset || st.file_size != self.monitor_status.file_size {
                    self.last_log_activity = Instant::now();
                }
                if st.rewinds != self.monitor_status.rewinds {
                    self.dbg(&format!(
                        "console log watcher: log file went missing/reappeared (rewinds {}) - continuing from offset {} (size {})",
                        st.rewinds, st.offset, st.file_size
                    ));
                }
                self.monitor_status = st;
            }
            EngineMsg::Translated { id, result } => self.on_translated(id, result),
            EngineMsg::Rcon(ev) => self.on_rcon(ev),
            EngineMsg::NameResolved { steam_id, name } => self.on_name_resolved(steam_id, name),
        }
    }

    fn handle_ui(&mut self, cmd: UiCmd) {
        match cmd {
            UiCmd::UserInput(text) => self.on_user_input(&text),
            UiCmd::ApplyConfig(cfg) => self.apply_config(*cfg),
            UiCmd::ReconnectRcon => {
                self.disconnect_rcon();
                self.rcon_attempt_at = Instant::now();
                self.set_notice("Reconnecting to TF2 RCON…", false);
            }
            UiCmd::PauseQueue => {
                self.paused = true;
                self.set_notice("Sending paused", false);
            }
            UiCmd::ResumeQueue => {
                self.paused = false;
                self.interrupted = false;
                self.set_notice("Sending resumed", false);
            }
            UiCmd::ClearQueue => self.clear_queue(),
            UiCmd::DiscardGroup(gid) => self.discard_group(gid),
            UiCmd::RetryGroup(gid) => self.retry_group(gid),
            UiCmd::RetryEntry(id) => self.retry_entry(id),
            UiCmd::StartMonitor => self.start_monitor(),
            UiCmd::StopMonitor => {
                self.stop_monitor();
                self.set_notice("Console monitoring stopped", false);
            }
            UiCmd::ClearHistory => {
                self.history.clear();
                self.set_notice("Feed cleared", false);
            }
            UiCmd::ClearCache => {
                self.svc.clear_cache();
                self.set_notice("Translation cache cleared", false);
            }
            UiCmd::Shutdown => {}
        }
    }

    // ---- configuration -----------------------------------------------------------------

    fn apply_config(&mut self, new_cfg: AppConfig) {
        let old = self.cfg.clone();
        let old_path = old.console_log_path();
        self.cfg = new_cfg;
        if old.console_log_path() != old_path && self.monitor_stop.is_some() {
            self.start_monitor();
        }
        if self.monitor_stop.is_none() {
            self.start_monitor();
        }
        let conn_changed = old.rcon_host != self.cfg.rcon_host
            || old.rcon_port != self.cfg.rcon_port
            || old.rcon_password_dpapi != self.cfg.rcon_password_dpapi;
        if conn_changed {
            self.disconnect_rcon();
            self.rcon_detail = self.cfg.connection().addr();
            self.rcon_attempt_at = Instant::now();
        }
        self.limiter.on_config_change(&self.cfg);
        if old.own_name != self.cfg.own_name {
            self.own_name = self.cfg.own_name.clone();
        }
        self.set_notice("Settings applied", false);
    }

    // ---- console monitor ---------------------------------------------------------------

    fn start_monitor(&mut self) {
        self.stop_monitor();
        let path: PathBuf = self.cfg.console_log_path();
        if path.as_os_str().is_empty() {
            self.set_notice("Console log path is not configured", true);
            return;
        }
        self.monitor_status = MonitorStatus {
            running: true,
            path: path.to_string_lossy().to_string(),
            ..Default::default()
        };
        let (mtx, mrx) = mpsc::channel::<MonitorEvent>();
        let engine_tx = self.self_tx.clone();
        let _ = std::thread::Builder::new().name("monitor-bridge".into()).spawn(move || {
            crate::sys::lower_current_thread_priority();
            while let Ok(ev) = mrx.recv() {
                if engine_tx.send(EngineMsg::Monitor(ev)).is_err() {
                    break;
                }
            }
        });
        let stop = monitor::spawn(path, true, mtx);
        self.monitor_stop = Some(stop);
    }

    fn stop_monitor(&mut self) {
        if let Some(stop) = self.monitor_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.monitor_status.running = false;
    }

    // ---- RCON --------------------------------------------------------------------------

    fn disconnect_rcon(&mut self) {
        if let Ok(mut c) = self.rcon.lock() {
            c.disconnect();
        }
        self.rcon_state = RconState::Disconnected;
        self.rcon_connect_started = None;
        self.inflight = None;
        self.name_query_id = None;
    }

    fn begin_connect(&mut self) {
        let conn = self.cfg.connection();
        if !conn.has_password() {
            self.rcon_error = Some("No RCON password configured".to_string());
            self.rcon_attempt_at = Instant::now() + Duration::from_secs(5);
            return;
        }
        self.rcon_state = RconState::Connecting;
        self.rcon_connect_started = Some(Instant::now());
        self.rcon_generation += 1;
        let addr = conn.addr();
        let password = conn.password;
        let tx = self.self_tx.clone();
        let rcon_arc = self.rcon.clone();
        let _ = std::thread::Builder::new().name("rcon-connect".into()).spawn(move || {
            crate::sys::lower_current_thread_priority();
            let (ev_tx, ev_rx) = mpsc::channel::<RconEvent>();
            let fwd_tx = tx.clone();
            let _ = std::thread::Builder::new().name("rcon-events".into()).spawn(move || {
                crate::sys::lower_current_thread_priority();
                while let Ok(ev) = ev_rx.recv() {
                    if fwd_tx.send(EngineMsg::Rcon(ev)).is_err() {
                        break;
                    }
                }
            });
            let mut client = RconClient::new();
            match client.connect(&addr, &password, config::CONNECT_TIMEOUT, ev_tx) {
                Ok(()) => {
                    if let Ok(mut guard) = rcon_arc.lock() {
                        *guard = client;
                    }
                }
                Err(e) => {
                    let _ = tx.send(EngineMsg::Rcon(RconEvent::Failed(e)));
                }
            }
        });
    }

    fn on_rcon(&mut self, ev: RconEvent) {
        match ev {
            RconEvent::Connected { auth_ms } => {
                self.rcon_state = RconState::Connected;
                self.rcon_error = None;
                self.rcon_connect_started = None;
                // Show the address the socket actually connected to; the configured value
                // (e.g. the 0.0.0.0 wildcard that is mapped to 127.0.0.1) is shown as a tooltip
                // on the Dashboard card.
                self.rcon_detail = format!("{} • {auth_ms} ms", self.cfg.connection().addr());
                self.limiter = RateLimiter::new(&self.cfg);
                // Read-only query so relay messages from our own player can be recognised.
                let id = self.rcon.lock().ok().and_then(|c| c.send("name").ok());
                self.name_query_id = id;
                self.dbg(&format!("rcn connected ({auth_ms} ms)"));
                self.apply_console_logging("rcon connected");
                self.request_status(0);
            }
            RconEvent::Failed(e) => {
                self.rcon_state = RconState::Disconnected;
                self.rcon_connect_started = None;
                self.rcon_error = Some(e);
                self.rcon_attempt_at = Instant::now() + Duration::from_secs(3);
            }
            RconEvent::Lost(e) => {
                self.rcon_state = RconState::Disconnected;
                self.rcon_error = Some(e.clone());
                self.rcon_connect_started = None;
                self.rcon_attempt_at = Instant::now() + Duration::from_secs(2);
                if let Ok(mut c) = self.rcon.lock() {
                    c.disconnect();
                }
                let had_inflight = self.inflight.take().is_some();
                if !self.groups.is_empty() || had_inflight {
                    self.interrupted = true;
                    self.set_notice(
                        "RCON connection lost mid-delivery - press Resume to continue or Clear queue to drop pending messages",
                        true,
                    );
                }
                self.dbg(&format!("rcn lost: {e}"));
            }
            RconEvent::Reply { id, body, .. } => self.on_rcon_reply(id, &body),
            RconEvent::Sent { .. } | RconEvent::Malformed(_) => {}
        }
    }

    fn on_rcon_reply(&mut self, id: i32, body: &str) {
        if Some(id) == self.lobby_query_id {
            self.lobby_buf.push_str(body);
            self.lobby_buf.push('\n');
            return;
        }
        if Some(id) == self.getpos_id {
            self.getpos_id = None;
            self.apply_getpos(body);
            return;
        }
        if Some(id) == self.status_query_id {
            self.status_buf.push_str(body);
            self.status_buf.push('\n');
            return;
        }
        if Some(id) == self.name_query_id {
            self.name_query_id = None;
            if let Some(name) = parse_name_reply(body) {
                // Auto-detect the local player's name from TF2's own `name` cvar reply whenever
                // the config doesn't pin one, and follow in-game renames. TF2 reports "unnamed"
                // for a moment around deaths / respawns, so placeholder names are ignored -
                // otherwise own kills (trash talk) and own deaths would stop matching.
                if is_placeholder_own_name(&name) {
                    self.dbg(&format!("ignored placeholder own name from TF2: {name}"));
                } else if self.cfg.own_name.trim().is_empty() && self.own_name != name {
                    self.dbg(&format!("own name detected from TF2: {name}"));
                    self.own_name = name;
                }
            }
            return;
        }
        let Some(inf) = self.inflight.clone() else {
            return;
        };
        if inf.rcon_id != id {
            return;
        }
        if body.to_ascii_lowercase().contains("unknown command") {
            if !inf.cmd_prefix {
                // Some client builds need server commands wrapped in `cmd`.
                let wrapped = format!("cmd {}", inf.command);
                let res = self
                    .rcon
                    .lock()
                    .map_err(|_| "RCON lock poisoned".to_string())
                    .and_then(|c| c.send(&wrapped));
                match res {
                    Ok(new_id) => {
                        if let Some(cur) = self.inflight.as_mut() {
                            cur.rcon_id = new_id;
                            cur.command = wrapped;
                            cur.cmd_prefix = true;
                            cur.at = Instant::now();
                        }
                        self.dbg("retrying chat command wrapped in `cmd`");
                    }
                    Err(e) => self.complete_segment(inf.group_id, false, Some(e)),
                }
            } else {
                self.complete_segment(
                    inf.group_id,
                    false,
                    Some("TF2 rejected the chat command (Unknown command)".to_string()),
                );
            }
            return;
        }
        self.complete_segment(inf.group_id, true, None);
    }

    // ---- sending queue -----------------------------------------------------------------

    fn enqueue_group(&mut self, entry_id: u64, channel: Channel, segments: Vec<String>, player: String, preview: String) {
        if segments.is_empty() {
            return;
        }
        if !self.push_group(entry_id, channel, segments, player, preview, false) {
            if let Some(mut e) = self.history.get(entry_id).cloned() {
                e.status = "failed".into();
                e.detail = Some("Send queue is full - message was not delivered".into());
                self.upsert(e);
            }
        }
    }

    fn push_group(&mut self, entry_id: u64, channel: Channel, segments: Vec<String>, player: String, preview: String, awaiting: bool) -> bool {
        if self.groups.len() >= self.cfg.queue_max.max(1) {
            self.counters.failed += 1;
            self.set_notice("Send queue is full - message dropped", true);
            return false;
        }
        self.next_group_id += 1;
        let gid = self.next_group_id;
        self.groups.push_back(Group {
            id: gid,
            entry_id,
            channel,
            segments,
            submitted: 0,
            confirmed: 0,
            created: Instant::now(),
            player,
            preview,
            awaiting,
            priority: self.prio_entries.contains(&entry_id),
        });
        self.dbg(&format!("queued group {gid} for entry {entry_id} on {}", channel.as_str()));
        true
    }

    /// Reserves the message's place in the queue at arrival time so simultaneous players are
    /// delivered in arrival order even though translations complete asynchronously.
    fn enqueue_placeholder(&mut self, entry_id: u64, channel: Channel, player: String, preview: String) {
        self.push_group(entry_id, channel, Vec::new(), player, preview, true);
    }

    /// Fills a reserved group with the finished translation. Returns false when the
    /// placeholder was removed in the meantime (queue cleared / expired).
    fn attach_segments(&mut self, entry_id: u64, channel: Channel, segments: Vec<String>, preview: String) -> bool {
        if let Some(g) = self.groups.iter_mut().find(|g| g.entry_id == entry_id && g.awaiting) {
            g.channel = channel;
            g.segments = segments;
            g.preview = preview;
            g.awaiting = false;
            g.created = Instant::now();
            true
        } else {
            false
        }
    }

    fn pump_send(&mut self, now: Instant) {
        if self.paused || self.interrupted || self.rcon_state != RconState::Connected {
            return;
        }
        if self.inflight.is_some() {
            return;
        }
        // Own command replies (priority groups) jump the relay backlog so a `/ru ...` typed in
        // game answers right away even while incoming messages are still translating.
        let pos = match self.groups.iter().position(|g| g.priority) {
            Some(p) => p,
            None if !self.groups.is_empty() => 0,
            None => return,
        };
        {
            let g = &self.groups[pos];
            if g.awaiting {
                // Keep arrival order: wait for the front message's translation instead of
                // letting later messages jump ahead. Priority groups only wait for their own
                // (own-command) translation.
                return;
            }
            if g.submitted >= g.segments.len() {
                let g = self.groups.remove(pos).unwrap();
                self.complete_group(g);
                return;
            }
        }
        let (gid, seg_idx, seg, channel) = {
            let g = &self.groups[pos];
            (g.id, g.submitted, g.segments[g.submitted].clone(), g.channel)
        };
        // Party chat has no server-side chat throttle: send those immediately (command
        // confirmations, trash talk / death lines, party relays ...). Public and team chat
        // share TF2's chat rate limit, so they keep the configured minimum gap and the burst
        // limiter - the queue retries on later ticks until a token is free.
        let instant = channel == Channel::Party;
        if !instant && now < self.next_send_at {
            return;
        }
        if !instant && !self.limiter.allow(&self.cfg) {
            return;
        }
        let cmd = build_say_command(channel, &seg, self.cfg.use_quotes);
        let send_res = self
            .rcon
            .lock()
            .map_err(|_| "RCON lock poisoned".to_string())
            .and_then(|c| c.send(&cmd));
        match send_res {
            Ok(id) => {
                if let Some(g) = self.groups.iter_mut().find(|g| g.id == gid) {
                    g.submitted += 1;
                }
                self.inflight = Some(InFlight {
                    group_id: gid,
                    seg_idx,
                    rcon_id: id,
                    command: cmd,
                    cmd_prefix: false,
                    at: now,
                });
                if !instant {
                    self.limiter.consume();
                    self.next_send_at = now + Duration::from_millis(self.cfg.min_interval_ms.max(100));
                }
                self.mark_entry_sending(gid);
                // Remember what we sent so an echo can never be translated again. Arabic is
                // sent as reversed presentation forms while the echo is compared after being
                // converted back to logical Arabic, so remember that form as well.
                self.recent_out.push_back((normalize_fp(&seg), now));
                if crate::arabic::contains_presentation_forms(&seg) {
                    self.recent_out.push_back((normalize_fp(&crate::arabic::unfix_from_tf2(&seg)), now));
                }
                while self.recent_out.len() > 64 {
                    self.recent_out.pop_front();
                }
            }
            Err(e) => {
                self.rcon_state = RconState::Disconnected;
                self.rcon_error = Some(e.clone());
                self.rcon_attempt_at = now + Duration::from_secs(2);
                self.set_notice(format!("Could not send to TF2: {e}"), true);
            }
        }
    }

    fn mark_entry_sending(&mut self, gid: u64) {
        let entry_id = self.groups.iter().find(|g| g.id == gid).map(|g| g.entry_id);
        if let Some(entry_id) = entry_id {
            if let Some(mut e) = self.history.get(entry_id).cloned() {
                if e.status != "sending" {
                    e.status = "sending".into();
                    self.upsert(e);
                }
            }
        }
    }

    /// The client never replied to a submitted segment. It was already counted as submitted;
    /// stop waiting for the reply and move on to the next segment (or finish the group).
    fn timeout_segment(&mut self, group_id: u64) {
        self.inflight = None;
        if let Some(pos) = self.groups.iter().position(|g| g.id == group_id) {
            if self.groups[pos].submitted >= self.groups[pos].segments.len() {
                let g = self.groups.remove(pos).unwrap();
                self.complete_group(g);
            }
        }
        self.set_notice("No reply from TF2 for a chat command - continuing (delivery unconfirmed)", false);
    }

    fn complete_segment(&mut self, group_id: u64, ok: bool, error: Option<String>) {
        self.inflight = None;
        let Some(pos) = self.groups.iter().position(|g| g.id == group_id) else {
            return;
        };
        if !ok {
            let g = self.groups.remove(pos).unwrap();
            self.fail_group(g, error.unwrap_or_else(|| "command rejected".to_string()));
            return;
        }
        self.groups[pos].confirmed += 1;
        if self.groups[pos].submitted >= self.groups[pos].segments.len() {
            let g = self.groups.remove(pos).unwrap();
            self.complete_group(g);
        }
    }

    fn complete_group(&mut self, g: Group) {
        self.prio_entries.remove(&g.entry_id);
        let total = g.segments.len();
        let confirmed = g.confirmed.min(total);
        self.counters.sent_messages += 1;
        self.counters.sent_segments += confirmed as u64;
        let detail = if confirmed == total {
            "Commands accepted by the TF2 client (delivery to other players cannot be confirmed)"
        } else {
            "Some segments were not confirmed by the TF2 client"
        };
        if let Some(mut e) = self.history.get(g.entry_id).cloned() {
            e.status = "sent".into();
            e.detail = Some(format!("{detail} - {confirmed}/{total} segments accepted"));
            self.upsert(e);
        }
        self.set_notice(
            format!(
                "Sent {} to {} ({}/{} segments accepted by the client)",
                g.preview,
                g.channel.label().to_lowercase(),
                confirmed,
                total
            ),
            false,
        );
        self.dbg(&format!("group {} complete ({confirmed}/{total})", g.id));
    }

    fn fail_group(&mut self, g: Group, error: String) {
        self.prio_entries.remove(&g.entry_id);
        self.counters.failed += 1;
        if let Some(mut e) = self.history.get(g.entry_id).cloned() {
            e.status = "failed".into();
            e.detail = Some(error.clone());
            self.upsert(e);
        }
        self.set_notice(format!("Failed to send to {}: {error}", g.channel.label()), true);
    }

    fn clear_queue(&mut self) {
        let mut cleared = 0;
        while let Some(g) = self.groups.pop_front() {
            self.prio_entries.remove(&g.entry_id);
            cleared += 1;
            if let Some(mut e) = self.history.get(g.entry_id).cloned() {
                e.status = "expired".into();
                e.detail = Some("Queue cleared by user".into());
                self.upsert(e);
            }
        }
        self.interrupted = false;
        self.set_notice(format!("Cleared {cleared} pending message(s)"), false);
    }

    fn discard_group(&mut self, gid: u64) {
        if let Some(pos) = self.groups.iter().position(|g| g.id == gid) {
            let g = self.groups.remove(pos).unwrap();
            if let Some(mut e) = self.history.get(g.entry_id).cloned() {
                e.status = "expired".into();
                e.detail = Some("Discarded by user".into());
                self.upsert(e);
            }
            if self.inflight.as_ref().map(|i| i.group_id) == Some(gid) {
                self.inflight = None;
            }
            self.set_notice("Pending message discarded", false);
        }
    }

    fn retry_group(&mut self, gid: u64) {
        let entry_id = self.groups.iter().find(|g| g.id == gid).map(|g| g.entry_id);
        let entry_id = match entry_id {
            Some(e) => e,
            None => {
                // The group may already have finished: look for the entry whose segments match.
                self.set_notice("No pending group with that id", true);
                return;
            }
        };
        if let Some(mut e) = self.history.get(entry_id).cloned() {
            if e.segments.is_empty() {
                self.retry_entry(entry_id);
                return;
            }
            let ch = Channel::from_str(&e.channel).unwrap_or(Channel::Public);
            let segs = std::mem::take(&mut e.segments);
            e.status = "queued".into();
            e.detail = None;
            self.upsert(e.clone());
            self.enqueue_group(entry_id, ch, segs, e.player.clone(), preview_of(e.translated.as_deref().unwrap_or(&e.original), 60));
            self.set_notice("Re-queued pending message", false);
        }
    }

    fn expire_groups(&mut self, now: Instant) {
        let expiry = Duration::from_secs(self.cfg.queue_expiry_s.max(5));
        let mut expired_ids: Vec<u64> = Vec::new();
        for g in &self.groups {
            if !g.awaiting && g.submitted == 0 && now.duration_since(g.created) > expiry {
                expired_ids.push(g.id);
            }
        }
        for gid in expired_ids {
            if let Some(pos) = self.groups.iter().position(|g| g.id == gid) {
                let g = self.groups.remove(pos).unwrap();
                self.counters.failed += 1;
                if let Some(mut e) = self.history.get(g.entry_id).cloned() {
                    e.status = "expired".into();
                    e.detail = Some("Expired in the send queue before delivery".into());
                    self.upsert(e);
                }
            }
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.last_tf2_check) >= Duration::from_secs(2) {
            self.tf2_running = monitor::tf2_running();
            self.last_tf2_check = now;
        }
        match self.rcon_state {
            RconState::Disconnected => {
                if now >= self.rcon_attempt_at {
                    self.begin_connect();
                }
            }
            RconState::Connecting => {
                if let Some(t) = self.rcon_connect_started {
                    if now.duration_since(t) > Duration::from_secs(6) {
                        self.rcon_state = RconState::Disconnected;
                        self.rcon_connect_started = None;
                        self.rcon_error = Some("Timed out connecting to RCON".into());
                        self.rcon_attempt_at = now + Duration::from_secs(2);
                    }
                }
            }
            RconState::Connected => {}
        }
        if let Some(inf) = &self.inflight {
            if now.duration_since(inf.at) > Duration::from_secs(4) {
                let gid = inf.group_id;
                self.timeout_segment(gid);
            }
        }
        if let Some(id) = self.status_query_id {
            if now.duration_since(self.status_query_at) >= Duration::from_millis(450) {
                self.status_query_id = None;
                let buf = std::mem::take(&mut self.status_buf);
                self.apply_status(&buf);
                let _ = id;
            }
        }
        if self.rcon_state == RconState::Connected && now.duration_since(self.last_status_query) > Duration::from_secs(25) {
            self.request_status(1000);
        }
        // ---- Server tab live polling --------------------------------------------------
        // Status rows older than the poll cadence (25 s) are dropped.
        self.status_rows.retain(|_, (_, seen)| seen.elapsed() < Duration::from_secs(75));
        // Finalize a tf_lobby_debug reply (GC lobby roster: SteamIDs + teams).
        if self.lobby_query_id.is_some() && self.lobby_query_at.elapsed() >= Duration::from_millis(350) {
            self.lobby_query_id = None;
            let buf = std::mem::take(&mut self.lobby_buf);
            if let Some(info) = match_info::parse_lobby_debug(&buf) {
                let changed = self.lobby.id != info.id || self.lobby.members.len() != info.members.len();
                self.lobby = info;
                self.lobby_known = true;
                if changed {
                    self.dbg(&format!(
                        "lobby: id {} members {} pending {}",
                        self.lobby.id,
                        self.lobby.members.len(),
                        self.lobby.pending
                    ));
                }
            } else if buf.to_ascii_lowercase().contains("failed to find lobby") {
                self.lobby = match_info::LobbyInfo::default();
                self.lobby_known = false;
            }
        }
        if self.rcon_state == RconState::Connected
            && self.tf2_running
            && self.lobby_query_id.is_none()
            && now.duration_since(self.last_lobby_query) > Duration::from_secs(30)
        {
            self.last_lobby_query = now;
            if let Ok(mut c) = self.rcon.lock() {
                if let Ok(id) = c.send("tf_lobby_debug") {
                    self.lobby_query_id = Some(id);
                    self.lobby_query_at = now;
                    self.lobby_buf.clear();
                }
            }
        }
        // Own position/velocity: poll `getpos` ~10x/s while connected; replies arrive on the
        // RCON channel and never reach console.log.
        if self.getpos_id.is_some() && now.duration_since(self.getpos_sent_at) > Duration::from_millis(400) {
            self.getpos_id = None;
        }
        if self.rcon_state == RconState::Connected
            && self.tf2_running
            && self.getpos_id.is_none()
            && now.duration_since(self.last_getpos_query) >= Duration::from_millis(100)
        {
            self.last_getpos_query = now;
            if let Ok(mut c) = self.rcon.lock() {
                if let Ok(id) = c.send("getpos") {
                    self.getpos_id = Some(id);
                    self.getpos_sent_at = now;
                }
            }
        }
        // Refresh our own name regularly so in-game renames are picked up without a restart.
        if self.rcon_state == RconState::Connected
            && self.name_query_id.is_none()
            && now.duration_since(self.last_name_query) > Duration::from_secs(20)
        {
            self.last_name_query = now;
            if let Ok(mut c) = self.rcon.lock() {
                if let Ok(id) = c.send("name") {
                    self.name_query_id = Some(id);
                }
            }
        }
        // If the log target died (map load, con_logfile reset) re-apply it. The on_line map
        // hooks catch map loads quickly; this idle check is the safety net.
        if self.rcon_state == RconState::Connected
            && self.cfg.ensure_console_logging
            && self.tf2_running
            && now.duration_since(self.last_log_activity) > Duration::from_secs(20)
            && now.duration_since(self.last_log_cvar_at) > Duration::from_secs(15)
        {
            self.apply_console_logging("log idle");
        }
        self.expire_groups(now);
        self.flush_trash_burst(now, false);
        self.pump_send(now);
    }

    // ---- incoming chat -----------------------------------------------------------------

    fn console_log_filename(&self) -> String {
        self.cfg
            .console_log_path()
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "console.log".to_string())
    }

    /// Re-enables TF2's console.log target for this session over RCON. Map loads reset
    /// `con_logfile` (observed live: the log stopped updating after loading a map without
    /// `-condebug` and resumed immediately after `con_logfile console.log`).
    fn apply_console_logging(&mut self, why: &str) {
        if !self.cfg.ensure_console_logging || self.rcon_state != RconState::Connected {
            return;
        }
        if self.last_log_cvar_at.elapsed() < Duration::from_secs(5) {
            return;
        }
        let cmd = format!("con_logfile {}", self.console_log_filename());
        let sent = self.rcon
            .lock()
            .map(|c| {
                let ok = c.send(&cmd).is_ok();
                // Party chat is only reachable through the party client debug log:
                //   [PartyClientDbg] [Chat] [U:1:...] [k_eTFPartyChatType_MemberChat (1)]: text
                if ok {
                    let _ = c.send("tf_mm_partyclient_debug 1");
                }
                ok
            })
            .unwrap_or(false);
        if sent {
            self.last_log_cvar_at = Instant::now();
            self.last_log_activity = Instant::now();
            self.dbg(&format!("console logging ensured ({why}): {cmd}; tf_mm_partyclient_debug 1"));
        }
    }

    fn on_line(&mut self, line: &str) {
        // Map loads reset con_logfile unless TF2 was started with -condebug.
        if line.contains("Redownloading all lightmaps")
            || line.starts_with("Connected to ")
            || line.contains("Map change")
            || line.contains("**** Map")
            || line.contains("EntSelectSpawnPoint")
        {
            self.apply_console_logging("map load");
        }
        // TF2's client `status` player list is printed to console.log; the RCON reply body for
        // `status` is empty on current builds. Learn player names / our own SteamID from these
        // lines as they stream past (status is requested every ~25 s). With `con_timestamp 1`
        // every line carries a "M/D/YYYY - HH:MM:SS: " prefix first, so strip it before the
        // `#` check or status lines are never recognised on timestamped logs.
        let status_line = chat::strip_timestamp_prefix(line).unwrap_or(line);
        let trimmed_line = status_line.trim_start();
        // Server header lines of a `status` block ("hostname: ...", "map     : ..."). A
        // different hostname/map means we're somewhere else: drop the old live state.
        let old_host = self.server_info.hostname.clone();
        let old_map = self.server_info.map.clone();
        if self.server_info.apply_line(trimmed_line) {
            let host_changed = !old_host.is_empty()
                && !self.server_info.hostname.is_empty()
                && self.server_info.hostname != old_host;
            let map_changed = !old_map.is_empty()
                && !self.server_info.map.is_empty()
                && self.server_info.map != old_map;
            if host_changed || map_changed {
                self.reset_live_state("server/map change");
            }
        }
        if trimmed_line.starts_with('#') && trimmed_line.contains("[U:1:") {
            self.apply_status(trimmed_line);
            if let Some(row) = match_info::parse_player_row(trimmed_line) {
                self.status_rows.insert(row.sid.clone(), (row, Instant::now()));
            }
        }
        if let Some(ev) = match_info::parse_event_line(status_line) {
            self.push_event(ev);
        }
        self.on_roster_line(status_line);
        if let Some(m) = chat::parse_chat_line(line) {
            self.on_chat(m);
        } else {
            // Not a chat line: the TF2 killfeed also prints to console.log
            // ("Killer killed Victim with weapon. (crit)") - feed the live tracker and
            // auto trash talk / death excuses.
            self.record_live_killfeed(status_line);
            self.on_killfeed(status_line);
        }
    }

    fn push_event(&mut self, text: String) {
        if self.feed_events.len() >= 24 {
            self.feed_events.pop_front();
        }
        self.feed_events.push_back(text);
    }

    fn reset_live_state(&mut self, why: &str) {
        self.dbg(&format!("live info reset ({why})"));
        self.status_rows.clear();
        self.lobby = match_info::LobbyInfo::default();
        self.lobby_known = false;
        self.dom.reset();
        self.player_class.clear();
        self.player_kd.clear();
        self.feed_kills.clear();
        self.feed_events.clear();
        self.getpos_prev = None;
        self.me_kills = 0;
        self.me_deaths = 0;
        self.me_streak = 0;
        self.me_weapons.clear();
    }

    /// Disconnects / auto-balance / own team switch clear a player's nemesis relations, like
    /// TF2's RemoveNemesisRelationships does on team change and disconnect.
    fn on_roster_line(&mut self, line: &str) {
        let l = line.trim();
        if l.is_empty() || l.len() > 200 || l.contains(" : ") {
            return;
        }
        let mut who: Option<String> = None;
        if let Some(n) = l.strip_suffix(" disconnected") {
            who = Some(n.to_string());
        } else if let Some(n) = l.strip_suffix(" has been idle for too long and has been kicked") {
            who = Some(n.to_string());
        } else if let Some(n) = l.strip_suffix(" was moved to the other team for game balance") {
            who = Some(n.to_string());
        } else if l.starts_with("You have switched to team ") && !self.own_name.is_empty() {
            who = Some(self.own_name.clone());
        }
        if let Some(name) = who {
            let key = norm_name(&name);
            self.dom.on_leave(&name);
            self.player_class.remove(&key);
            self.player_kd.remove(&key);
            self.dbg(&format!("roster event: {name} (relations cleared)"));
        }
    }

    /// Updates the Server tab killfeed, per-player stats/class guesses and the domination
    /// tracker for every kill the console logs (the client's killfeed prints all kills).
    fn record_live_killfeed(&mut self, line: &str) {
        let Some(k) = crate::trashtalk::parse_kill(line) else {
            return;
        };
        let teamkill = k.victim.starts_with("his teammate ");
        let victim_clean = k.victim.strip_prefix("his teammate ").unwrap_or(&k.victim).trim().to_string();
        if victim_clean.is_empty() {
            return;
        }
        let own_kill = !teamkill && !self.own_name.is_empty() && same_player_name(&k.killer, &self.own_name);
        let own_death = !teamkill && !self.own_name.is_empty() && !own_kill && same_player_name(&victim_clean, &self.own_name);
        let is_world = k.weapon.eq_ignore_ascii_case("world");
        let weapon_label = match_info::weapon_label(&k.weapon);
        if !teamkill {
            let kk = norm_name(&k.killer);
            let vk = norm_name(&victim_clean);
            if !is_world {
                if let Some(cls) = crate::trashtalk::weapon_class(&k.weapon) {
                    self.player_class.insert(kk.clone(), cls.to_string());
                    if own_kill {
                        self.me_class = Some(cls);
                        self.me_class_weapon = k.weapon.clone();
                    }
                }
                let e = self.player_kd.entry(kk).or_insert((0, 0));
                e.0 = e.0.saturating_add(1);
                if own_kill {
                    self.me_kills = self.me_kills.saturating_add(1);
                    self.me_streak = self.me_streak.saturating_add(1);
                    self.me_best_streak = self.me_best_streak.max(self.me_streak);
                    if !self.me_weapons.iter().any(|w| w.eq_ignore_ascii_case(&weapon_label)) {
                        self.me_weapons.push(weapon_label.clone());
                    }
                }
                if let Some(ev) = self.dom.on_kill(&k.killer, &victim_clean) {
                    let me_key = norm_name(&self.own_name);
                    let msg = match &ev {
                        match_info::DomEvent::Domination { dominator, victim, total } => {
                            if !me_key.is_empty() && norm_name(dominator) == me_key {
                                format!(
                                    "DOMINATION: you are dominating {} ({} active)",
                                    victim, total
                                )
                            } else if !me_key.is_empty() && norm_name(victim) == me_key {
                                format!("{} is dominating you", dominator)
                            } else {
                                format!("{} is dominating {}", dominator, victim)
                            }
                        }
                        match_info::DomEvent::Revenge { avenger, former_dominator } => {
                            if !me_key.is_empty() && norm_name(avenger) == me_key {
                                format!("REVENGE: you ended {}'s domination", former_dominator)
                            } else if !me_key.is_empty() && norm_name(former_dominator) == me_key {
                                format!("{} got revenge on you", avenger)
                            } else {
                                format!("{} got revenge on {}", avenger, former_dominator)
                            }
                        }
                    };
                    self.dbg(&format!("killfeed domination event: {msg}"));
                    self.push_event(msg);
                }
            }
            let e = self.player_kd.entry(vk).or_insert((0, 0));
            e.1 = e.1.saturating_add(1);
            if own_death {
                self.me_deaths = self.me_deaths.saturating_add(1);
                self.me_streak = 0;
            }
        }
        if self.feed_kills.len() >= 40 {
            self.feed_kills.pop_front();
        }
        self.feed_kills.push_back(match_info::KillView {
            killer: k.killer.clone(),
            victim: victim_clean,
            weapon: weapon_label,
            crit: k.crit,
            own_kill,
            own_death,
            at: Instant::now(),
        });
    }

    fn apply_getpos(&mut self, body: &str) {
        let t = Instant::now();
        let Some((pos, ang)) = match_info::parse_getpos(body) else {
            return;
        };
        if let Some((pt, ppos)) = self.getpos_prev {
            let dt = (t - pt).as_secs_f64();
            if dt > 0.001 && dt < 1.5 {
                let (v2, v3, vz) = match_info::speed_from(ppos, pos, dt);
                self.speed2d = v2;
                self.speed3d = v3;
                self.speed_vz = vz;
            }
        }
        self.getpos_prev = Some((t, pos));
        self.self_pos = Some(pos);
        self.self_angles = Some(ang);
    }

    /// Party chat lines arrive as `[PartyClientDbg] [Chat] [U:1:...] ...`: resolve the SteamID to
    /// a persona name (cached, fetched in the background) before processing the message.
    fn on_chat(&mut self, mut m: chat::ChatMessage) {
        if let Some(sid) = m.steam_id.clone() {
            // Our own SteamID wins over the cached name map: after an in-game rename the cache
            // can still hold the old name, which would stop own-chat commands from matching.
            if self.own_steam_id.as_deref() == Some(sid.as_str()) && !self.own_name.is_empty() {
                m.player = self.own_name.clone();
            } else if let Some(name) = self.names.get(&sid).cloned() {
                m.player = name;
            } else if self.name_failed.contains(&sid) {
                // keep the [U:1:...] placeholder
            } else {
                if self.pending_names.len() < 64 {
                    self.pending_names.push(m);
                }
                // Local RCON `status` lists every player on the server as Name + [U:1:...],
                // which covers party members in the same match without any HTTP lookup.
                if !self.request_status(800) && self.status_query_id.is_none() {
                    self.spawn_name_lookup(&sid);
                }
                return;
            }
        }
        self.process_chat(m);
    }

    fn request_status(&mut self, min_interval_ms: u64) -> bool {
        if self.rcon_state != RconState::Connected || self.status_query_id.is_some() {
            return false;
        }
        if self.last_status_query.elapsed() < Duration::from_millis(min_interval_ms) {
            return false;
        }
        let id = self.rcon.lock().ok().and_then(|c| c.send("status").ok());
        if let Some(id) = id {
            self.status_query_id = Some(id);
            self.status_query_at = Instant::now();
            self.status_buf.clear();
            self.last_status_query = Instant::now();
            true
        } else {
            false
        }
    }

    fn apply_status(&mut self, buf: &str) {
        let players = parse_status_players(buf);
        if players.is_empty() {
            return;
        }
        let mut changed = false;
        for (sid, name) in &players {
            if self.names.get(sid).map(|n| n != name).unwrap_or(true) {
                self.names.insert(sid.clone(), name.clone());
                changed = true;
            }
        }
        if changed {
            save_names(&self.names);
        }
        // Own identity: the RCON `name` reply gives our current name; the status player list
        // (RCON reply body or the console.log lines it prints) ties that name to our SteamID and
        // afterwards follows renames of the same SteamID.
        if let Some(own_sid) = self.own_steam_id.clone() {
            if let Some((_, name)) = players.iter().find(|(sid, _)| *sid == own_sid) {
                if !is_placeholder_own_name(name)
                    && !same_player_name(name, &self.own_name)
                    && self.cfg.own_name.trim().is_empty()
                {
                    self.dbg(&format!("own name updated from status: {name}"));
                    self.own_name = name.clone();
                }
            }
        } else if !self.own_name.is_empty() {
            if let Some((sid, _)) = players
                .iter()
                .find(|(_, name)| same_player_name(name, &self.own_name))
            {
                self.own_steam_id = Some(sid.clone());
                self.dbg(&format!("learned own SteamID from status: {sid}"));
            }
        }
        let waiting = std::mem::take(&mut self.pending_names);
        let mut rest = Vec::new();
        for m in waiting {
            match m.steam_id.clone() {
                Some(sid)
                    if self.names.contains_key(&sid)
                        || self.own_steam_id.as_deref() == Some(sid.as_str())
                        || self.name_failed.contains(&sid) =>
                {
                    self.on_chat(m);
                }
                Some(sid) => {
                    self.spawn_name_lookup(&sid);
                    rest.push(m);
                }
                None => self.on_chat(m),
            }
        }
        self.pending_names = rest;
    }

    fn on_name_resolved(&mut self, steam_id: String, name: Option<String>) {
        self.name_lookups_inflight.remove(&steam_id);
        match name {
            Some(n) => {
                if !self.own_name.is_empty()
                    && same_player_name(&n, &self.own_name)
                    && self.own_steam_id.is_none()
                {
                    self.own_steam_id = Some(steam_id.clone());
                }
                self.names.insert(steam_id.clone(), n);
                save_names(&self.names);
            }
            None => {
                self.name_failed.insert(steam_id.clone());
            }
        }
        let waiting = std::mem::take(&mut self.pending_names);
        let mut rest = Vec::new();
        for m in waiting {
            if m.steam_id.as_deref() == Some(steam_id.as_str()) {
                self.on_chat(m);
            } else {
                rest.push(m);
            }
        }
        self.pending_names = rest;
    }

    fn spawn_name_lookup(&mut self, steam_id: &str) {
        if !self.name_lookups_inflight.insert(steam_id.to_string()) {
            return;
        }
        let sid = steam_id.to_string();
        let tx = self.self_tx.clone();
        let _ = std::thread::Builder::new().name("steam-name".into()).spawn(move || {
            crate::sys::lower_current_thread_priority();
            let name = fetch_steam_name(&sid);
            let _ = tx.send(EngineMsg::NameResolved { steam_id: sid, name });
        });
    }

    fn process_chat(&mut self, mut m: chat::ChatMessage) {
        // Text converted with the "Arabic for TF2" presentation-form trick (by another app
        // instance) is turned back into logical Arabic first, so detection, translation,
        // echo-matching and the feed all see normal Arabic.
        if crate::arabic::contains_presentation_forms(&m.text) {
            let logical = crate::arabic::unfix_from_tf2(&m.text);
            if logical != m.text {
                self.dbg(&format!(
                    "arabic fix: converted incoming presentation forms -> {}",
                    preview_of(&logical, 60)
                ));
                m.text = logical;
            }
        }
        self.counters.received += 1;
        let now = Instant::now();
        let fp = normalize_fp(&m.text);

        // Loop prevention: never translate our own outgoing text if it ever appears in the log.
        let echo_window = Duration::from_millis(self.cfg.echo_suppress_window_ms.max(1000));
        while let Some((_, t)) = self.recent_out.front() {
            if now.duration_since(*t) > echo_window {
                self.recent_out.pop_front();
            } else {
                break;
            }
        }
        let is_own = (!self.own_name.is_empty() && same_player_name(&m.player, &self.own_name))
            || (m.steam_id.is_some() && m.steam_id == self.own_steam_id);
        // An echo is OUR OWN text coming back from TF2: same fingerprint AND the local player
        // (or our own SteamID) as the sender. Identical text from somebody else is a real
        // message and must be processed normally - e.g. a teammate posting the same ENC1 token
        // we just sent has to be decrypted and relayed, not swallowed by the fingerprint check.
        if is_own && self.recent_out.iter().any(|(f, _)| *f == fp) {
            if let Some(sid) = &m.steam_id {
                if self.own_steam_id.is_none() {
                    self.own_steam_id = Some(sid.clone());
                    self.dbg(&format!("learned own SteamID from party chat echo: {sid}"));
                }
            }
            self.dbg(&format!("suppressed own echo from {}", m.player));
            return;
        }
        // Slash commands typed by the local player in TF2's own chat (public, team or party).
        // TF2 echoes own chat lines into console.log; a recognised command is executed and its
        // result goes to the configured outgoing channel. The literal "/cmd" text itself has
        // already been delivered by TF2 - it cannot be intercepted before sending.
        if is_own {
            if let Some(sid) = &m.steam_id {
                if self.own_steam_id.is_none() {
                    self.own_steam_id = Some(sid.clone());
                }
            }
            // Our own chat lines count against TF2's server-side chat throttle too: they
            // consume a rate-limiter token and push the next send out past TF2's minimum gap.
            // Measured on a live listen server: a `say` less than ~1 s after another message is
            // silently dropped, and ~4 messages in a row trigger a ~5 s lockout.
            if m.channel != Channel::Party {
                // Party chat has no throttle; public/team chat do (see pump_send).
                self.limiter.consume();
                let reply_delay = Duration::from_millis(self.cfg.min_interval_ms.max(1000) + 150);
                self.next_send_at = self.next_send_at.max(Instant::now() + reply_delay);
            }
            let trimmed = m.text.trim();
            if self.cfg.allow_chat_commands && trimmed.starts_with('/') {
                match commands::parse(trimmed) {
                    Command::Lang { .. }
                    | Command::Detect { .. }
                    | Command::Morse { .. }
                    | Command::Decode { .. }
                    | Command::Encrypt { .. }
                    | Command::EncryptLang { .. }
                    | Command::Decrypt { .. }
                    | Command::Languages { .. }
                    | Command::Advance { .. }
                    | Command::OldEng { .. }
                    | Command::TrashTalk { .. }
                    | Command::DeathSay { .. }
                    | Command::Help => {
                        self.dbg(&format!("chat command from own player in {} chat: {}", m.channel.as_str(), trimmed));
                        self.on_user_input(trimmed);
                    }
                    _ => {
                        self.dbg("skipped own chat message starting with / (not a supported command)");
                    }
                }
            } else if let Some(spec) = if self.cfg.allow_chat_commands { commands::parse_sticky(trimmed) } else { None } {
                self.dbg(&format!("sticky toggle from own player in {} chat: {}", m.channel.as_str(), trimmed));
                self.handle_sticky_toggle(spec);
            } else if self.apply_sticky(trimmed) {
                self.dbg(&format!("sticky mode applied to own chat message in {} chat", m.channel.as_str()));
            } else {
                self.dbg("skipped message from own player");
            }
            return;
        }
        let channel_enabled = match m.channel {
            Channel::Public => self.cfg.translate_public,
            Channel::Team => self.cfg.translate_team,
            Channel::Party => self.cfg.translate_party,
        };
        if !channel_enabled {
            return;
        }

        // Duplicate-line guard (console.log re-reads after truncation, doubled log writes).
        let dedupe = Duration::from_millis(self.cfg.dedupe_window_ms.max(100));
        while let Some((_, _, t)) = self.recent_in.front() {
            if now.duration_since(*t) > dedupe {
                self.recent_in.pop_front();
            } else {
                break;
            }
        }
        if self.recent_in.iter().any(|(p, t, _)| p == &m.player && t == &m.text) {
            self.dbg("duplicate chat line skipped");
            return;
        }
        self.recent_in.push_back((m.player.clone(), m.text.clone(), now));

        // Shared-key encrypted messages (`ENC1.<base64url>`): decrypt before any language
        // detection or Morse handling so ciphertext is never translated or mangled.
        if let Some(tok) = crypto::extract_token(&m.text) {
            self.handle_encrypted(&m, tok.to_string());
            return;
        }

        // Incoming Morse code.
        if self.cfg.morse_auto {
            if let Some(decoded) = morse::looks_like_morse(&m.text) {
                self.handle_decoded_morse(&m, decoded);
                return;
            }
        }

        let target = lang::normalize_code(&self.cfg.target_lang);
        // Text typed with the Russian layout active while meaning English ("ghbdtn vbh" =
        // "привет мир"): whatlang cannot detect Latin gibberish at all, so map the keys back
        // to Cyrillic and detect that instead.
        let mut translate_text = m.text.clone();
        let mut det_opt = lang::detect(&m.text);
        if det_opt.is_none()
            && !layout::has_cyrillic(&m.text)
            && layout::has_ascii_letters(&m.text)
            && layout::looks_like_layout_typed_ru(&m.text)
        {
            let fixed = layout::en_to_ru(&m.text);
            if layout::has_cyrillic(&fixed) {
                if let Some(d) = lang::detect(&fixed) {
                    // Only trust the recovered Cyrillic when the detector is actually sure and
                    // the words are plausible Russian: Latin keyboard mash ("lmaoo", "scunt")
                    // also maps to Cyrillic letters ("дьфщщ", "ысгте") and would otherwise be
                    // "translated" as junk.
                    if d.reliable && d.confidence >= 0.65 && layout::looks_like_russian_words(&fixed) {
                        translate_text = fixed;
                        det_opt = Some(d);
                    }
                }
            }
        }
        let Some(mut det) = det_opt else {
            return;
        };
        // Mixed-language line ("hello my friend как дела"): the detector picks the majority
        // script (English), which would make it "already your language". Keep it and let the
        // translator handle the whole line; the foreign-script part gives the relay tag.
        let mut mixed = false;
        if det.code == target {
            match lang::mixed_foreign(&translate_text, &target) {
                Some(foreign) if foreign != target => {
                    det.code = foreign;
                    det.confidence = det.confidence.max(0.6);
                    det.reliable = true;
                    mixed = true;
                }
                _ => {
                    self.counters.english_skipped += 1;
                    return;
                }
            }
        }
        if !self.cfg.language_allowed(&det.code) {
            return;
        }
        if !self.cfg.auto_translate {
            return;
        }

        let id = self.alloc_id();
        let entry = HistoryEntry {
            id,
            ts: history::now_ts(),
            direction: "in".into(),
            player: m.player.clone(),
            channel: m.channel.as_str().into(),
            original: m.text.clone(),
            translated: None,
            src_lang: Some(det.code.clone()),
            tgt_lang: target.clone(),
            status: "translating".into(),
            provider: None,
            segments: Vec::new(),
            relay_channel: None,
            detail: None,
            confidence: Some(det.confidence),
        };
        self.upsert(entry);
        self.pending_jobs.insert(
            id,
            JobKind::Incoming {
                player: m.player.clone(),
                channel: m.channel,
                lang_code: det.code.clone(),
                mixed,
            },
        );
        if self.cfg.relay_enabled {
            if let Some(relay) = self.cfg.relay_channel() {
                self.enqueue_placeholder(id, relay, m.player.clone(), preview_of(&m.text, 60));
            }
        }
        self.send_job(id, &translate_text, "auto", &target);
        self.dbg(&format!("translating {} message from {} ({})", m.channel.as_str(), m.player, det.code));
    }

    /// Incoming `ENC1.<base64url>` chat line: decrypt with the shared key, keep the message
    /// in history and relay the plaintext to the relay channel when enabled.
    fn handle_encrypted(&mut self, m: &chat::ChatMessage, token: String) {
        let key = self.cfg.encryption_key();
        let id = self.alloc_id();
        let mut entry = HistoryEntry {
            id,
            ts: history::now_ts(),
            direction: "in".into(),
            player: m.player.clone(),
            channel: m.channel.as_str().into(),
            original: m.text.clone(),
            translated: None,
            src_lang: None,
            tgt_lang: "enc".into(),
            status: "decrypting".into(),
            provider: Some("encrypted".into()),
            segments: Vec::new(),
            relay_channel: None,
            detail: None,
            confidence: None,
        };
        let result = if key.is_empty() {
            Err("no encryption key set".to_string())
        } else {
            crypto::decrypt(&key, &token)
        };
        match result {
            Ok(text) => {
                entry.translated = Some(text.clone());
                entry.status = "decrypted".into();
                if self.cfg.encrypt_relay && self.cfg.relay_enabled {
                    if let Some(relay) = self.cfg.relay_channel() {
                        let prefix = format!("[ENC] {}", m.player);
                        let plan = segment::plan(&prefix, &text, &self.cfg.segment_config());
                        entry.segments = plan.segments.clone();
                        entry.relay_channel = Some(relay.as_str().into());
                        entry.status = "queued".into();
                        self.upsert(entry);
                        self.enqueue_placeholder(id, relay, m.player.clone(), preview_of(&text, 60));
                        if !self.attach_segments(id, relay, plan.segments, preview_of(&text, 60)) {
                            self.set_notice("Encrypted message decoded, but the queue was cleared before it could be relayed", true);
                        }
                        self.set_notice(format!("Decrypted {}: {}", m.player, preview_of(&text, 90)), false);
                        return;
                    }
                }
                self.upsert(entry);
                self.set_notice(format!("Decrypted {}: {}", m.player, preview_of(&text, 90)), false);
            }
            Err(e) => {
                entry.status = "failed".into();
                entry.detail = Some(format!("Encrypted message could not be decrypted ({e})"));
                self.upsert(entry);
                self.set_notice(format!("Encrypted message from {} could not be decrypted ({e})", m.player), true);
            }
        }
    }

    fn handle_decoded_morse(&mut self, m: &chat::ChatMessage, decoded: String) {
        let id = self.alloc_id();
        let mut entry = HistoryEntry {
            id,
            ts: history::now_ts(),
            direction: "in".into(),
            player: m.player.clone(),
            channel: m.channel.as_str().into(),
            original: m.text.clone(),
            translated: Some(decoded.clone()),
            src_lang: None,
            tgt_lang: "morse".into(),
            status: "decoded".into(),
            provider: Some("morse".into()),
            segments: Vec::new(),
            relay_channel: None,
            detail: None,
            confidence: None,
        };
        if self.cfg.morse_relay && self.cfg.relay_enabled {
            if let Some(relay) = self.cfg.relay_channel() {
                let prefix = format!("[MORSE DECODED] {}", m.player);
                let plan = segment::plan(&prefix, &decoded, &self.cfg.segment_config());
                entry.segments = plan.segments.clone();
                entry.relay_channel = Some(relay.as_str().into());
                entry.status = "queued".into();
                self.upsert(entry);
                self.enqueue_placeholder(id, relay, m.player.clone(), preview_of(&decoded, 60));
                if !self.attach_segments(id, relay, plan.segments, preview_of(&decoded, 60)) {
                    self.set_notice("Morse decoded, but the queue was cleared before it could be relayed", true);
                }
                self.set_notice(format!("Morse decoded: {}", preview_of(&decoded, 90)), false);
                return;
            }
        }
        self.upsert(entry);
        self.set_notice(format!("Morse decoded: {}", preview_of(&decoded, 90)), false);
    }

    fn send_job(&mut self, id: u64, text: &str, src: &str, tgt: &str) {
        let job = TranslateJob {
            id,
            text: text.to_string(),
            src: src.to_string(),
            tgt: tgt.to_string(),
            cfg: Arc::new(self.cfg.clone()),
        };
        if self.job_tx.send(job).is_err() {
            self.pending_jobs.remove(&id);
            if let Some(mut e) = self.history.get(id).cloned() {
                e.status = "failed".into();
                e.detail = Some("Translation worker is not running".into());
                self.upsert(e);
            }
        }
    }

    fn on_translated(&mut self, id: u64, result: Result<TranslateResult, String>) {
        let Some(kind) = self.pending_jobs.remove(&id) else {
            return;
        };
        let Some(entry) = self.history.get(id).cloned() else {
            return;
        };
        match (kind, result) {
            (JobKind::Incoming { player, lang_code, mixed, .. }, Ok(res)) => {
                let mut e = entry.clone();
                e.translated = Some(res.text.clone());
                e.provider = Some(res.provider.clone());
                let target_code = lang::normalize_code(&self.cfg.target_lang);
                let confident = entry.confidence.unwrap_or(1.0) >= 0.5;
                if let Some(det) = &res.detected_src {
                    let d = lang::normalize_code(det);
                    if !d.is_empty() && d != "auto" {
                        if d == target_code && !mixed {
                            // The translator itself says the text was already in the target
                            // language: drop it instead of relaying "en -> en" to party chat
                            // with a foreign tag. This applies whatever the offline detector
                            // claimed - short English lines are sometimes confidently
                            // mis-detected (e.g. "YES I DO" as Czech, conf 0.63) and the
                            // translator is the authority on the real source language.
                            e.src_lang = Some(d);
                            e.status = "skipped".into();
                            e.detail = Some(format!(
                                "Translator detected {} - already your language, not relayed",
                                lang::language_name(&target_code)
                            ));
                            self.counters.english_skipped += 1;
                            self.upsert(e);
                            if let Some(pos) = self.groups.iter().position(|g| g.entry_id == id && g.awaiting) {
                                self.groups.remove(pos);
                            }
                            self.set_notice(
                                format!("Ignored {}: already {}", player, lang::language_name(&target_code)),
                                false,
                            );
                            self.dbg(&format!("dropped entry {id}: translator says the source is the target language"));
                            return;
                        }
                        if !confident {
                            e.src_lang = Some(d);
                        }
                    }
                }
                // A "translation" that is identical to the source means the provider could not
                // really translate it (profanity filter, already the same wording, ...): never
                // relay the untranslated text back with a [XX] tag.
                let src_fp = normalize_fp(&entry.original);
                let out_fp = normalize_fp(&res.text);
                if !out_fp.is_empty() && out_fp == src_fp {
                    e.status = "skipped".into();
                    e.detail = Some("Translator returned the text unchanged - not relayed".into());
                    self.upsert(e);
                    if let Some(pos) = self.groups.iter().position(|g| g.entry_id == id && g.awaiting) {
                        self.groups.remove(pos);
                    }
                    self.set_notice(
                        format!("Not relayed {}: translation came back unchanged ({})", player, preview_of(&res.text, 60)),
                        false,
                    );
                    self.dbg(&format!("dropped entry {id}: translation identical to the original text"));
                    return;
                }
                self.counters.translated += 1;
                self.set_provider_used(res.provider.clone());
                let tag_code = e.src_lang.clone().unwrap_or(lang_code);
                let mut relay_plan: Option<(Channel, Vec<String>, String)> = None;
                if self.cfg.relay_enabled {
                    if let Some(relay) = self.cfg.relay_channel() {
                        let prefix = format!("[{}] {}", lang::relay_tag(&tag_code), player);
                        let plan = segment::plan(&prefix, &res.text, &self.cfg.segment_config());
                        e.segments = plan.segments.clone();
                        e.relay_channel = Some(relay.as_str().into());
                        e.status = "queued".into();
                        relay_plan = Some((relay, plan.segments, plan.prefix_used));
                    } else {
                        e.status = "translated".into();
                        e.detail = Some("Relay destination is not set - shown only".into());
                    }
                } else {
                    e.status = "translated".into();
                    e.detail = Some("Relay is disabled - shown only".into());
                }
                self.upsert(e.clone());
                if let Some((relay, segs, prefix_used)) = relay_plan {
                    if !self.attach_segments(id, relay, segs, preview_of(&res.text, 60)) {
                        // Queue was cleared or expired while translating; keep it as display-only.
                        if let Some(mut cur) = self.history.get(id).cloned() {
                            cur.status = "translated".into();
                            cur.detail = Some("Queue was cleared before the translation finished - shown only".into());
                            self.upsert(cur);
                        }
                    }
                    let note = format!(
                        "{} {}: {}",
                        prefix_used,
                        if entry.confidence.unwrap_or(1.0) < 0.5 { "(low confidence) " } else { "" },
                        preview_of(&res.text, 80)
                    );
                    self.set_notice(note.replace("  ", " "), false);
                }
            }
            (JobKind::Incoming { .. }, Err(err)) => {
                let mut e = entry;
                e.status = "failed".into();
                e.detail = Some(err.clone());
                self.counters.failed += 1;
                self.upsert(e);
                if let Some(pos) = self.groups.iter().position(|g| g.entry_id == id && g.awaiting) {
                    self.groups.remove(pos);
                }
                self.set_notice(format!("Translation failed: {err}"), true);
            }
            (JobKind::Outgoing { lang: _lang }, Ok(res)) => {
                let mut e = entry.clone();
                e.translated = Some(res.text.clone());
                e.provider = Some(res.provider.clone());
                if let Some(det) = &res.detected_src {
                    let d = lang::normalize_code(det);
                    if !d.is_empty() && d != "auto" {
                        e.src_lang = Some(d);
                    }
                }
                self.counters.translated += 1;
                self.set_provider_used(res.provider.clone());
                let ch = Channel::from_str(&e.channel).unwrap_or_else(|| self.cfg.out_channel());
                let plan = segment::plan("", &res.text, &self.outgoing_segments());
                e.segments = plan.segments.clone();
                e.channel = ch.as_str().into();
                e.relay_channel = Some(ch.as_str().into());
                e.status = "queued".into();
                self.upsert(e);
                if !self.attach_segments(id, ch, plan.segments, preview_of(&res.text, 60)) {
                    if let Some(mut cur) = self.history.get(id).cloned() {
                        cur.status = "translated".into();
                        cur.detail = Some("Queue was cleared before the translation finished - shown only".into());
                        self.upsert(cur);
                    }
                }
                self.set_notice(format!("→ {}: {}", ch.label(), preview_of(&res.text, 90)), false);
            }
            (JobKind::Outgoing { .. }, Err(err)) => {
                let mut e = entry;
                e.status = "failed".into();
                e.detail = Some(err.clone());
                self.counters.failed += 1;
                self.upsert(e);
                if let Some(pos) = self.groups.iter().position(|g| g.entry_id == id && g.awaiting) {
                    self.groups.remove(pos);
                }
                self.set_notice(format!("Translation failed: {err}"), true);
            }
            (JobKind::EncryptAfterTranslate { channel }, Ok(res)) => {
                let mut e = entry.clone();
                e.translated = Some(res.text.clone());
                e.provider = Some(res.provider.clone());
                if let Some(det) = &res.detected_src {
                    let d = lang::normalize_code(det);
                    if !d.is_empty() && d != "auto" {
                        e.src_lang = Some(d);
                    }
                }
                self.counters.translated += 1;
                self.set_provider_used(res.provider.clone());
                let ch = channel
                    .as_deref()
                    .and_then(Channel::from_str)
                    .unwrap_or_else(|| self.cfg.out_channel());
                e.channel = ch.as_str().into();
                e.status = "translated".into();
                e.detail = Some(format!("translated -> {} - encrypted token sent separately", ch.label()));
                self.upsert(e);
                self.send_encrypted(&res.text, ch);
            }
            (JobKind::EncryptAfterTranslate { .. }, Err(err)) => {
                let mut e = entry;
                e.status = "failed".into();
                e.detail = Some(err.clone());
                self.counters.failed += 1;
                self.upsert(e);
                self.set_notice(format!("Translation failed: {err}"), true);
            }
        }
    }

    /// Encrypts `msg` with the shared key and queues the ENC1 token message(s) on `ch`.
    /// A message whose token would not fit one TF2 chat line is split into several tokens.
    fn send_encrypted(&mut self, msg: &str, ch: Channel) {
        let key = self.cfg.encryption_key();
        if key.is_empty() {
            self.set_notice("No encryption key set - open the Encryption page and generate or enter one first", true);
            return;
        }
        let budget = self
            .cfg
            .max_chars
            .min(self.cfg.max_bytes)
            .saturating_sub(self.cfg.safety_margin)
            .max(32);
        // A message whose token wouldn't fit one TF2 chat line is split into several ENC1 token
        // messages: every token fits and decrypts on its own, and the other app relays each
        // decrypted chunk to party chat.
        let chunks = crypto::split_for_tokens(msg, budget);
        let mut tokens: Vec<String> = Vec::with_capacity(chunks.len());
        for chunk in &chunks {
            match crypto::encrypt(&key, chunk) {
                Ok(t) => tokens.push(t),
                Err(e) => {
                    self.set_notice(format!("Encryption failed: {e}"), true);
                    return;
                }
            }
        }
        let multi = tokens.len() > 1;
        let first = tokens.first().cloned().unwrap_or_default();
        let id = self.alloc_id();
        let entry = HistoryEntry {
            id,
            ts: history::now_ts(),
            direction: "out".into(),
            player: "You".into(),
            channel: ch.as_str().into(),
            original: msg.to_string(),
            translated: Some(tokens.join(" ")),
            src_lang: None,
            tgt_lang: "enc".into(),
            status: "queued".into(),
            provider: Some("encrypted".into()),
            segments: tokens.clone(),
            relay_channel: Some(ch.as_str().into()),
            detail: if multi {
                Some(format!("{} encrypted messages (long message split)", tokens.len()))
            } else {
                None
            },
            confidence: None,
        };
        self.upsert(entry);
        self.enqueue_placeholder(id, ch, "You".into(), preview_of(&first, 60));
        self.attach_segments(id, ch, tokens.clone(), preview_of(&first, 60));
        if multi {
            self.set_notice(
                format!(
                    "Encrypted -> {} as {} messages (too long for one TF2 chat line)",
                    ch.label(),
                    tokens.len()
                ),
                false,
            );
        } else {
            self.set_notice(format!("Encrypted -> {}: {}", ch.label(), preview_of(&first, 76)), false);
        }
    }

    // ---- outgoing commands -------------------------------------------------------------

    fn on_user_input(&mut self, raw: &str) {
        if let Some(spec) = commands::parse_sticky(raw) {
            self.handle_sticky_toggle(spec);
            return;
        }
        match commands::parse(raw) {
            Command::Empty => {}
            Command::Lang { code, text, channel } => {
                if text.trim().is_empty() {
                    self.set_notice(format!("/{code} needs a message, e.g. /{code} Hello, how are you?"), true);
                    return;
                }
                let ch = channel
                    .as_deref()
                    .and_then(Channel::from_str)
                    .unwrap_or_else(|| self.cfg.out_channel());
                self.start_outgoing(&text, &code, ch);
            }
            Command::Detect { text } => {
                if text.trim().is_empty() {
                    self.set_notice("/detect needs some text", true);
                    return;
                }
                match lang::detect(&text) {
                    Some(d) => {
                        self.chat_confirm(&format!("Detected: {} ({})", d.name, d.code), None);
                        self.set_notice(
                            format!(
                                "Detected: {} ({}) - {:.0}% confidence{}",
                                d.name,
                                d.code,
                                d.confidence * 100.0,
                                if d.reliable { "" } else { " (uncertain)" }
                            ),
                            false,
                        );
                    }
                    None => {
                        self.chat_confirm("No Language Detected", None);
                        self.set_notice("No language detected (no letters found)", true);
                    }
                }
            }
            Command::Morse { text, channel } => match morse::encode(&text) {
                Ok(code) => {
                    let id = self.alloc_id();
                    let ch = channel
                        .as_deref()
                        .and_then(Channel::from_str)
                        .unwrap_or_else(|| self.cfg.out_channel());
                    let plan = segment::plan("", &code, &self.outgoing_segments());
                    let entry = HistoryEntry {
                        id,
                        ts: history::now_ts(),
                        direction: "out".into(),
                        player: "You".into(),
                        channel: ch.as_str().into(),
                        original: text.clone(),
                        translated: Some(code.clone()),
                        src_lang: None,
                        tgt_lang: "morse".into(),
                        status: "queued".into(),
                        provider: Some("morse".into()),
                        segments: plan.segments.clone(),
                        relay_channel: Some(ch.as_str().into()),
                        detail: None,
                        confidence: None,
                    };
                    self.upsert(entry);
                    self.enqueue_placeholder(id, ch, "You".into(), preview_of(&code, 60));
                    self.attach_segments(id, ch, plan.segments, preview_of(&code, 60));
                    self.set_notice(format!("Morse → {}: {}", ch.label(), preview_of(&code, 80)), false);
                }
                Err(e) => self.set_notice(e, true),
            },
            Command::Advance { text, channel } => {
                if text.trim().is_empty() {
                    self.set_notice("/advance needs a message, e.g. /advance hello everyone", true);
                    return;
                }
                let ch = channel
                    .as_deref()
                    .and_then(Channel::from_str)
                    .unwrap_or_else(|| self.cfg.out_channel());
                let out_text = crate::advance::rewrite(&text);
                let id = self.alloc_id();
                self.prio_entries.insert(id);
                let plan = segment::plan("", &out_text, &self.outgoing_segments());
                let entry = HistoryEntry {
                    id,
                    ts: history::now_ts(),
                    direction: "out".into(),
                    player: "You".into(),
                    channel: ch.as_str().into(),
                    original: text.clone(),
                    translated: Some(out_text.clone()),
                    src_lang: None,
                    tgt_lang: "advance".into(),
                    status: "queued".into(),
                    provider: Some("advance".into()),
                    segments: plan.segments.clone(),
                    relay_channel: Some(ch.as_str().into()),
                    detail: None,
                    confidence: None,
                };
                self.upsert(entry);
                self.enqueue_placeholder(id, ch, "You".into(), preview_of(&out_text, 60));
                self.attach_segments(id, ch, plan.segments, preview_of(&out_text, 60));
                self.set_notice(format!("Advanced → {}: {}", ch.label(), preview_of(&out_text, 80)), false);
            }
            Command::OldEng { text, channel } => {
                if text.trim().is_empty() {
                    self.set_notice("/oldeng needs a message, e.g. /oldeng hello friend", true);
                    return;
                }
                let ch = channel
                    .as_deref()
                    .and_then(Channel::from_str)
                    .unwrap_or_else(|| self.cfg.out_channel());
                let out_text = crate::oldeng::rewrite(&text);
                let id = self.alloc_id();
                self.prio_entries.insert(id);
                let plan = segment::plan("", &out_text, &self.outgoing_segments());
                let entry = HistoryEntry {
                    id,
                    ts: history::now_ts(),
                    direction: "out".into(),
                    player: "You".into(),
                    channel: ch.as_str().into(),
                    original: text.clone(),
                    translated: Some(out_text.clone()),
                    src_lang: None,
                    tgt_lang: "oldeng".into(),
                    status: "queued".into(),
                    provider: Some("oldeng".into()),
                    segments: plan.segments.clone(),
                    relay_channel: Some(ch.as_str().into()),
                    detail: None,
                    confidence: None,
                };
                self.upsert(entry);
                self.enqueue_placeholder(id, ch, "You".into(), preview_of(&out_text, 60));
                self.attach_segments(id, ch, plan.segments, preview_of(&out_text, 60));
                self.set_notice(format!("Medieval → {}: {}", ch.label(), preview_of(&out_text, 80)), false);
            }
            Command::TrashTalk { on, channel } => {
                let now_on = on.unwrap_or(!self.cfg.trash_talk);
                self.set_trashtalk(now_on, channel);
            }
            Command::DeathSay { on, channel } => {
                let now_on = on.unwrap_or(!self.cfg.death_say);
                self.set_death_say(now_on, channel);
            }
            Command::Decode { text } => match morse::decode(&text) {
                Ok(decoded) => {
                    self.chat_confirm(&format!("Decoded: {}", preview_of(&decoded, 80)), None);
                    self.set_notice(format!("Decoded: {decoded}"), false);
                }
                Err(e) => self.set_notice(e, true),
            },
            Command::Encrypt { text, channel } => {
                let msg = text.trim();
                if msg.is_empty() {
                    self.set_notice("/encrypt needs a message, e.g. /encrypt meet at spawn", true);
                    return;
                }
                let ch = channel
                    .as_deref()
                    .and_then(Channel::from_str)
                    .unwrap_or_else(|| self.cfg.out_channel());
                self.send_encrypted(msg, ch);
            }
            Command::EncryptLang { code, text, channel } => {
                let msg = text.trim();
                if msg.is_empty() {
                    self.set_notice(format!("/encrypt-{code} needs a message, e.g. /encrypt-{code} hello"), true);
                    return;
                }
                if self.cfg.encryption_key().is_empty() {
                    self.set_notice("No encryption key set - open the Encryption page and generate or enter one first", true);
                    return;
                }
                let id = self.alloc_id();
                let entry = HistoryEntry {
                    id,
                    ts: history::now_ts(),
                    direction: "out".into(),
                    player: "You".into(),
                    channel: "enc".into(),
                    original: msg.to_string(),
                    translated: None,
                    src_lang: None,
                    tgt_lang: code.clone(),
                    status: "translating".into(),
                    provider: None,
                    segments: Vec::new(),
                    relay_channel: None,
                    detail: Some(format!("/encrypt-{code}: translating, then encrypting the result")),
                    confidence: None,
                };
                self.upsert(entry);
                self.pending_jobs.insert(id, JobKind::EncryptAfterTranslate { channel });
                self.send_job(id, msg, "auto", &code);
                self.dbg(&format!("encrypt-{code}: translating message for encryption"));
            }
            Command::Decrypt { text, channel } => {
                let key = self.cfg.encryption_key();
                if key.is_empty() {
                    self.set_notice("No encryption key set - open the Encryption page and enter the shared key first", true);
                } else {
                    match crypto::decrypt(&key, &text) {
                        Ok(plain) => {
                            // Post the decrypted text to party chat (default; the -team / -public
                            // suffixes override) as "[DEC] <text>" so the result is visible
                            // in-game, and show it as a feed entry.
                            let ch = channel
                                .as_deref()
                                .and_then(Channel::from_str)
                                .unwrap_or(Channel::Party);
                            let msg = format!("[DEC] {plain}");
                            let id = self.alloc_id();
                            let plan = segment::plan("", &msg, &self.outgoing_segments());
                            let entry = HistoryEntry {
                                id,
                                ts: history::now_ts(),
                                direction: "out".into(),
                                player: "You".into(),
                                channel: ch.as_str().into(),
                                original: text.clone(),
                                translated: Some(msg.clone()),
                                src_lang: None,
                                tgt_lang: "enc".into(),
                                status: "queued".into(),
                                provider: Some("encrypted".into()),
                                segments: plan.segments.clone(),
                                relay_channel: Some(ch.as_str().into()),
                                detail: Some("Decrypted locally and posted to chat".into()),
                                confidence: None,
                            };
                            self.upsert(entry);
                            self.enqueue_placeholder(id, ch, "You".into(), preview_of(&msg, 60));
                            self.attach_segments(id, ch, plan.segments, preview_of(&msg, 60));
                            self.set_notice(format!("Decrypted -> {}: {}", ch.label(), preview_of(&msg, 80)), false);
                        }
                        Err(e) => self.set_notice(format!("Decrypt failed: {e}"), true),
                    }
                }
            }
            Command::Languages { channel } => {
                let list: Vec<String> = lang::LANGUAGES.iter().map(|l| format!("{} {}", l.code, l.name)).collect();
                self.set_notice(format!("Languages: {}", list.join(", ")), false);
                // Also post the compact code list to chat so `/languages` visibly answers - in
                // party chat by default (private); -team / -public suffixes override.
                let codes: Vec<&str> = lang::LANGUAGES.iter().map(|l| l.code).collect();
                // 40 two-letter codes joined by spaces = 119 chars; the segment budget is
                // 127 minus the safety margin (4) = 123, so the list fits one TF2 chat line.
                let text = codes.join(" ");
                let ch = channel
                    .as_deref()
                    .and_then(Channel::from_str)
                    .unwrap_or(Channel::Party);
                self.send_plain_message(&text, ch);
            }
            Command::Help => {
                self.chat_confirm("Help: see the Commands page in the app", None);
                self.set_notice(commands::help_text(), false);
            }
            Command::Unknown { name } => {
                self.set_notice(
                    format!("Unknown command /{name} - only supported commands are executed; type /help for the list"),
                    true,
                );
            }
            Command::Plain { text } => {
                if self.apply_sticky(&text) {
                    return;
                }
                let ch = self.cfg.out_channel();
                self.send_plain_message(&text, ch);
            }
        }
    }

    /// Sends `text` as typed (no translation) to `ch`.
    fn send_plain_message(&mut self, text: &str, ch: Channel) {
        let text = text.to_string();
        let id = self.alloc_id();
        self.prio_entries.insert(id);
        let plan = segment::plan("", &text, &self.outgoing_segments());
        let entry = HistoryEntry {
            id,
            ts: history::now_ts(),
            direction: "out".into(),
            player: "You".into(),
            channel: ch.as_str().into(),
            original: text.clone(),
            translated: None,
            src_lang: None,
            tgt_lang: String::new(),
            status: "queued".into(),
            provider: Some("none".into()),
            segments: plan.segments.clone(),
            relay_channel: Some(ch.as_str().into()),
            detail: Some("Sent as typed (no slash command)".into()),
            confidence: None,
        };
        self.upsert(entry);
        self.enqueue_placeholder(id, ch, "You".into(), preview_of(&text, 60));
        self.attach_segments(id, ch, plan.segments, preview_of(&text, 60));
        self.set_notice(format!("→ {}: {}", ch.label(), preview_of(&text, 80)), false);
    }

    // ---- sticky mode -------------------------------------------------------------------

    fn sticky_label(&self) -> String {
        match &self.sticky {
            None => String::new(),
            Some(spec) => {
                let ch = spec
                    .channel
                    .clone()
                    .unwrap_or_else(|| self.cfg.out_channel().as_str().to_string());
                format!("+{} → {}", spec.kind.token(), ch)
            }
        }
    }

    /// In-chat confirmation for turning a sticky mode on, e.g. `[Auto Translating To Russian]`.
    fn sticky_on_text(kind: &commands::StickyKind, _target_lang: &str) -> String {
        match kind {
            commands::StickyKind::Lang(c) => {
                let name = lang::lookup(c)
                    .map(|l| {
                        let s = l.name.to_string();
                        let mut it = s.chars();
                        match it.next() {
                            Some(f) => f.to_uppercase().collect::<String>() + it.as_str(),
                            None => String::new(),
                        }
                    })
                    .unwrap_or_else(|| c.to_uppercase());
                format!("Auto Translating To {name}")
            }
            commands::StickyKind::Morse => "Auto Morse On".to_string(),
            commands::StickyKind::Encrypt => "Auto Encrypt On".to_string(),
            commands::StickyKind::Advance => "Auto Advance On".to_string(),
            commands::StickyKind::OldEng => "Auto Medieval English On".to_string(),
        }
    }

    /// In-chat confirmation for turning a sticky mode off, e.g. `[Auto Translating Off]`.
    fn sticky_off_text(kind: &commands::StickyKind) -> String {
        match kind {
            commands::StickyKind::Lang(_) => "Auto Translating Off".to_string(),
            commands::StickyKind::Morse => "Auto Morse Off".to_string(),
            commands::StickyKind::Encrypt => "Auto Encrypt Off".to_string(),
            commands::StickyKind::Advance => "Auto Advance Off".to_string(),
            commands::StickyKind::OldEng => "Auto Medieval English Off".to_string(),
        }
    }

    /// Posts a short bracketed confirmation line to chat so command results are visible in-game:
    /// party chat by default (private), or the `-team` / `-public` channel suffix of the command.
    fn chat_confirm(&mut self, text: &str, channel: Option<&str>) {
        let ch = channel.and_then(Channel::from_str).unwrap_or(Channel::Party);
        let line = format!("[{text}]");
        self.send_plain_message(&line, ch);
    }

    fn handle_sticky_toggle(&mut self, spec: commands::StickySpec) {
        if spec.on {
            let ch = spec
                .channel
                .clone()
                .unwrap_or_else(|| self.cfg.out_channel().as_str().to_string());
            let what = match &spec.kind {
                commands::StickyKind::Lang(c) => lang::lookup(c)
                    .map(|l| format!("{} ({})", l.name, c.to_uppercase()))
                    .unwrap_or_else(|| c.to_uppercase()),
                commands::StickyKind::Morse => "Morse code".to_string(),
                commands::StickyKind::Encrypt => "an encrypted ENC1 token".to_string(),
                commands::StickyKind::Advance => "absurdly advanced wording".to_string(),
                commands::StickyKind::OldEng => "medieval English".to_string(),
            };
            let suffix = spec.channel.as_deref().map(|c| format!("-{c}")).unwrap_or_default();
            let stop = format!("-{}{}", spec.kind.token(), suffix);
            let confirm_ch = spec.channel.clone();
            let confirm = Self::sticky_on_text(&spec.kind, &self.cfg.target_lang);
            let token = spec.kind.token().to_string();
            self.sticky = Some(spec);
            self.set_notice(
                format!("+{token}{suffix} ON - every message you type is sent to {ch} as {what}. Type {stop} to stop."),
                false,
            );
            self.dbg(&format!("sticky confirm: [{}]", confirm));
            self.chat_confirm(&confirm, confirm_ch.as_deref());
        } else {
            match self.sticky.take() {
                Some(prev) => {
                    let suffix = prev.channel.as_deref().map(|c| format!("-{c}")).unwrap_or_default();
                    let confirm = Self::sticky_off_text(&prev.kind);
                    let confirm_ch = spec.channel.clone().or_else(|| prev.channel.clone());
                    self.set_notice(format!("Sticky +{}{suffix} OFF", prev.kind.token()), false);
                    self.dbg(&format!("sticky confirm: [{}]", confirm));
                    self.chat_confirm(&confirm, confirm_ch.as_deref());
                }
                None => {
                    self.set_notice("Sticky mode was not active", false);
                    self.chat_confirm("Auto Mode Already Off", spec.channel.as_deref());
                }
            }
        }
    }

    /// Turns auto trash talk on/off (and optionally switches its channel).
    fn set_trashtalk(&mut self, on: bool, channel: Option<String>) {
        self.cfg.trash_talk = on;
        let confirm_ch = channel.clone();
        if let Some(c) = channel {
            if let Some(ch) = Channel::from_str(&c) {
                self.cfg.trash_talk_channel = ch.as_str().to_string();
            }
        }
        let ch = Channel::from_str(&self.cfg.trash_talk_channel).unwrap_or(Channel::Public);
        if on {
            self.set_notice(
                format!("Trash talk ON - after every kill you get, a short line is sent to {}. Type /trashtalk off to stop.", ch.label()),
                false,
            );
        } else {
            self.set_notice("Trash talk OFF", false);
        }
        self.dbg(&format!("trash talk {} -> {}", if on { "ON" } else { "OFF" }, ch.as_str()));
        self.chat_confirm(if on { "Auto Trash Talk On" } else { "Auto Trash Talk Off" }, confirm_ch.as_deref());
    }

    /// Flushes the pending trash-talk burst quickly: ~0.9 s after the last kill (or at once
    /// when the burst hits a group threshold). 4+ kills in the burst -> one group line naming
    /// the victims; 3+ kills where at least one was a crit / one-shot -> a crit group line;
    /// otherwise one line per kill. Messages go into the normal send queue, so a chat rate
    /// limit only delays them (the queue retries every tick until the limiter allows it).
    fn flush_trash_burst(&mut self, now: Instant, force: bool) {
        if self.trash_burst.is_empty() {
            return;
        }
        if !force && now.duration_since(self.trash_burst_last) < Duration::from_millis(900) {
            return;
        }
        let kills = std::mem::take(&mut self.trash_burst);
        let n = kills.len();
        let crit_like = kills.iter().any(|k| k.crit_like);
        let ch = Channel::from_str(&self.cfg.trash_talk_channel).unwrap_or(Channel::Public);
        let custom: Vec<String> = self
            .cfg
            .trash_talk_custom
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        if custom.is_empty() && (n >= 4 || (n >= 3 && crit_like)) {
            let seq = self.trash_talk_seq;
            self.trash_talk_seq = seq.wrapping_add(1);
            let victims: Vec<&str> = kills.iter().map(|k| k.victim.as_str()).collect();
            let msg = crate::trashtalk::burst_line(&victims, crit_like, seq);
            self.dbg(&format!(
                "killfeed: burst of {n} kills (crit/one-shot={crit_like}) -> group trash talk: {msg}"
            ));
            self.send_plain_message(&msg, ch);
        } else {
            for k in kills {
                let seq = self.trash_talk_seq;
                self.trash_talk_seq = seq.wrapping_add(1);
                let style = crate::trashtalk::KillStyle {
                    weapon: &k.weapon,
                    class: k.class,
                    crit: k.crit,
                    headshot: k.headshot,
                };
                let msg = crate::trashtalk::line_for(&k.victim, style, seq, &custom);
                self.dbg(&format!(
                    "killfeed: you killed {} ({}) -> trash talk: {}",
                    k.victim,
                    k.class.unwrap_or("generic"),
                    msg
                ));
                self.send_plain_message(&msg, ch);
            }
        }
    }

    /// Turns auto death excuses on/off (and optionally switches its channel).
    fn set_death_say(&mut self, on: bool, channel: Option<String>) {
        self.cfg.death_say = on;
        let confirm_ch = channel.clone();
        if let Some(c) = channel {
            if let Some(ch) = Channel::from_str(&c) {
                self.cfg.death_say_channel = ch.as_str().to_string();
            }
        }
        let ch = Channel::from_str(&self.cfg.death_say_channel).unwrap_or(Channel::Public);
        if on {
            self.set_notice(
                format!("Death excuses ON - when the killfeed shows you died, a line is sent to {}. Type /deathsay off to stop.", ch.label()),
                false,
            );
        } else {
            self.set_notice("Death excuses OFF", false);
        }
        self.dbg(&format!("death say {} -> {}", if on { "ON" } else { "OFF" }, ch.as_str()));
        self.chat_confirm(if on { "Auto Death Excuses On" } else { "Auto Death Excuses Off" }, confirm_ch.as_deref());
    }

    /// Killfeed handler: own kills -> trash talk (when enabled); own deaths -> death excuses
    /// (when enabled). Both are read from the same console.log killfeed lines.
    fn on_killfeed(&mut self, line: &str) {
        if (!self.cfg.trash_talk && !self.cfg.death_say) || self.own_name.trim().is_empty() {
            return;
        }
        let Some(k) = crate::trashtalk::parse_kill(line) else {
            return;
        };
        let own_kill = same_player_name(&k.killer, &self.own_name);
        let own_death = same_player_name(&k.victim, &self.own_name);
        if own_kill && !own_death && self.cfg.trash_talk {
            let class = crate::trashtalk::weapon_class(&k.weapon);
            let crit_like = k.crit || k.headshot || crate::trashtalk::is_one_shot(&k.weapon);
            let headshot = (k.crit || k.headshot) && crate::trashtalk::is_headshot_weapon(&k.weapon);
            self.trash_burst.push(PendingKill {
                victim: k.victim.clone(),
                weapon: k.weapon.clone(),
                class,
                crit: k.crit,
                crit_like,
                headshot,
            });
            self.trash_burst_last = Instant::now();
            self.dbg(&format!(
                "killfeed: you killed {} with {} ({}) crit={} crit_like={} headshot={} burst={}",
                k.victim,
                k.weapon,
                class.unwrap_or("generic"),
                k.crit,
                crit_like,
                headshot,
                self.trash_burst.len()
            ));
            // Group thresholds post immediately (no extra wait): 4+ kills in the burst, or
            // 3+ kills with a crit / one-shot in the mix. Otherwise the burst flushes 0.9 s
            // after the last kill (see flush_trash_burst).
            let crit_any = self.trash_burst.iter().any(|k| k.crit_like);
            if self.trash_burst.len() >= 4 || (self.trash_burst.len() >= 3 && crit_any) {
                self.flush_trash_burst(Instant::now(), true);
            }
            return;
        }
        if own_death && !own_kill && self.cfg.death_say {
            if self.death_say_last.elapsed() < Duration::from_millis(2500) {
                return;
            }
            self.death_say_last = Instant::now();
            let seq = self.death_say_seq;
            self.death_say_seq = seq.wrapping_add(1);
            let custom: Vec<String> = self
                .cfg
                .death_say_custom
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
            let msg = crate::deathsay::line_for(&k.killer, &k.weapon, seq, &custom);
            let ch = Channel::from_str(&self.cfg.death_say_channel).unwrap_or(Channel::Public);
            self.dbg(&format!(
                "killfeed: you died to {} with {} -> death excuse: {}",
                k.killer, k.weapon, msg
            ));
            self.send_plain_message(&msg, ch);
        }
    }

    /// Sends `text` through the active sticky mode (if any). Returns true when handled.
    fn apply_sticky(&mut self, text: &str) -> bool {
        let Some(spec) = self.sticky.clone() else {
            return false;
        };
        let msg = text.trim();
        if msg.is_empty() {
            return false;
        }
        let suffix = spec.channel.as_deref().map(|c| format!("-{c}")).unwrap_or_default();
        let line = match &spec.kind {
            commands::StickyKind::Lang(code) => format!("/{code}{suffix} {msg}"),
            commands::StickyKind::Morse => format!("/morse{suffix} {msg}"),
            commands::StickyKind::Encrypt => format!("/encrypt{suffix} {msg}"),
            commands::StickyKind::Advance => format!("/advance{suffix} {msg}"),
            commands::StickyKind::OldEng => format!("/oldeng{suffix} {msg}"),
        };
        self.dbg(&format!("sticky mode: {line}"));
        self.on_user_input(&line);
        true
    }

    /// Outgoing messages (things the user sends via /commands or the feed box) are split
    /// without `(1/2)` counters - the numbering is only for relayed incoming messages in
    /// party chat. (User preference: no "(1/2)" prefixes in public/team chat.)
    fn outgoing_segments(&self) -> segment::SegmentConfig {
        let mut sc = self.cfg.segment_config();
        sc.numbering = false;
        sc
    }

    fn start_outgoing(&mut self, text: &str, target_lang: &str, ch: Channel) {
        let id = self.alloc_id();
        self.prio_entries.insert(id);
        let entry = HistoryEntry {
            id,
            ts: history::now_ts(),
            direction: "out".into(),
            player: "You".into(),
            channel: ch.as_str().into(),
            original: text.to_string(),
            translated: None,
            src_lang: None,
            tgt_lang: lang::normalize_code(target_lang),
            status: "translating".into(),
            provider: None,
            segments: Vec::new(),
            relay_channel: Some(ch.as_str().into()),
            detail: None,
            confidence: None,
        };
        self.upsert(entry);
        self.pending_jobs.insert(id, JobKind::Outgoing { lang: lang::normalize_code(target_lang) });
        self.enqueue_placeholder(id, ch, "You".into(), preview_of(text, 60));
        self.send_job(id, text, "auto", &lang::normalize_code(target_lang));
        self.set_notice(format!("Translating to {}…", lang::language_name(target_lang)), false);
    }

    fn retry_entry(&mut self, id: u64) {
        let Some(entry) = self.history.get(id).cloned() else {
            return;
        };
        if entry.direction == "in" {
            let Some(src) = entry.src_lang.clone() else {
                self.set_notice("Nothing to retry: no detected language", true);
                return;
            };
            let ch = Channel::from_str(&entry.channel).unwrap_or(Channel::Public);
            let mut e = entry.clone();
            e.status = "translating".into();
            e.detail = None;
            e.translated = None;
            e.segments.clear();
            self.upsert(e);
            self.pending_jobs.insert(
                id,
                JobKind::Incoming { player: entry.player.clone(), channel: ch, lang_code: src, mixed: false },
            );
            if self.cfg.relay_enabled {
                if let Some(relay) = self.cfg.relay_channel() {
                    self.enqueue_placeholder(id, relay, entry.player.clone(), preview_of(&entry.original, 60));
                }
            }
            let tgt = self.cfg.target_lang.clone();
            self.send_job(id, &entry.original, "auto", &tgt);
            self.set_notice("Retrying translation…", false);
        } else if entry.tgt_lang == "morse" || entry.provider.as_deref() == Some("none") {
            self.set_notice("This entry cannot be re-translated; use Retry for queued messages", true);
        } else {
            let mut e = entry.clone();
            e.status = "translating".into();
            e.detail = None;
            e.translated = None;
            e.segments.clear();
            self.upsert(e);
            self.pending_jobs.insert(id, JobKind::Outgoing { lang: entry.tgt_lang.clone() });
            let ch = Channel::from_str(&entry.channel).unwrap_or_else(|| self.cfg.out_channel());
            self.enqueue_placeholder(id, ch, "You".into(), preview_of(&entry.original, 60));
            self.send_job(id, &entry.original, "auto", &entry.tgt_lang);
            self.set_notice("Retrying translation…", false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_own_names_are_rejected() {
        assert!(is_placeholder_own_name("unnamed"));
        assert!(is_placeholder_own_name("Unnamed"));
        assert!(is_placeholder_own_name("Player"));
        assert!(is_placeholder_own_name(""));
        assert!(is_placeholder_own_name("x"));
        assert!(!is_placeholder_own_name("TestPlayer"));
        assert!(!is_placeholder_own_name("some guy"));
    }

    #[test]
    fn casual_first_mirrors_source_letter_case() {
        // lowercase original -> capitalized translation loses its capital
        assert_eq!(casual_first("Yes you have to do that".into(), "oui tu dois faire ca"), "yes you have to do that");
        // leading punctuation in the original is skipped to find the first letter
        assert_eq!(casual_first("Hello there".into(), "...bonjour toi"), "hello there");
        // capitalized original keeps the translation's capital
        assert_eq!(casual_first("Bonjour".into(), "Hello"), "Bonjour");
        assert_eq!(casual_first("Привет".into(), "Привет"), "Привет");
        // Cyrillic lowercase original lowercases the Cyrillic capital
        assert_eq!(casual_first("Привет, как дела".into(), "привет, как дела"), "привет, как дела");
        // translation starting with punctuation: first letter lowered, punctuation untouched
        assert_eq!(casual_first("«Salut» les amis".into(), "hi guys"), "«salut» les amis");
        // no letters in the original: output untouched
        assert_eq!(casual_first("Ok".into(), "123"), "Ok");
    }

    #[test]
    fn echo_fingerprint_ignores_accents_and_punctuation() {
        // TF2 echoes own translated chat with non-ASCII stripped: "français" -> "francais".
        assert_eq!(
            normalize_fp("tu parles français ?"),
            normalize_fp("tu parles francais ?")
        );
        assert_eq!(normalize_fp("wow ça a été envoyé 2x"), normalize_fp("wow ca a ete envoye 2x"));
        assert_eq!(normalize_fp("d'accord"), normalize_fp("d\u{2019}accord"));
        assert_eq!(normalize_fp("  Hello,   WORLD!! "), "hello world");
        // genuinely different text must NOT collide
        assert_ne!(normalize_fp("bonjour"), normalize_fp("bonsoir"));
        // Cyrillic stays distinct but case/space folded
        assert_eq!(normalize_fp("ПРИВЕТ  мир"), normalize_fp("привет мир"));
    }

    #[test]
    fn say_commands_are_quoted_and_sanitized() {
        assert_eq!(build_say_command(Channel::Public, "Hello, how are you?", true), "say \"Hello, how are you?\"");
        assert_eq!(build_say_command(Channel::Team, "spy behind", true), "say_team \"spy behind\"");
        assert_eq!(build_say_command(Channel::Party, "Привет", true), "say_party \"Привет\"");
        // Double quotes become apostrophes and control characters become spaces.
        assert_eq!(build_say_command(Channel::Public, "say \"hi\"\n;quit", true), "say \"say 'hi' ;quit\"");
        assert_eq!(build_say_command(Channel::Public, "plain", false), "say plain");
    }

    #[test]
    fn parses_name_cvar_reply() {
        assert_eq!(parse_name_reply("\"name\" = \"Player123\"\n"), Some("Player123".to_string()));
        assert_eq!(parse_name_reply("name = \"Игрок\" ( def. \"unnamed\" )"), Some("Игрок".to_string()));
        assert_eq!(parse_name_reply("\"name\""), None);
        assert_eq!(parse_name_reply(""), None);
    }

    #[test]
    fn parses_status_player_lines() {
        let body = "#     44 \"PlayerOne\"         [U:1:100000001]     38:39      122    0 active\n#    103 \"\u{0410}\u{0411}\u{0415}\u{041c}\u{0415}\"        [U:1:100000002]     09:51      130    0 active\nhostname: Team Fortress\n";
        let players = parse_status_players(body);
        assert_eq!(players.len(), 2);
        assert_eq!(players[0], ("U:1:100000001".to_string(), "PlayerOne".to_string()));
        assert_eq!(players[1].0, "U:1:100000002");
        assert_eq!(parse_status_players("no players here").len(), 0);
    }

    #[test]
    fn steamid3_to_steam64_and_xml_name() {
        assert_eq!(steam64_from_steamid3("U:1:123456"), Some(76561197960389184));
        assert_eq!(steam64_from_steamid3("[U:1:123456]"), Some(76561197960389184));
        let xml = r#"<?xml version="1.0"?><profile><steamID64>76561197960389184</steamID64><steamID><![CDATA[Player One]]></steamID></profile>"#;
        assert_eq!(parse_steam_xml_name(xml).as_deref(), Some("Player One"));
        assert_eq!(parse_steam_xml_name("<profile><steamID>null</steamID></profile>"), None);
    }

    #[test]
    fn fingerprints_normalize_whitespace_and_case() {
        assert_eq!(normalize_fp("  Hello   WORLD "), "hello world");
        // punctuation now becomes a word separator (TF2 may echo text without it)
        assert_eq!(normalize_fp("Привет,   как дела?"), "привет как дела");
        assert_eq!(normalize_fp("a\nb\tc"), "a b c");
    }
    #[test]
    fn norm_name_ignores_invisible_and_fullwidth_decoration() {
        assert_eq!(norm_name("ｔｅｓｔ\u{200b}"), norm_name("test"));
        assert_eq!(norm_name("  Player\u{2060}\u{200d}One "), norm_name("playerone"));
        assert_ne!(norm_name("test"), norm_name("test2"));
    }

    #[test]
    fn same_player_name_ignores_channel_spoof_tags() {
        assert!(same_player_name("(TEAM) Player", "Player"));
        assert!(same_player_name("(team) ｐｌａｙｅｒ\u{200b}", "player"));
        assert!(same_player_name("*DEAD*(TEAM) Player", "player"));
        assert!(same_player_name("Player", "Player"));
        assert!(!same_player_name("Player2", "Player"));
    }

}
