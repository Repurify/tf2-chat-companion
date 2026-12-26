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

use crate::aliases::AliasBook;
use crate::chat::{self, Channel};
use crate::commands::{self, Command};
use crate::config::{self, AppConfig};
use crate::crypto;
use crate::domination::{DomEvent, DomTracker};
use crate::history::{self, HistoryEntry, HistoryStore};
use crate::lang;
use crate::layout;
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

/// One player in the current match, shown on the Players tab scoreboard and used by
/// `/aliases`. Built from RCON `status` (name/ping/connected) and the live demo's userinfo
/// + kill events (class/team/K/D/A + in-match aliases).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayerRow {
    pub steam_id: String,
    pub name: String,
    pub aliases: Vec<String>,
    pub team: String,
    pub class_name: String,
    pub kills: u32,
    pub deaths: u32,
    pub score: u32,
    pub assists: u32,
    pub ping: String,
    pub connected: String,
    pub is_me: bool,
}

/// One `status` player row as parsed from an RCON reply or console.log lines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct StatusEntry {
    sid: String,
    name: String,
    connected: String,
    ping: String,
}

#[derive(Clone, Default)]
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
    /// Live killfeed parsed from TF2's current demo recording (see `livefeed`).
    pub live_feed: crate::livefeed::LiveFeed,
    /// Instant console.log killfeed rows (newest first) shown while the demo buffer flushes.
    pub console_kills: Vec<crate::livefeed::ConsoleKill>,
    /// Demo kills flushed by the watcher whose assist/exact flags feed the live domination
    /// tracker (assists are not in the console killfeed).
    pub demo_dom_sync: Vec<crate::livefeed::DemoDomSync>,
    /// Players in the current match with a known alias, for the Players tab and `/aliases`.
    pub player_rows: Vec<PlayerRow>,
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

fn team_label(team: u8) -> String {
    match team {
        2 => "RED".to_string(),
        3 => "BLU".to_string(),
        1 => "Spectator".to_string(),
        _ => String::new(),
    }
}

fn team_rank(team: &str) -> u8 {
    match team {
        "BLU" => 0,
        "RED" => 1,
        "Spectator" => 2,
        _ => 3,
    }
}

fn steamid3_account(sid: &str) -> Option<u64> {
    crate::aliases::canonical_steam_id(sid)?.strip_prefix("U:1:")?.parse().ok()
}

/// Parses an ignore-list entry that is a SteamID (U:1:…, SteamID64, STEAM_0:Y:Z) into its
/// 32-bit account id. Plain player names return None and are matched by name instead.
fn ignore_entry_account(entry: &str) -> Option<u64> {
    let canon = crate::aliases::canonical_steam_id(entry)?;
    canon.strip_prefix("U:1:")?.parse().ok()
}

/// True when `target` (a killfeed/own-chat player name) is covered by the ignore list.
/// Entries are one per line: player names or SteamID forms. SteamID entries resolve through
/// `names` (SteamID3 → persona name learned from status/Steam lookups). Lines starting with
/// `#` are comments.
pub(crate) fn ignore_list_matches(
    list: &str,
    target: &str,
    names: &HashMap<String, String>,
) -> bool {
    let target = target.trim();
    if target.is_empty() {
        return false;
    }
    for raw in list.lines() {
        let entry = raw.trim();
        if entry.is_empty() || entry.starts_with('#') {
            continue;
        }
        if let Some(acct) = ignore_entry_account(entry) {
            if names.iter().any(|(sid, name)| {
                steamid3_account(sid) == Some(acct) && same_player_name(name, target)
            }) {
                return true;
            }
        } else if same_player_name(entry, target) {
            return true;
        }
    }
    false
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

/// Per-entry timer for the Auto-Message tab.
struct AutoMsgRuntime {
    next: Instant,
    interval_secs: u64,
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
    // Live killfeed: watch the TF directory (parent of console.log) and tail the newest demo.
    let live_dir = Arc::new(Mutex::new(
        cfg.console_log_path().parent().map(|p| p.to_path_buf()).unwrap_or_default(),
    ));
    crate::livefeed::spawn_watcher(live_dir.clone(), shared.clone());
    let names0 = load_names();
    let aliases0 = AliasBook::load(&names0);
    aliases0.save();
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
        live_dir,
        last_log_activity: Instant::now(),
        last_log_cvar_at: Instant::now() - Duration::from_secs(60),
        names: names0,
        aliases: aliases0,
        status_sids: HashSet::new(),
        status_rows: Vec::new(),
        alias_announced: HashSet::new(),
        alias_join_announce_pending: false,
        console_status_buf: String::new(),
        console_status_last: Instant::now() - Duration::from_secs(60),
        name_failed: HashSet::new(),
        pending_names: Vec::new(),
        name_lookups_inflight: HashSet::new(),
        prio_entries: HashSet::new(),
        trash_talk_seq: 0,
        trash_burst: Vec::new(),
        trash_burst_last: Instant::now() - Duration::from_secs(60),
        auto_msg_runtime: HashMap::new(),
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
        dom: DomTracker::default(),
        all_dom: DomTracker::default(),
        dom_talk_seq: 0,
        revenge_seq: 0,
        last_dom_announce: None,
        last_rev_announce: None,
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
    parse_status_entries(body)
        .into_iter()
        .map(|r| (r.sid, r.name))
        .collect()
}

/// Parses RCON `status` / console.log status player rows:
///   `#    218 "Player Name"  [U:1:123456]  02:41  53  0 active`
/// Returns the SteamID3, cleaned name, connected time and ping for each player row.
fn parse_status_entries(body: &str) -> Vec<StatusEntry> {
    let mut out = Vec::new();
    for line in body.lines() {
        let l = line.trim();
        let Some(rest) = l.strip_prefix('#') else { continue };
        let rest = rest.trim_start();
        let Some(q1) = rest.find('"') else { continue };
        let userid = rest[..q1].trim();
        if userid.is_empty() || !userid.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let after_q = &rest[q1 + 1..];
        let Some(q2) = after_q.find('"') else { continue };
        let name = after_q[..q2].trim();
        if name.is_empty() {
            continue;
        }
        let after = &after_q[q2 + 1..];
        let Some(b1) = after.find("[U:1:") else { continue };
        let after2 = &after[b1 + 5..];
        let Some(b2) = after2.find(']') else { continue };
        let account = &after2[..b2];
        if account.is_empty() || !account.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let tail: Vec<&str> = after2[b2 + 1..].split_whitespace().collect();
        out.push(StatusEntry {
            sid: format!("U:1:{account}"),
            name: name.to_string(),
            connected: tail.first().copied().unwrap_or("").to_string(),
            ping: tail.get(1).copied().unwrap_or("").to_string(),
        });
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
    /// TF directory watched by the live-demo killfeed watcher (parent of console.log).
    live_dir: Arc<Mutex<PathBuf>>,
    /// Last time console.log grew (or a line arrived), used to detect a dead log target.
    last_log_activity: Instant,
    /// Last time `con_logfile` was sent over RCON.
    last_log_cvar_at: Instant,
    /// SteamID3 ("U:1:...") → persona name cache for party chat lines.
    names: HashMap<String, String>,
    /// SteamID → every observed name, for the Players tab aliases and `/aliases`.
    aliases: AliasBook,
    /// SteamIDs of the players in the latest RCON `status` reply (current match set).
    status_sids: HashSet<String>,
    /// Latest `status` player rows (name, connected time, ping) for the Players scoreboard.
    status_rows: Vec<StatusEntry>,
    /// Custom-alias SteamIDs already announced in party chat for the current roster (so each
    /// player is announced once per join, not again on every status poll).
    alias_announced: HashSet<String>,
    /// True after a map/server connect reset, so the first full roster sends one summary of
    /// custom aliases already on the server.
    alias_join_announce_pending: bool,
    /// Console `status` block being accumulated line by line (client prints it to console.log;
    /// the RCON `status` reply is empty on current builds). Flushed to `apply_status` when the
    /// block ends or after a short idle.
    console_status_buf: String,
    console_status_last: Instant,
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
    /// Auto-Message tab timers keyed by AutoMessage.id.
    auto_msg_runtime: HashMap<u64, AutoMsgRuntime>,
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
    /// Killfeed-reconstructed domination/revenge tracker for the local player.
    dom: DomTracker,
    /// All-player killfeed domination tracker (provisional LIVE badges until the demo lands).
    all_dom: DomTracker,
    /// Rotation counters for the domination / revenge trash-talk pools.
    dom_talk_seq: u64,
    revenge_seq: u64,
    /// Last sent domination/revenge trash-talk line (victim name, when) — keeps the killfeed
    /// prediction and the demo assist/exact sync from posting the same line twice.
    last_dom_announce: Option<(String, Instant)>,
    last_rev_announce: Option<(String, Instant)>,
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

    fn apply_config(&mut self, mut new_cfg: AppConfig) {
        let old = self.cfg.clone();
        let old_path = old.console_log_path();
        // /faces and /trashtalk are mutually exclusive; if both arrive from a config file or
        // an old UI draft, face-only mode wins.
        if new_cfg.faces && new_cfg.trash_talk {
            new_cfg.trash_talk = false;
        }
        if new_cfg.death_say_faces && new_cfg.death_say {
            new_cfg.death_say = false;
        }
        self.cfg = new_cfg;
        if let Ok(mut d) = self.live_dir.lock() {
            *d = self.cfg.console_log_path().parent().map(|p| p.to_path_buf()).unwrap_or_default();
        }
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
        // End of a console status block: flush it after a short idle.
        if !self.console_status_buf.is_empty()
            && self.console_status_last.elapsed() >= Duration::from_millis(150)
        {
            let buf = std::mem::take(&mut self.console_status_buf);
            self.apply_status(&buf);
        }
        // Demo-flushed kills feed assists + exact flags into the all-player domination tracker
        // (the console killfeed has no assister field, so assists arrive with the demo flush).
        // The same flush carries the demo's userinfo players, whose names feed the alias book.
        // Console kills newer than the demo's newest kill are overlaid on the scoreboard so
        // K/D/Score tick live instead of waiting for the demo buffer.
        let (dom_sync, demo_players, pending_kills) = match self.shared.lock() {
            Ok(mut s) => {
                let n = crate::livefeed::pending_console_kills(&s.live_feed.kills, &s.console_kills);
                let pending: Vec<crate::livefeed::ConsoleKill> =
                    s.console_kills.iter().take(n).cloned().collect();
                (
                    std::mem::take(&mut s.demo_dom_sync),
                    s.live_feed.players.clone(),
                    pending,
                )
            }
            Err(p) => {
                let mut s = p.into_inner();
                let n = crate::livefeed::pending_console_kills(&s.live_feed.kills, &s.console_kills);
                let pending: Vec<crate::livefeed::ConsoleKill> =
                    s.console_kills.iter().take(n).cloned().collect();
                (
                    std::mem::take(&mut s.demo_dom_sync),
                    s.live_feed.players.clone(),
                    pending,
                )
            }
        };
        let mut alias_changed = false;
        for dp in &demo_players {
            if dp.steam_id.trim().is_empty() {
                continue;
            }
            for name in dp.aliases.iter().chain(std::iter::once(&dp.name)) {
                if self.aliases.observe(&dp.steam_id, name) {
                    alias_changed = true;
                }
            }
        }
        if alias_changed {
            self.aliases.save();
        }
        self.refresh_player_rows(&demo_players, &pending_kills);
        let me = crate::livefeed::clean_name(&self.own_name);
        for d in dom_sync {
            if d.flags & crate::livefeed::FLAG_FEIGN_DEATH != 0 {
                continue;
            }
            let k = d.killer.trim().to_string();
            let v = d.victim.trim().to_string();
            if k.is_empty() || v.is_empty() || k.eq_ignore_ascii_case(&v) || k.eq_ignore_ascii_case("World") {
                continue;
            }
            let assister = d
                .assister
                .as_deref()
                .map(str::trim)
                .filter(|a| !a.is_empty() && !a.eq_ignore_ascii_case(&v) && !a.eq_ignore_ascii_case(&k))
                .map(|a| a.to_string());
            if let Some(a) = assister.as_deref() {
                self.all_dom.on_assist(a, &v);
            }
            self.all_dom.apply_exact_flags(&k, &v, assister.as_deref(), d.flags);
            // The same demo-flushed assists also feed the local player's domination trash-talk
            // tracker (`self.dom`), which is keyed by clean_name(own_name) like on_killfeed.
            if !me.is_empty() {
                let own_k = same_player_name(&k, &self.own_name);
                let own_v = same_player_name(&v, &self.own_name);
                let own_a = assister.as_deref().map(|a| same_player_name(a, &self.own_name)).unwrap_or(false);
                if own_k || own_v || own_a {
                    let mk = if own_k { me.clone() } else { k.clone() };
                    let mv = if own_v { me.clone() } else { v.clone() };
                    let ma = assister.as_ref().map(|a| if own_a { me.clone() } else { a.clone() });
                    if let Some(a) = ma.as_deref() {
                        if own_a {
                            if let Some(ev) = self.dom.on_assist(&me, &mv) {
                                self.announce_dom_event(&ev);
                            }
                        } else if own_v {
                            self.dom.on_assist(a, &me);
                        }
                    }
                    self.dom.apply_exact_flags(&mk, &mv, ma.as_deref(), d.flags);
                }
            }
        }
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
        if self.rcon_state == RconState::Connected && now.duration_since(self.last_status_query) > Duration::from_secs(5) {
            self.request_status(1000);
        }
        // Refresh our own name regularly so in-game renames are picked up without a restart.
        if self.rcon_state == RconState::Connected
            && self.name_query_id.is_none()
            && now.duration_since(self.last_name_query) > Duration::from_secs(20)
        {
            self.last_name_query = now;
            if let Ok(c) = self.rcon.lock() {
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
        self.pump_auto_messages(now);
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
            // New map = fresh match state: drop tracked domination relations.
            self.dom.reset();
            self.all_dom.reset();
            self.status_sids.clear();
            self.status_rows.clear();
            self.alias_announced.clear();
            self.alias_join_announce_pending = true;
            self.last_dom_announce = None;
            self.last_rev_announce = None;
            if let Ok(mut s) = self.shared.lock() {
                s.console_kills.clear();
            }
        }
        // Changing teams clears nemesis relations in TF2 (RemoveNemesisRelationships); we
        // only track the local player's pairs, so a team switch / our own auto-balance
        // resets everything.
        if line.starts_with("You have switched to team ")
            || line.contains(" was moved to the other team for game balance")
                && same_player_name(
                    line.split(" was moved to the other team for game balance").next().unwrap_or("").trim(),
                    &self.own_name,
                )
        {
            self.dom.reset();
            self.all_dom.reset();
        }
        // TF2's client `status` player list is printed to console.log; the RCON reply body for
        // `status` is empty on current builds. Learn player names / our own SteamID from these
        // lines as they stream past (status is requested every ~25 s). With `con_timestamp 1`
        // every line carries a "M/D/YYYY - HH:MM:SS: " prefix first, so strip it before the
        // `#` check or status lines are never recognised on timestamped logs.
        let status_line = chat::strip_timestamp_prefix(line).unwrap_or(line);
        let trimmed_line = status_line.trim_start();
        if trimmed_line.starts_with('#') && trimmed_line.contains("[U:1:") {
            // Accumulate the whole status block; applying a single line would overwrite the
            // roster with just that one player (the block is printed atomically by TF2).
            if self.console_status_last.elapsed() > Duration::from_secs(2) {
                self.console_status_buf.clear();
            }
            self.console_status_buf.push_str(trimmed_line);
            self.console_status_buf.push('\n');
            self.console_status_last = Instant::now();
            return;
        }
        if !self.console_status_buf.is_empty() {
            let buf = std::mem::take(&mut self.console_status_buf);
            self.apply_status(&buf);
        }
        if let Some(m) = chat::parse_chat_line(line) {
            self.on_chat(m);
        } else {
            // Not a chat line: the TF2 killfeed also prints to console.log
            // ("Killer killed Victim with weapon. (crit)") - feed it to auto trash talk.
            self.on_killfeed(status_line);
        }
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
        let status_rows = parse_status_entries(buf);
        if status_rows.is_empty() {
            return;
        }
        self.status_rows = status_rows.clone();
        let players: Vec<(String, String)> = status_rows
            .iter()
            .map(|r| (r.sid.clone(), r.name.clone()))
            .collect();
        let previous_sids = std::mem::take(&mut self.status_sids);
        let mut changed = false;
        let mut alias_changed = false;
        self.status_sids.clear();
        for (sid, name) in &players {
            if let Some(c) = crate::aliases::canonical_steam_id(sid) {
                self.status_sids.insert(c);
            }
            if self.aliases.observe(sid, name) {
                alias_changed = true;
            }
            if self.names.get(sid).map(|n| n != name).unwrap_or(true) {
                self.names.insert(sid.clone(), name.clone());
                changed = true;
            }
        }
        if changed {
            save_names(&self.names);
        }
        if alias_changed {
            self.aliases.save();
        }
        // Party-chat alias notices: ONLY custom aliases set in the Players tab, and each player
        // is announced at most once per join. On connecting to a server, the first full roster
        // sends a single summary line; afterwards only players who newly connect are announced.
        let current_sids: HashSet<String> = self.status_sids.clone();
        self.alias_announced.retain(|sid| current_sids.contains(sid));
        if self.cfg.alias_join_announce {
            if previous_sids.is_empty() {
                if self.alias_join_announce_pending {
                    let mut parts: Vec<String> = Vec::new();
                    for (sid, name) in &players {
                        let Some(canon) = crate::aliases::canonical_steam_id(sid) else { continue };
                        let Some(ca) = self
                            .cfg
                            .player_aliases
                            .get(&canon)
                            .map(|x| x.trim().to_string())
                            .filter(|x| !x.is_empty())
                        else {
                            continue;
                        };
                        let clean = crate::livefeed::clean_name(name);
                        parts.push(format!("{clean} = {ca}"));
                        self.alias_announced.insert(canon);
                    }
                    self.alias_join_announce_pending = false;
                    if !parts.is_empty() {
                        let mut line = format!("[Aliases] In server: {}", parts.join(", "));
                        if line.chars().count() > 120 {
                            line = line.chars().take(117).collect::<String>() + "...";
                        }
                        self.dbg(&format!("alias connect summary: {line}"));
                        self.send_plain_message(&line, Channel::Party);
                    }
                } else {
                    // App started mid-match: remember current custom-aliased players without
                    // announcing, so only future joiners trigger a notice.
                    for (sid, _) in &players {
                        if let Some(canon) = crate::aliases::canonical_steam_id(sid) {
                            if self
                                .cfg
                                .player_aliases
                                .get(&canon)
                                .map(|x| !x.trim().is_empty())
                                .unwrap_or(false)
                            {
                                self.alias_announced.insert(canon);
                            }
                        }
                    }
                }
            } else {
                for (sid, name) in &players {
                    let Some(canon) = crate::aliases::canonical_steam_id(sid) else { continue };
                    if previous_sids.contains(&canon) || self.alias_announced.contains(&canon) {
                        continue;
                    }
                    let Some(ca) = self
                        .cfg
                        .player_aliases
                        .get(&canon)
                        .map(|x| x.trim().to_string())
                        .filter(|x| !x.is_empty())
                    else {
                        continue;
                    };
                    let clean = crate::livefeed::clean_name(name);
                    let mut line = format!("[Aliases] '{clean}' connected - alias: {ca}");
                    if line.chars().count() > 120 {
                        line = line.chars().take(117).collect::<String>() + "...";
                    }
                    self.dbg(&format!("alias join notice: {line}"));
                    self.send_plain_message(&line, Channel::Party);
                    self.alias_announced.insert(canon);
                }
            }
        } else {
            self.alias_join_announce_pending = false;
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
                self.names.insert(steam_id.clone(), n.clone());
                save_names(&self.names);
                if self.aliases.observe(&steam_id, &n) {
                    self.aliases.save();
                }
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
            let trimmed = m.text.trim().to_string();
            // Own chat accepts both `/cmd` and `!cmd` (the `!` form is what other TF2 chat
            // companions use); only recognised commands execute.
            let cmd_text = if let Some(rest) = trimmed.strip_prefix('!') {
                format!("/{rest}")
            } else {
                trimmed.clone()
            };
            if self.cfg.allow_chat_commands && (trimmed.starts_with('/') || trimmed.starts_with('!')) {
                match commands::parse(&cmd_text) {
                    Command::Lang { .. }
                    | Command::Detect { .. }
                    | Command::Morse { .. }
                    | Command::Decode { .. }
                    | Command::Encrypt { .. }
                    | Command::EncryptLang { .. }
                    | Command::Decrypt { .. }
                    | Command::Languages { .. }
                    | Command::Aliases { .. }
                    | Command::Advance { .. }
                    | Command::OldEng { .. }
                    | Command::TrashTalk { .. }
                    | Command::TrashTalkFaces { .. }
                    | Command::DeathSay { .. }
                    | Command::DeathSayFaces { .. }
                    | Command::Help => {
                        self.dbg(&format!("chat command from own player in {} chat: {}", m.channel.as_str(), trimmed));
                        self.on_user_input(&cmd_text);
                    }
                    _ => {
                        self.dbg("skipped own chat message starting with / (not a supported command)");
                    }
                }
            } else if let Some(spec) = if self.cfg.allow_chat_commands { commands::parse_sticky(&trimmed) } else { None } {
                self.dbg(&format!("sticky toggle from own player in {} chat: {}", m.channel.as_str(), trimmed));
                self.handle_sticky_toggle(spec);
            } else if self.apply_sticky(&trimmed) {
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
                // Bare /trashtalk: if ANY kill-chat variant (plain or faces) is on, turn the
                // active one off. Only when both are off does it turn plain trash talk on.
                let now_on = on.unwrap_or(!(self.cfg.trash_talk || self.cfg.faces));
                self.set_trashtalk(now_on, channel);
            }
            Command::TrashTalkFaces { on, channel } => {
                let now_on = on.unwrap_or(!self.cfg.faces);
                self.set_trashtalk_faces(now_on, channel);
            }
            Command::DeathSay { on, channel } => {
                // Same toggle rule as /trashtalk: bare /deathsay disables whichever death-say
                // variant (plain or faces) is active; only enables plain when both are off.
                let now_on = on.unwrap_or(!(self.cfg.death_say || self.cfg.death_say_faces));
                self.set_death_say(now_on, channel);
            }
            Command::DeathSayFaces { on, channel } => {
                let now_on = on.unwrap_or(!self.cfg.death_say_faces);
                self.set_death_say_faces(now_on, channel);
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
            Command::Aliases { channel } => {
                let ch = channel
                    .as_deref()
                    .and_then(Channel::from_str)
                    .unwrap_or(Channel::Party);
                // Custom aliases only (right-click -> Set alias). Automatic alias history is not
                // an alias and is never listed or announced.
                let mut lines: Vec<String> = Vec::new();
                for (sid, alias) in &self.cfg.player_aliases {
                    let alias = alias.trim();
                    if alias.is_empty() {
                        continue;
                    }
                    let name = self
                        .status_rows
                        .iter()
                        .find(|r| {
                            crate::aliases::canonical_steam_id(&r.sid).as_deref() == Some(sid.as_str())
                        })
                        .map(|r| crate::livefeed::clean_name(&r.name))
                        .or_else(|| self.names.get(sid).cloned())
                        .unwrap_or_else(|| sid.clone());
                    lines.push(format!("[Aliases] '{name}': {alias}"));
                }
                if lines.is_empty() {
                    self.set_notice("Aliases: no custom aliases set", false);
                    self.send_plain_message("[Aliases] none set", ch);
                } else {
                    self.set_notice(format!("Aliases: {} custom alias(es) set", lines.len()), false);
                    let shown = lines.len().min(6);
                    for mut line in lines.into_iter().take(shown) {
                        if line.chars().count() > 118 {
                            line = line.chars().take(115).collect::<String>() + "...";
                        }
                        self.send_plain_message(&line, ch);
                    }
                    if self.cfg.player_aliases.len() > shown {
                        self.send_plain_message(
                            &format!(
                                "[Aliases] +{} more - see the Players tab",
                                self.cfg.player_aliases.len() - shown
                            ),
                            ch,
                        );
                    }
                }
            }
            Command::Help => {
                for line in commands::chat_help_lines() {
                    self.send_plain_message(line, Channel::Party);
                }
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

    /// Turns plain auto trash talk on/off (and optionally switches its channel). Enabling plain
    /// trash talk disables the `/trashtalk-faces` flag mode so the two never run together.
    fn set_trashtalk(&mut self, on: bool, channel: Option<String>) {
        let faces_was_on = self.cfg.faces;
        if on {
            self.cfg.trash_talk = true;
            self.cfg.faces = false;
        } else {
            self.cfg.trash_talk = false;
            if faces_was_on {
                // /trashtalk off turns kill chat fully off, including a faces flag.
                self.cfg.faces = false;
            }
        }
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
            if faces_was_on {
                self.dbg("trash talk faces OFF (replaced by plain trash talk)");
                self.chat_confirm("Auto Trash Talk Faces Off", confirm_ch.as_deref());
            }
        } else {
            self.set_notice("Trash talk OFF", false);
            if faces_was_on {
                self.chat_confirm("Auto Trash Talk Faces Off", confirm_ch.as_deref());
                self.dbg(&format!("trash talk faces OFF -> {}", ch.as_str()));
                return;
            }
        }
        self.dbg(&format!("trash talk {} -> {}", if on { "ON" } else { "OFF" }, ch.as_str()));
        self.chat_confirm(if on { "Auto Trash Talk On" } else { "Auto Trash Talk Off" }, confirm_ch.as_deref());
    }

    /// Turns the `/trashtalk-faces` flag mode on/off. Enabling it turns plain `/trashtalk` off;
    /// a kill then posts only a kaomoji face + action word (never a sentence).
    fn set_trashtalk_faces(&mut self, on: bool, channel: Option<String>) {
        let trash_was_on = self.cfg.trash_talk;
        if on {
            self.cfg.trash_talk = false;
            self.cfg.faces = true;
        } else {
            self.cfg.faces = false;
        }
        let confirm_ch = channel.clone();
        if let Some(c) = channel {
            if let Some(ch) = Channel::from_str(&c) {
                self.cfg.trash_talk_channel = ch.as_str().to_string();
            }
        }
        let ch = Channel::from_str(&self.cfg.trash_talk_channel).unwrap_or(Channel::Public);
        if on {
            self.set_notice(
                format!("Trash talk faces ON - after every kill you get, a face + action word is sent to {}. Type /trashtalk-faces off to stop.", ch.label()),
                false,
            );
            if trash_was_on {
                self.dbg("trash talk OFF (replaced by faces flag)");
                self.chat_confirm("Auto Trash Talk Off", confirm_ch.as_deref());
            }
        } else {
            self.set_notice("Trash talk faces OFF", false);
        }
        self.dbg(&format!("trash talk faces {} -> {}", if on { "ON" } else { "OFF" }, ch.as_str()));
        self.chat_confirm(if on { "Auto Trash Talk Faces On" } else { "Auto Trash Talk Faces Off" }, confirm_ch.as_deref());
    }

    /// True when either kill-chat mode is active.
    fn kill_chat_active(&self) -> bool {
        self.cfg.trash_talk || self.cfg.faces
    }

    /// Periodic Auto-Message entries: each enabled row with text and interval >= 1 s sends
    /// its message to its selected channel every interval. Timers are keyed by entry id so
    /// editing text/channel doesn't reset the countdown; changing the interval or toggling the
    /// row off/on restarts it with a full interval. Sends only while RCON is connected, so a
    /// message due while TF2 is closed is skipped instead of piling up in the queue.
    fn pump_auto_messages(&mut self, now: Instant) {
        let msgs = self.cfg.auto_messages.clone();
        let active: HashSet<u64> = msgs
            .iter()
            .filter(|m| m.enabled && !m.text.trim().is_empty() && m.interval_secs > 0)
            .map(|m| m.id)
            .collect();
        self.auto_msg_runtime.retain(|id, _| active.contains(id));
        for m in msgs {
            if !m.enabled || m.text.trim().is_empty() || m.interval_secs == 0 {
                continue;
            }
            let interval_secs = m.interval_secs.max(1);
            let interval = Duration::from_secs(interval_secs);
            let mut due = false;
            {
                let rt = self.auto_msg_runtime.entry(m.id).or_insert(AutoMsgRuntime {
                    next: now + interval,
                    interval_secs,
                });
                if rt.interval_secs != interval_secs {
                    rt.interval_secs = interval_secs;
                    rt.next = now + interval;
                }
                if now >= rt.next {
                    // Schedule from now (no catch-up burst after a stall) and skip the send
                    // when we aren't connected to TF2.
                    rt.next = now + interval;
                    if self.rcon_state == RconState::Connected {
                        due = true;
                    }
                }
            }
            if due {
                let ch = Channel::from_str(&m.channel).unwrap_or(Channel::Public);
                let text = m.text.trim().to_string();
                self.dbg(&format!(
                    "auto-message {} -> {}: {}",
                    m.id,
                    ch.as_str(),
                    preview_of(&text, 60)
                ));
                self.send_plain_message(&text, ch);
            }
        }
    }

    /// Flushes the pending trash-talk/faces burst almost instantly: a tiny 50 ms coalescing
    /// window (one engine tick) replaces the old 0.9 s delay, so single kills feel as fast as
    /// death say while kill lines from the same console burst still accumulate and group
    /// (4+ kills -> one group line; 3+ with a crit / one-shot -> a crit group line; otherwise
    /// one line per kill). Messages go into the normal send queue, so a chat rate limit only
    /// delays them (the queue retries every tick until the limiter allows it).
    fn flush_trash_burst(&mut self, now: Instant, force: bool) {
        if self.trash_burst.is_empty() {
            return;
        }
        if !force && now.duration_since(self.trash_burst_last) < Duration::from_millis(50) {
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
        if self.cfg.faces {
            // Face-only mode ignores custom trash-talk lines: every kill gets a kaomoji + word.
            if n >= 4 || (n >= 3 && crit_like) {
                let seq = self.trash_talk_seq;
                self.trash_talk_seq = seq.wrapping_add(1);
                let msg = crate::faces::burst_line(seq, crit_like);
                self.dbg(&format!(
                    "killfeed: burst of {n} kills (crit/one-shot={crit_like}) -> kaomoji: {msg}"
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
                    let msg = crate::faces::kill_line(style, seq);
                    self.dbg(&format!(
                        "killfeed: you killed {} ({}) -> kaomoji: {}",
                        k.victim,
                        k.class.unwrap_or("generic"),
                        msg
                    ));
                    self.send_plain_message(&msg, ch);
                }
            }
            return;
        }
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

    /// Turns plain auto death excuses on/off. Enabling plain disables `/deathsay-faces`.
    fn set_death_say(&mut self, on: bool, channel: Option<String>) {
        let faces_was_on = self.cfg.death_say_faces;
        if on {
            self.cfg.death_say = true;
            self.cfg.death_say_faces = false;
        } else {
            self.cfg.death_say = false;
            self.cfg.death_say_faces = false;
        }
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
            if faces_was_on {
                self.chat_confirm("Auto Death Excuses Faces Off", confirm_ch.as_deref());
            }
        } else {
            self.set_notice("Death excuses OFF", false);
            if faces_was_on {
                self.chat_confirm("Auto Death Excuses Faces Off", confirm_ch.as_deref());
                return;
            }
        }
        self.dbg(&format!("death say {} -> {}", if on { "ON" } else { "OFF" }, ch.as_str()));
        self.chat_confirm(if on { "Auto Death Excuses On" } else { "Auto Death Excuses Off" }, confirm_ch.as_deref());
    }

    /// Turns the `/deathsay-faces` flag mode on/off. Enabling turns plain `/deathsay` off.
    fn set_death_say_faces(&mut self, on: bool, channel: Option<String>) {
        let plain_was_on = self.cfg.death_say;
        if on {
            self.cfg.death_say = false;
            self.cfg.death_say_faces = true;
        } else {
            self.cfg.death_say_faces = false;
        }
        let confirm_ch = channel.clone();
        if let Some(c) = channel {
            if let Some(ch) = Channel::from_str(&c) {
                self.cfg.death_say_channel = ch.as_str().to_string();
            }
        }
        let ch = Channel::from_str(&self.cfg.death_say_channel).unwrap_or(Channel::Public);
        if on {
            self.set_notice(
                format!("Death excuses faces ON - when the killfeed shows you died, a face + word is sent to {}. Type /deathsay-faces off to stop.", ch.label()),
                false,
            );
            if plain_was_on {
                self.chat_confirm("Auto Death Excuses Off", confirm_ch.as_deref());
            }
        } else {
            self.set_notice("Death excuses faces OFF", false);
        }
        self.dbg(&format!("death say faces {} -> {}", if on { "ON" } else { "OFF" }, ch.as_str()));
        self.chat_confirm(if on { "Auto Death Excuses Faces On" } else { "Auto Death Excuses Faces Off" }, confirm_ch.as_deref());
    }

    /// True when auto chat lines about this player should be skipped (Players tab enabled and
    /// the name/SteamID is on the ignore list).
    fn is_ignored_player(&self, name: &str) -> bool {
        self.cfg.ignore_tab && ignore_list_matches(&self.cfg.ignore_list, name, &self.names)
    }

    fn build_player_rows(
        &self,
        demo_players: &[crate::livefeed::DemoPlayer],
        pending_kills: &[crate::livefeed::ConsoleKill],
    ) -> Vec<PlayerRow> {
        let mut by_sid: HashMap<String, PlayerRow> = HashMap::new();

        // RCON `status` rows: everyone on the server right now, with ping + connected time.
        for sr in &self.status_rows {
            let Some(sid) = crate::aliases::canonical_steam_id(&sr.sid) else {
                continue;
            };
            let row = by_sid.entry(sid.clone()).or_default();
            row.steam_id = sid;
            let n = crate::livefeed::clean_name(&sr.name);
            if crate::aliases::usable_alias_name(&n) {
                row.name = n;
            }
            row.ping = sr.ping.clone();
            row.connected = sr.connected.clone();
        }

        // Demo userinfo + kill events: class, team, K/D/A and in-match renames. When status
        // has given us the current roster, only those players are shown: the demo keeps old
        // slots from people who already left the server.
        let have_status = !self.status_rows.is_empty();
        for dp in demo_players {
            let sid = crate::aliases::canonical_steam_id(&dp.steam_id).or_else(|| {
                self.status_rows
                    .iter()
                    .find(|s| same_player_name(&s.name, &dp.name))
                    .and_then(|s| crate::aliases::canonical_steam_id(&s.sid))
            });
            let Some(sid) = sid else { continue };
            if have_status && !by_sid.contains_key(&sid) {
                continue;
            }
            let row = by_sid.entry(sid.clone()).or_default();
            row.steam_id = sid;
            let dn = crate::livefeed::clean_name(&dp.name);
            if row.name.is_empty() && crate::aliases::usable_alias_name(&dn) {
                row.name = dn.clone();
            } else if !row.name.is_empty()
                && !dn.is_empty()
                && !same_player_name(&row.name, &dn)
                && crate::aliases::usable_alias_name(&dn)
                && !row.aliases.iter().any(|a| same_player_name(a, &dn))
            {
                row.aliases.push(dn);
            }
            for a in &dp.aliases {
                let ca = crate::livefeed::clean_name(a);
                if crate::aliases::usable_alias_name(&ca)
                    && !same_player_name(&row.name, &ca)
                    && !row.aliases.iter().any(|x| same_player_name(x, &ca))
                {
                    row.aliases.push(ca);
                }
            }
            if !team_label(dp.team).is_empty() {
                row.team = team_label(dp.team);
            }
            if dp.class != 0 {
                let c = crate::livefeed::class_name(dp.class);
                if c != "Unknown" {
                    row.class_name = c.to_string();
                }
            }
            row.kills = row.kills.saturating_add(dp.kills);
            row.deaths = row.deaths.saturating_add(dp.deaths);
            row.score = row.score.saturating_add(dp.score);
            row.assists = row.assists.saturating_add(dp.assists);
        }

        // Alias history (status, Steam lookups and earlier matches) fills names/aliases.
        let me_sid = self.own_steam_id.as_deref().and_then(crate::aliases::canonical_steam_id);
        for row in by_sid.values_mut() {
            let book = self.aliases.all_names(&row.steam_id);
            if row.name.is_empty() {
                if let Some(last) = book.last() {
                    row.name = last.clone();
                }
            }
            for n in book {
                if crate::aliases::usable_alias_name(&n)
                    && !same_player_name(&row.name, &n)
                    && !row.aliases.iter().any(|a| same_player_name(a, &n))
                {
                    row.aliases.push(n);
                }
            }
            row.is_me = me_sid.as_deref() == Some(row.steam_id.as_str())
                || (!row.name.is_empty() && same_player_name(&row.name, &self.own_name));
        }

        let mut rows: Vec<PlayerRow> = by_sid
            .into_values()
            .filter(|r| crate::aliases::usable_alias_name(&r.name))
            .collect();

        // Live tail overlay: console.log kills newer than the demo's newest flushed kill.
        // +1 kill/score for the killer and +1 death for the victim so the scoreboard ticks
        // with the killfeed; the exact tf_player_manager values replace it on the next flush.
        for k in pending_kills {
            if k.teamkill {
                continue;
            }
            let vk = crate::livefeed::clean_name(&k.killer);
            let vv = crate::livefeed::clean_name(&k.victim);
            if !vk.is_empty() && !vk.eq_ignore_ascii_case("World") {
                if let Some(r) = rows.iter_mut().find(|r| {
                    same_player_name(&r.name, &vk)
                        || r.aliases.iter().any(|a| same_player_name(a, &vk))
                }) {
                    r.kills = r.kills.saturating_add(1);
                    r.score = r.score.saturating_add(1);
                }
            }
            if !vv.is_empty() {
                if let Some(r) = rows.iter_mut().find(|r| {
                    same_player_name(&r.name, &vv)
                        || r.aliases.iter().any(|a| same_player_name(a, &vv))
                }) {
                    r.deaths = r.deaths.saturating_add(1);
                }
            }
        }

        rows.sort_by(|a, b| {
            team_rank(&a.team)
                .cmp(&team_rank(&b.team))
                .then_with(|| b.score.cmp(&a.score))
                .then_with(|| b.kills.cmp(&a.kills))
                .then_with(|| a.deaths.cmp(&b.deaths))
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
                .then_with(|| a.steam_id.cmp(&b.steam_id))
        });
        rows
    }

    fn refresh_player_rows(
        &mut self,
        demo_players: &[crate::livefeed::DemoPlayer],
        pending_kills: &[crate::livefeed::ConsoleKill],
    ) {
        let rows = self.build_player_rows(demo_players, pending_kills);
        match self.shared.lock() {
            Ok(mut s) => {
                if s.player_rows != rows {
                    s.player_rows = rows;
                }
            }
            Err(p) => {
                let mut s = p.into_inner();
                if s.player_rows != rows {
                    s.player_rows = rows;
                }
            }
        }
    }

    /// Sends a domination line unless the exact same victim was announced moments ago. The
    /// killfeed prediction and the exact sound cue can both discover the same domination; this
    /// keeps the line single. Returns true when a line was posted.
    fn announce_domination(&mut self, victim: &str, source: &str) -> bool {
        if !self.kill_chat_active() {
            return false;
        }
        if self.is_ignored_player(victim) {
            self.dbg(&format!("ignore list: skipped domination line for {victim} ({source})"));
            return false;
        }
        if let Some((v, at)) = &self.last_dom_announce {
            if v.eq_ignore_ascii_case(victim) && at.elapsed() < Duration::from_secs(3) {
                self.dbg(&format!(
                    "killfeed: domination on {victim} already announced ({source} confirms)"
                ));
                return false;
            }
        }
        let seq = self.dom_talk_seq;
        self.dom_talk_seq = seq.wrapping_add(1);
        let msg = if self.cfg.faces {
            crate::faces::domination_line(seq)
        } else {
            crate::trashtalk::domination_line(victim, seq)
        };
        let ch = Channel::from_str(&self.cfg.trash_talk_channel).unwrap_or(Channel::Public);
        self.dbg(&format!(
            "killfeed: DOMINATION on {victim} ({source}) -> {}: {msg}",
            if self.cfg.faces { "kaomoji" } else { "trash talk" }
        ));
        self.send_plain_message(&msg, ch);
        self.trash_burst_last = Instant::now();
        self.last_dom_announce = Some((victim.to_string(), Instant::now()));
        true
    }

    /// Revenge twin of `announce_domination`.
    fn announce_revenge(&mut self, former_dominator: &str, source: &str) -> bool {
        if !self.kill_chat_active() {
            return false;
        }
        if self.is_ignored_player(former_dominator) {
            self.dbg(&format!(
                "ignore list: skipped revenge line for {former_dominator} ({source})"
            ));
            return false;
        }
        if let Some((v, at)) = &self.last_rev_announce {
            if v.eq_ignore_ascii_case(former_dominator) && at.elapsed() < Duration::from_secs(3) {
                self.dbg(&format!(
                    "killfeed: revenge on {former_dominator} already announced ({source} confirms)"
                ));
                return false;
            }
        }
        let seq = self.revenge_seq;
        self.revenge_seq = seq.wrapping_add(1);
        let msg = if self.cfg.faces {
            crate::faces::revenge_line(seq)
        } else {
            crate::trashtalk::revenge_line(former_dominator, seq)
        };
        let ch = Channel::from_str(&self.cfg.trash_talk_channel).unwrap_or(Channel::Public);
        self.dbg(&format!(
            "killfeed: REVENGE on {former_dominator} ({source}) -> {}: {msg}",
            if self.cfg.faces { "kaomoji" } else { "trash talk" }
        ));
        self.send_plain_message(&msg, ch);
        self.trash_burst_last = Instant::now();
        self.last_rev_announce = Some((former_dominator.to_string(), Instant::now()));
        true
    }

    /// Posts a domination/revenge trash-talk line for an own-player domination event learned
    /// from the demo assist/exact-flag sync (the live kill path handles its own events inline).
    fn announce_dom_event(&mut self, ev: &DomEvent) {
        match ev {
            DomEvent::Domination { victim, .. } => {
                self.announce_domination(victim, "demo assist sync");
            }
            DomEvent::Revenge { former_dominator, .. } => {
                self.announce_revenge(former_dominator, "demo assist sync");
            }
        }
    }

    /// Killfeed handler: own kills -> trash talk (when enabled); own deaths -> death excuses
    /// (when enabled). Both are read from the same console.log killfeed lines.
    fn on_killfeed(&mut self, line: &str) {
        let Some(k) = crate::trashtalk::parse_kill(line) else {
            return;
        };
        let teamkill = k.victim.starts_with("his teammate ");
        let victim_clean = k
            .victim
            .strip_prefix("his teammate ")
            .unwrap_or(&k.victim)
            .trim()
            .to_string();
        if victim_clean.is_empty() {
            return;
        }
        // Instant console.log row for the Killfeed page. The demo has the extra fields (assist,
        // death flags) but TF2 flushes its demo write buffer only every ~736 KB, so the page
        // uses these rows for the live tail and swaps them for the demo rows when it catches up.
        // A player-credited environment kill ("Name killed Victim with world.") IS a real kill:
        // the server's GetDeathScorer/CalcDominationAndRevenge credits that player, so it must
        // count for domination/revenge and reset the victim's counter. Only a pure World
        // killer ("World killed ...") is skipped.
        let est_flags = if !teamkill
            && !k.killer.trim().is_empty()
            && !k.killer.eq_ignore_ascii_case("world")
            && !victim_clean.eq_ignore_ascii_case("world")
        {
            let kn = crate::livefeed::clean_name(&k.killer);
            let vn = crate::livefeed::clean_name(&victim_clean);
            let ev = self.all_dom.on_kill(&kn, &vn);
            let mut f = 0u16;
            if self.all_dom.is_dominating(&kn, &vn) {
                f |= crate::livefeed::FLAG_DOMINATION;
            }
            if matches!(ev, Some(DomEvent::Revenge { .. })) {
                f |= crate::livefeed::FLAG_REVENGE;
            }
            f
        } else {
            0
        };
        let ck = crate::livefeed::ConsoleKill {
            at: chrono::Local::now().format("%H:%M:%S").to_string(),
            killer: crate::livefeed::clean_name(&k.killer),
            killer_class: crate::trashtalk::weapon_class(&k.weapon).unwrap_or(""),
            victim: crate::livefeed::clean_name(&victim_clean),
            weapon: crate::livefeed::pretty_weapon(&k.weapon),
            crit: k.crit,
            headshot: k.headshot,
            teamkill,
            est_flags,
        };
        if let Ok(mut s) = self.shared.lock() {
            s.console_kills.insert(0, ck);
            s.console_kills.truncate(crate::livefeed::MAX_ROWS);
        }
        if self.own_name.trim().is_empty() {
            return;
        }
        let own_kill = !teamkill
            && same_player_name(&k.killer, &self.own_name)
            && !same_player_name(&victim_clean, &self.own_name);
        let own_death = !teamkill && !own_kill && same_player_name(&victim_clean, &self.own_name);
        // Players tab ignore list: no auto killsay/deathsay/domination/revenge lines about an
        // ignored victim (own kill) or an ignored killer (own death). The killfeed page still
        // shows the fact; only our automatic chat output is skipped.
        let ignore_victim = own_kill && self.is_ignored_player(&victim_clean);
        let ignore_killer = own_death && self.is_ignored_player(&k.killer);
        if ignore_victim || ignore_killer {
            self.dbg(&format!(
                "ignore list: skipped auto line for own {} with {}",
                if own_kill { "kill" } else { "death" },
                if own_kill { victim_clean.as_str() } else { k.killer.as_str() }
            ));
            return;
        }
        // Domination tracking: TF2's own rule (server source: CalcDominationAndRevenge +
        // TrackKillStats) - 4 unanswered kills on the same victim starts a domination, the
        // dominated player killing their dominator earns revenge and clears it. Only the
        // local player's pairs matter here; team kills and pure "World killed ..." deaths
        // never count. A player-credited environment death ("Name killed Victim with world.")
        // DOES count: GetDeathScorer credits that player and CalcDominationAndRevenge runs for
        // them, so it must increment their count and reset the victim's counter (otherwise a
        // stale counter posts a false domination later).
        let world_killer = k.killer.trim().is_empty() || k.killer.eq_ignore_ascii_case("world");
        // Tracked names are clean_name()-normalised so the live killfeed keys match the
        // demo-flushed assist/exact-flag sync (which also uses clean_name).
        let me = crate::livefeed::clean_name(&self.own_name);
        let dom_victim = crate::livefeed::clean_name(&victim_clean);
        let dom_killer = crate::livefeed::clean_name(&k.killer);
        let dom_event = if (own_kill || own_death) && !teamkill && !world_killer {
            if own_kill {
                self.dom.on_kill(&me, &dom_victim)
            } else {
                self.dom.on_kill(&dom_killer, &me)
            }
        } else {
            None
        };
        if own_kill && self.kill_chat_active() {
            match &dom_event {
                Some(DomEvent::Domination { victim, .. }) => {
                    self.announce_domination(victim, "killfeed");
                    return;
                }
                Some(DomEvent::Revenge { former_dominator, .. }) => {
                    self.announce_revenge(former_dominator, "killfeed");
                    return;
                }
                _ => {}
            }
            let class = crate::trashtalk::weapon_class(&k.weapon);
            let crit_like = k.crit || k.headshot || crate::trashtalk::is_one_shot(&k.weapon);
            let headshot = (k.crit || k.headshot) && crate::trashtalk::is_headshot_weapon(&k.weapon);
            self.trash_burst.push(PendingKill {
                victim: victim_clean,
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
            // Group thresholds post immediately: 4+ kills in the burst, or 3+ kills with a
            // crit / one-shot in the mix. Otherwise the burst flushes on the next engine tick
            // (instant, like death say; see flush_trash_burst).
            let crit_any = self.trash_burst.iter().any(|k| k.crit_like);
            if self.trash_burst.len() >= 4 || (self.trash_burst.len() >= 3 && crit_any) {
                self.flush_trash_burst(Instant::now(), true);
            }
            return;
        }
        if own_death && !own_kill && (self.cfg.death_say || self.cfg.death_say_faces) {
            if self.death_say_last.elapsed() < Duration::from_millis(2500) {
                return;
            }
            self.death_say_last = Instant::now();
            let seq = self.death_say_seq;
            self.death_say_seq = seq.wrapping_add(1);
            let ch = Channel::from_str(&self.cfg.death_say_channel).unwrap_or(Channel::Public);
            if self.cfg.death_say_faces {
                let msg = crate::faces::death_line(seq);
                self.dbg(&format!(
                    "killfeed: you died to {} with {} -> death faces: {}",
                    k.killer, k.weapon, msg
                ));
                self.send_plain_message(&msg, ch);
            } else {
                let custom: Vec<String> = self
                    .cfg
                    .death_say_custom
                    .lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect();
                let msg = crate::deathsay::line_for(&k.killer, &k.weapon, seq, &custom);
                self.dbg(&format!(
                    "killfeed: you died to {} with {} -> death excuse: {}",
                    k.killer, k.weapon, msg
                ));
                self.send_plain_message(&msg, ch);
            }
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
    fn ignore_list_matches_names_and_steam_ids() {
        let mut names = HashMap::new();
        names.insert("U:1:11111".to_string(), "FriendPlayer".to_string());
        names.insert("U:1:22222".to_string(), "OtherPlayer".to_string());
        // Name matching ignores case, decoration and comments/blank lines.
        assert!(ignore_list_matches("# friends\n\n  friendplayer  ", "FriendPlayer", &names));
        assert!(ignore_list_matches("FriendPlayer", "friendPlayer\u{200b}", &names));
        // SteamID forms resolve through the learned SteamID → name map.
        assert!(ignore_list_matches("U:1:11111", "FriendPlayer", &names));
        assert!(ignore_list_matches("76561197960276839", "FriendPlayer", &names)); // 11111
        assert!(ignore_list_matches("STEAM_0:1:5555", "FriendPlayer", &names)); // 5555*2+1 = 11111
        // Non-matching / comment-only entries do not ignore anyone.
        assert!(!ignore_list_matches("SomeoneElse\nU:1:22222", "FriendPlayer", &names));
        assert!(!ignore_list_matches("# U:1:11111", "FriendPlayer", &names));
        assert!(!ignore_list_matches("", "FriendPlayer", &names));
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
