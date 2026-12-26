//! Live killfeed from TF2's own client POV demo recording.
//!
//! TF2's Demo Support writes `tf/demos/highlight_<date>_<time>.dem` continuously while a
//! match runs (a manual `record <name>` writes `<tf>/<name>.dem`). The file is streamed in
//! 16 KB chunks, so another process can re-read the growing file every second and parse every
//! complete packet; only the partial trailing packet at the cut is discarded (the parser
//! treats a truncated packet as the end of the file).
//!
//! What the console killfeed lacks is here: the game's real `player_death` fields - assister
//! names and `death_flags` (domination / assister-domination / revenge / assister-revenge /
//! feign death / Australium / purgatory), plus crit type and custom kill type (headshot,
//! backstab, decapitation). The demo header's `ticks`/`frames` stay 0 while recording and are
//! rewritten on stop, which is how the watcher tells the active recording from finished files.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use tf_demo_parser::demo::data::{DemoTick, UserInfo};
use tf_demo_parser::demo::gameevent_gen::GameEvent;
use tf_demo_parser::demo::header::Header;
use tf_demo_parser::demo::message::{Message, MessageType};
use tf_demo_parser::demo::packet::datatable::{ParseSendTable, ServerClass};
use tf_demo_parser::demo::packet::stringtable::StringTableEntry;
use tf_demo_parser::demo::parser::MessageHandler;
use tf_demo_parser::{Demo, DemoParser, ParserState};

use crate::engine::SharedState;

pub const FLAG_DOMINATION: u16 = 0x1;
pub const FLAG_ASSISTER_DOMINATION: u16 = 0x2;
pub const FLAG_REVENGE: u16 = 0x4;
pub const FLAG_ASSISTER_REVENGE: u16 = 0x8;
pub const FLAG_FIRST_BLOOD: u16 = 0x10;
pub const FLAG_FEIGN_DEATH: u16 = 0x20;
pub const FLAG_INTERRUPTED: u16 = 0x40;
pub const FLAG_GIBBED: u16 = 0x80;
pub const FLAG_PURGATORY: u16 = 0x100;
pub const FLAG_MINIBOSS: u16 = 0x200;
pub const FLAG_AUSTRALIUM: u16 = 0x400;

/// How many kills the UI keeps (newest first).
pub const MAX_ROWS: usize = 80;
/// How often the watcher re-checks the newest demo file.
const POLL: Duration = Duration::from_millis(700);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FeedStatus {
    #[default]
    Waiting,
    Live,
    Finished,
    Error,
}

#[derive(Debug, Clone, Default)]
pub struct KillRow {
    pub tick: u32,
    pub secs: f32,
    pub killer: String,
    pub killer_team: u8,
    pub killer_class: u8,
    pub victim: String,
    pub victim_team: u8,
    pub victim_class: u8,
    pub assister: Option<String>,
    pub assister_team: u8,
    pub weapon: String,
    pub flags: u16,
    pub crit: u16,
    pub custom: u16,
    pub silent: bool,
}

/// One kill from the instant console.log killfeed. The console line has no assist, death flags
/// or class - those exist only in the demo, which TF2 flushes from its write buffer in ~736 KB
/// chunks (tens of seconds behind). The killfeed page shows these live rows on top of the demo
/// rows until the demo catches up and replaces them with the full data.
#[derive(Debug, Clone, Default)]
pub struct ConsoleKill {
    /// Local wall-clock time the console.log line was seen ("HH:MM:SS").
    pub at: String,
    pub killer: String,
    /// Killer class guessed from the killing weapon (same table as trash talk).
    pub killer_class: &'static str,
    pub victim: String,
    pub weapon: String,
    pub crit: bool,
    pub headshot: bool,
    pub teamkill: bool,
    /// Killfeed-estimated domination/revenge flags (`FLAG_DOMINATION` / `FLAG_REVENGE`) from the
    /// 4-unanswered-kills rule - shown on LIVE rows until the demo's exact `death_flags` land.
    pub est_flags: u16,
}

/// A flushed demo kill fed back into the live domination tracker so assists (and exact
/// death_flags) that the console killfeed cannot see still count toward live predictions.
#[derive(Debug, Clone, Default)]
pub struct DemoDomSync {
    pub killer: String,
    pub victim: String,
    pub assister: Option<String>,
    pub flags: u16,
}

fn norm_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// How many console-killfeed rows are newer than the demo's newest kill. `console_newest_first`
/// and `demo_newest_first` are both newest-first; the console rows before the one matching the
/// demo's newest kill are the live tail waiting for TF2 to flush its demo buffer.
pub fn pending_console_kills(
    demo_newest_first: &[KillRow],
    console_newest_first: &[ConsoleKill],
) -> usize {
    if console_newest_first.is_empty() {
        return 0;
    }
    let Some(d0) = demo_newest_first.first() else {
        return console_newest_first.len();
    };
    let dk = norm_key(&d0.killer);
    let dv = norm_key(&d0.victim);
    for (i, c) in console_newest_first.iter().take(60).enumerate() {
        if norm_key(&c.killer) == dk && norm_key(&c.victim) == dv {
            return i;
        }
    }
    0
}

#[derive(Debug, Clone, Default)]
pub struct LiveFeed {
    pub status: FeedStatus,
    pub demo_name: String,
    pub map: String,
    /// The tf directory being watched (for the status line / empty state).
    pub dir: String,
    /// Newest first, at most `MAX_ROWS`.
    pub kills: Vec<KillRow>,
    /// Totals over the whole demo parsed so far.
    pub total_kills: usize,
    pub assists: usize,
    pub dom_events: usize,
    /// Kills skipped because they happened before the round went active (setup/waiting).
    pub preround_skipped: usize,
    pub bytes: u64,
    pub parse_ms: u32,
    pub updated_at: Option<Instant>,
    pub interval: f32,
    pub error: String,
    /// Player names + SteamIDs from the demo's userinfo table (for the Players tab aliases).
    pub players: Vec<DemoPlayer>,
}

impl LiveFeed {
    pub fn tick_secs(&self) -> f32 {
        if self.interval > 0.0 {
            self.interval
        } else {
            1.0 / 66.0
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Display helpers
// ---------------------------------------------------------------------------------------------

pub fn class_name(class: u8) -> &'static str {
    match class {
        1 => "Scout",
        2 => "Sniper",
        3 => "Soldier",
        4 => "Demoman",
        5 => "Medic",
        6 => "Heavy",
        7 => "Pyro",
        8 => "Spy",
        9 => "Engineer",
        _ => "",
    }
}

pub fn pretty_weapon(w: &str) -> String {
    let w = w.strip_prefix("tf_projectile_").unwrap_or(w);
    match w {
        "" => "unknown".into(),
        "worldspawn" => "world".into(),
        _ => w.replace('_', " "),
    }
}

/// Death flag badges, in the order the game sets them (`TF_DEATH_*` in tf_shareddefs.h).
pub fn flag_badges(flags: u16) -> Vec<&'static str> {
    let mut v = Vec::new();
    if flags & FLAG_DOMINATION != 0 {
        v.push("DOMINATION");
    }
    if flags & FLAG_ASSISTER_DOMINATION != 0 {
        v.push("ASSIST DOM");
    }
    if flags & FLAG_REVENGE != 0 {
        v.push("REVENGE");
    }
    if flags & FLAG_ASSISTER_REVENGE != 0 {
        v.push("ASSIST REV");
    }
    if flags & FLAG_FIRST_BLOOD != 0 {
        v.push("FIRST BLOOD");
    }
    if flags & FLAG_FEIGN_DEATH != 0 {
        v.push("FEIGN");
    }
    if flags & FLAG_PURGATORY != 0 {
        v.push("PURG");
    }
    if flags & FLAG_AUSTRALIUM != 0 {
        v.push("AUS");
    }
    v
}

/// Crit / custom-kill badges. `crit_type`: 0 none, 1 mini-crit, 2 full crit.
/// `custom_kill` values come from the `ETFDmgCustom` enum in tf_shareddefs.h.
pub fn crit_badges(crit: u16, custom: u16) -> Vec<&'static str> {
    let mut v = Vec::new();
    match custom {
        1 => v.push("HEADSHOT"),
        2 => v.push("BACKSTAB"),
        20 | 51 => v.push("DECAP"),
        _ => {}
    }
    match crit {
        1 => v.push("MINI-CRIT"),
        2 => v.push("CRIT"),
        _ => {}
    }
    v
}

/// Invisible format/tag characters some players put in their names. They render as tofu boxes
/// in egui's fonts and carry no readable meaning, so drop them for display.
pub fn clean_name(name: &str) -> String {
    let out: String = name
        .chars()
        .filter(|&c| {
            let cp = c as u32;
            !matches!(
                cp,
                0x200B..=0x200F
                    | 0x202A..=0x202E
                    | 0x2060..=0x206F
                    | 0xFEFF
                    | 0x00AD
                    | 0x180E
                    | 0xFE00..=0xFE0F
                    | 0xE0000..=0xE007F
            )
        })
        .collect();
    out.trim().to_string()
}

pub fn clock(secs: f32) -> String {
    let s = secs.max(0.0) as u32;
    format!("{:02}:{:02}", s / 60, s % 60)
}

// ---------------------------------------------------------------------------------------------
// Demo parsing
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct UserState {
    name: String,
    team: u8,
    class: u8,
    steam_id: String,
    /// Entity index of this player (matches CTFPlayerResource array slots).
    resource_slot: u32,
    /// Earlier names this user slot has shown (in-match renames / reconnects).
    aliases: Vec<String>,
}

impl UserState {
    fn observe_name(&mut self, raw: &str) {
        let n = raw.trim();
        if n.is_empty() || same_demo_name(&self.name, n) {
            return;
        }
        if !self.name.is_empty() && !self.aliases.iter().any(|a| same_demo_name(a, &self.name)) {
            self.aliases.push(self.name.clone());
        }
        self.name = n.to_string();
    }
}

fn same_demo_name(a: &str, b: &str) -> bool {
    let a = clean_name(a);
    let b = clean_name(b);
    !a.is_empty() && a.eq_ignore_ascii_case(&b)
}

#[derive(Debug)]
struct RawKill {
    tick: u32,
    attacker: u16,
    victim: u16,
    assister: u16,
    weapon: String,
    flags: u16,
    crit: u16,
    custom: u16,
    silent: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoundKind {
    /// `teamplay_round_start`: setup / pre-round begins.
    Start,
    /// `teamplay_round_active`: the round is live (setup is over).
    Active,
    /// `teamplay_round_win` / `teamplay_round_stalemate` / `*game_over`: round ended.
    End,
}

/// A player kill counts for the match feed / domination tracker only once the round is active.
/// Kills in the setup window after `teamplay_round_start` (and before the first round start
/// when waiting for players) are pre-round and are skipped. Post-round (humiliation) kills are
/// kept, matching TF2 which still counts them. If the demo started mid-round (no boundary
/// before the kill, first boundary is not a round start) the kill counts.
fn in_active_round(tick: u32, rounds: &[(u32, RoundKind)]) -> bool {
    let mut last: Option<RoundKind> = None;
    for &(t, kind) in rounds {
        if t <= tick {
            last = Some(kind);
        } else {
            break;
        }
    }
    match last {
        Some(RoundKind::Active) => true,
        Some(RoundKind::Start) => false,
        Some(RoundKind::End) => true,
        None => !matches!(rounds.first(), Some((_, RoundKind::Start))),
    }
}

/// Scoreboard values from the networked `tf_player_manager` (CTFPlayerResource) entity:
/// `m_iScore` is the frag/kill count, `m_iDeaths` deaths, `m_iTotalScore` score points.
/// These are the exact numbers the in-game scoreboard shows, including kills from before the
/// demo recording started. There is no networked assist count for other players.
#[derive(Debug, Default, Clone)]
struct ResourceSlot {
    score: Option<u32>,
    deaths: Option<u32>,
    total_score: Option<u32>,
    team: Option<u8>,
    class: Option<u8>,
}

#[derive(Debug, Default)]
struct DemoParserImpl {
    users: HashMap<u16, UserState>,
    raw: Vec<RawKill>,
    rounds: Vec<(u32, RoundKind)>,
    map: String,
    interval: f32,
    resource: HashMap<u32, ResourceSlot>,
    class_names: Vec<String>,
}

impl MessageHandler for DemoParserImpl {
    type Output = DemoParserImpl;

    fn does_handle(t: MessageType) -> bool {
        matches!(
            t,
            MessageType::GameEvent | MessageType::ServerInfo | MessageType::PacketEntities
        )
    }

    fn handle_header(&mut self, h: &Header) {
        if self.map.is_empty() {
            self.map = h.map.clone();
        }
    }

    fn handle_message(&mut self, m: &Message, tick: DemoTick, _s: &ParserState) {
        match m {
            Message::PacketEntities(pe) => {
                for ent in &pe.entities {
                    let Some(cname) = self.class_names.get(usize::from(ent.server_class)) else {
                        continue;
                    };
                    if cname != "CTFPlayerResource" {
                        continue;
                    }
                    for prop in ent.props(_s) {
                        let Some((table, name)) = prop.identifier.names() else {
                            continue;
                        };
                        let Ok(slot) = name.as_ref().parse::<u32>() else {
                            continue;
                        };
                        let Ok(val) = i64::try_from(&prop.value) else {
                            continue;
                        };
                        if val < 0 {
                            continue;
                        }
                        let val = val as u32;
                        let r = self.resource.entry(slot).or_default();
                        match table.as_ref() {
                            "m_iScore" => r.score = Some(val),
                            "m_iDeaths" => r.deaths = Some(val),
                            "m_iTotalScore" => r.total_score = Some(val),
                            "m_iTeam" => r.team = Some(val.min(255) as u8),
                            "m_iPlayerClass" => r.class = Some(val.min(255) as u8),
                            _ => {}
                        }
                    }
                }
            }
            Message::ServerInfo(si) => {
                if !si.map.is_empty() {
                    self.map = si.map.clone();
                }
                if si.interval_per_tick > 0.0 {
                    self.interval = si.interval_per_tick;
                }
            }
            Message::GameEvent(ge) => match &ge.event {
                GameEvent::PlayerDeath(d) => {
                    self.raw.push(RawKill {
                        tick: u32::from(tick),
                        attacker: d.attacker,
                        victim: d.user_id,
                        assister: d.assister,
                        weapon: d.weapon_log_class_name.to_string(),
                        flags: d.death_flags,
                        crit: d.crit_type,
                        custom: d.custom_kill,
                        silent: d.silent_kill,
                    });
                }
                GameEvent::PlayerTeam(t) => {
                    if t.disconnect {
                        self.users.remove(&t.user_id);
                    } else {
                        let u = self.users.entry(t.user_id).or_default();
                        u.team = t.team;
                        let n = t.name.to_string();
                        if !n.is_empty() {
                            u.observe_name(&n);
                        }
                    }
                }
                GameEvent::PlayerSpawn(s) => {
                    let u = self.users.entry(s.user_id).or_default();
                    u.team = s.team as u8;
                    u.class = s.class as u8;
                }
                GameEvent::TeamPlayRoundStart(_) => {
                    self.rounds.push((u32::from(tick), RoundKind::Start));
                }
                GameEvent::TeamPlayRoundActive(_) => {
                    self.rounds.push((u32::from(tick), RoundKind::Active));
                }
                GameEvent::TeamPlayRoundWin(_)
                | GameEvent::TeamPlayRoundStalemate(_)
                | GameEvent::TfGameOver(_)
                | GameEvent::TeamPlayGameOver(_) => {
                    self.rounds.push((u32::from(tick), RoundKind::End));
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn handle_string_entry(
        &mut self,
        table: &str,
        index: usize,
        entry: &StringTableEntry,
        _s: &ParserState,
    ) {
        if table == "userinfo" {
            if let Ok(Some(ui)) = UserInfo::parse_from_string_table(
                index as u16,
                entry.text.as_deref(),
                entry.extra_data.as_ref().map(|d| d.data.clone()),
            ) {
                let uid: u16 = ui.player_info.user_id.into();
                let u = self.users.entry(uid).or_default();
                u.resource_slot = u32::from(ui.entity_id);
                if !ui.player_info.steam_id.is_empty() {
                    u.steam_id = ui.player_info.steam_id.clone();
                }
                if !ui.player_info.name.is_empty() {
                    u.observe_name(&ui.player_info.name);
                }
            }
        }
    }

    fn handle_data_tables(
        &mut self,
        _parse_tables: &[ParseSendTable],
        server_classes: &[ServerClass],
        _s: &ParserState,
    ) {
        self.class_names = server_classes
            .iter()
            .map(|c| c.name.as_ref().to_string())
            .collect();
    }

    fn into_output(self, _s: &ParserState) -> Self::Output {
        self
    }
}

/// A player slot from the demo's userinfo string table, with every name seen for that
/// SteamID during the parsed demo (renames show up as aliases).
#[derive(Debug, Clone, Default)]
pub struct DemoPlayer {
    pub name: String,
    pub steam_id: String,
    pub aliases: Vec<String>,
    pub team: u8,
    pub class: u8,
    /// Frags/kills, deaths and score points from CTFPlayerResource when available (exact
    /// scoreboard values); otherwise counted from this demo's player_death events.
    pub kills: u32,
    pub deaths: u32,
    pub score: u32,
    pub assists: u32,
    pub exact: bool,
}

#[derive(Debug, Default, Clone)]
pub struct ParsedDemo {
    pub map: String,
    pub interval: f32,
    pub kills: Vec<KillRow>,
    pub total_kills: usize,
    pub assists: usize,
    pub dom_events: usize,
    pub preround_skipped: usize,
    pub players: Vec<DemoPlayer>,
}

fn is_player_id(id: u16) -> bool {
    id != 0 && id < 16 * 1024
}

/// Parses a complete or still-growing demo buffer. A truncated trailing packet simply ends the
/// parse (the stream layer reports it as incomplete), so events up to the cut are returned.
pub fn parse_demo(bytes: &[u8]) -> Result<ParsedDemo, String> {
    let demo = Demo::new(bytes);
    let parser = DemoParser::new_with_analyser(demo.get_stream(), DemoParserImpl::default());
    let (_header, p) = parser.parse().map_err(|e| format!("{e:?}"))?;
    let interval = if p.interval > 0.0 { p.interval } else { 1.0 / 66.0 };
    let mut rounds = p.rounds.clone();
    rounds.sort_by_key(|(t, _)| *t);
    let mut rows = Vec::with_capacity(p.raw.len());
    let mut assists = 0usize;
    let mut dom_events = 0usize;
    let mut preround_skipped = 0usize;
    for k in &p.raw {
        if !in_active_round(k.tick, &rounds) {
            preround_skipped += 1;
            continue;
        }
        let killer_u = p.users.get(&k.attacker);
        let victim_u = p.users.get(&k.victim);
        let killer = if is_player_id(k.attacker) {
            killer_u
                .map(|u| clean_name(&u.name))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| format!("Player {}", k.attacker))
        } else {
            "World".into()
        };
        let victim = victim_u
            .map(|u| clean_name(&u.name))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| format!("Player {}", k.victim));
        let assister = if is_player_id(k.assister) {
            assists += 1;
            Some(
                p.users
                    .get(&k.assister)
                    .map(|u| clean_name(&u.name))
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| format!("Player {}", k.assister)),
            )
        } else {
            None
        };
        if k.flags & 0xF != 0 {
            dom_events += 1;
        }
        rows.push(KillRow {
            tick: k.tick,
            secs: k.tick as f32 * interval,
            killer,
            killer_team: killer_u.map(|u| u.team).unwrap_or(0),
            killer_class: if is_player_id(k.attacker) { killer_u.map(|u| u.class).unwrap_or(0) } else { 0 },
            victim,
            victim_team: victim_u.map(|u| u.team).unwrap_or(0),
            victim_class: victim_u.map(|u| u.class).unwrap_or(0),
            assister_team: p.users.get(&k.assister).map(|u| u.team).unwrap_or(0),
            assister,
            weapon: pretty_weapon(&k.weapon),
            flags: k.flags,
            crit: k.crit,
            custom: k.custom,
            silent: k.silent,
        });
    }
    let total_kills = rows.len();
    rows.reverse(); // newest first
    rows.truncate(MAX_ROWS);

    // Player names for the Players tab / `/aliases`: aggregate every name each SteamID has
    // shown in this demo (slot aliases + logname changes), newest observation last.
    // Per-player K/D/A from every real death event (feign deaths are not deaths/kills).
    let mut k_cnt: HashMap<u16, u32> = HashMap::new();
    let mut d_cnt: HashMap<u16, u32> = HashMap::new();
    let mut a_cnt: HashMap<u16, u32> = HashMap::new();
    for k in &p.raw {
        if k.flags & FLAG_FEIGN_DEATH != 0 {
            continue;
        }
        if is_player_id(k.attacker) && k.attacker != k.victim {
            *k_cnt.entry(k.attacker).or_default() += 1;
        }
        if is_player_id(k.victim) {
            *d_cnt.entry(k.victim).or_default() += 1;
        }
        if is_player_id(k.assister) && k.assister != k.attacker && k.assister != k.victim {
            *a_cnt.entry(k.assister).or_default() += 1;
        }
    }
    let mut by_sid: HashMap<String, DemoPlayer> = HashMap::new();
    for (&uid, u) in &p.users {
        if u.name.is_empty() {
            continue;
        }
        let key = if u.steam_id.is_empty() {
            format!("name:{}", clean_name(&u.name).to_ascii_lowercase())
        } else {
            u.steam_id.clone()
        };
        let dp = by_sid.entry(key).or_default();
        dp.steam_id = u.steam_id.clone();
        let res = p.resource.get(&u.resource_slot);
        if let Some(r) = res {
            if let Some(k) = r.score {
                dp.kills = dp.kills.max(k);
                dp.exact = true;
            }
            if let Some(d) = r.deaths {
                dp.deaths = dp.deaths.max(d);
                dp.exact = true;
            }
            if let Some(sc) = r.total_score {
                dp.score = dp.score.max(sc);
                dp.exact = true;
            }
            if let Some(t) = r.team {
                dp.team = t;
            } else {
                dp.team = u.team;
            }
            if let Some(c) = r.class {
                dp.class = c;
            } else {
                dp.class = u.class;
            }
        } else {
            dp.team = u.team;
            dp.class = u.class;
            if !dp.exact {
                dp.kills = dp.kills.saturating_add(*k_cnt.get(&uid).unwrap_or(&0));
                dp.deaths = dp.deaths.saturating_add(*d_cnt.get(&uid).unwrap_or(&0));
            }
        }
        dp.assists = dp.assists.saturating_add(*a_cnt.get(&uid).unwrap_or(&0));
        for n in u.aliases.iter().chain(std::iter::once(&u.name)) {
            let cn = clean_name(n);
            if cn.is_empty() {
                continue;
            }
            if dp.name.is_empty() {
                dp.name = cn;
            } else if !dp.name.eq_ignore_ascii_case(&cn) && !dp.aliases.iter().any(|a| a.eq_ignore_ascii_case(&cn)) {
                dp.aliases.push(dp.name.clone());
                dp.name = cn;
            }
        }
    }
    let mut players: Vec<DemoPlayer> = by_sid.into_values().filter(|p| !p.name.is_empty()).collect();
    players.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));

    Ok(ParsedDemo { map: p.map, interval, kills: rows, total_kills, assists, dom_events, preround_skipped, players })
}

// ---------------------------------------------------------------------------------------------
// Demo file discovery (mirrors tf2-demo-analyser's active-recording check)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemoHeaderInfo {
    pub active: bool,
    pub map: String,
    pub size: u64,
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).to_string()
}

/// Reads the 1072-byte HL2DEMO header: legal only once the file has at least one header
/// (`size >= 1072`); `ticks == 0 && frames == 0` means the recording is still running.
pub fn read_demo_header(path: &Path) -> Option<DemoHeaderInfo> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() < 1072 {
        return None;
    }
    let mut f = File::open(path).ok()?;
    let mut buf = [0u8; 1072];
    f.read_exact(&mut buf).ok()?;
    if buf[..8] != b"HL2DEMO\0"[..] {
        return None;
    }
    let ticks = i32::from_le_bytes([buf[1060], buf[1061], buf[1062], buf[1063]]);
    let frames = i32::from_le_bytes([buf[1064], buf[1065], buf[1066], buf[1067]]);
    let map = cstr(&buf[536..796]);
    Some(DemoHeaderInfo { active: ticks == 0 && frames == 0, map, size: meta.len() })
}

/// Finds the demo to watch: the newest actively-recording `.dem` in `tf/demos` or `tf/`
/// (`highlight_*.dem` from Demo Support, or a manual `record` file). If nothing is recording,
/// falls back to the newest recently-finished file so the last match stays on screen.
pub fn find_demo(tf_dir: &Path) -> Option<(PathBuf, DemoHeaderInfo)> {
    let mut cands: Vec<(PathBuf, SystemTime)> = Vec::new();
    for dir in [tf_dir.join("demos"), tf_dir.to_path_buf()] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for ent in rd.flatten() {
            let p = ent.path();
            if !p.is_file() {
                continue;
            }
            let is_dem = p
                .extension()
                .map(|e| e.eq_ignore_ascii_case("dem"))
                .unwrap_or(false);
            if !is_dem {
                continue;
            }
            let mt = ent.metadata().ok().and_then(|m| m.modified().ok()).unwrap_or(SystemTime::UNIX_EPOCH);
            cands.push((p, mt));
        }
    }
    // newest first; a few extra candidates cover the 0-byte / header-not-yet-flushed moment
    cands.sort_by(|a, b| b.1.cmp(&a.1));
    cands.truncate(24);
    let mut newest_finished: Option<(PathBuf, DemoHeaderInfo, SystemTime)> = None;
    for (p, mt) in cands {
        let Some(info) = read_demo_header(&p) else { continue };
        if info.active {
            return Some((p, info));
        }
        if newest_finished.is_none() {
            newest_finished = Some((p, info, mt));
        }
    }
    if let Some((p, info, mt)) = newest_finished {
        if mt.elapsed().map(|d| d.as_secs() <= 300).unwrap_or(true) {
            return Some((p, info));
        }
    }
    None
}

/// Starts the background watcher that keeps `shared.live_feed` up to date.
pub fn spawn_watcher(tf_dir: Arc<Mutex<PathBuf>>, shared: Arc<Mutex<SharedState>>) {
    let _ = thread::Builder::new().name("livefeed".into()).spawn(move || {
        crate::sys::lower_current_thread_priority();
        let mut cur = LiveFeed::default();
        let mut last_key: Option<(PathBuf, u64, Option<SystemTime>)> = None;
        let mut synced_kills: usize = 0;

        loop {
            thread::sleep(POLL);
            let dir = match tf_dir.lock() {
                Ok(g) => g.clone(),
                Err(p) => p.into_inner().clone(),
            };
            if dir.as_os_str().is_empty() {
                continue;
            }
            let Some((path, info)) = find_demo(&dir) else {
                if cur.status != FeedStatus::Waiting {
                    cur = LiveFeed { dir: dir.to_string_lossy().to_string(), ..Default::default() };
                    last_key = None;
                    if let Ok(mut s) = shared.lock() {
                        s.live_feed = cur.clone();
                    }
                }
                continue;
            };
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let meta = std::fs::metadata(&path).ok();
            let key = (
                path.clone(),
                meta.as_ref().map(|m| m.len()).unwrap_or(0),
                meta.as_ref().and_then(|m| m.modified().ok()),
            );
            let path_changed = cur.demo_name != name;
            if path_changed {
                cur = LiveFeed { demo_name: name.clone(), map: info.map.clone(), ..Default::default() };
                synced_kills = 0;
            }
            let changed = last_key.as_ref() != Some(&key);
            let mut push = path_changed;
            if changed && info.size > 0 {
                let t0 = Instant::now();
                match std::fs::read(&path) {
                    Ok(bytes) => match parse_demo(&bytes) {
                        Ok(p) => {
                            // Newly flushed kills: hand their assister/exact flags to the engine so
                            // assists count toward the live domination tracker from now on.
                            let new_n = p.total_kills.saturating_sub(synced_kills);
                            if new_n > 0 {
                                let mut batch: Vec<DemoDomSync> = p
                                    .kills
                                    .iter()
                                    .take(new_n)
                                    .rev()
                                    .map(|k| DemoDomSync {
                                        killer: k.killer.clone(),
                                        victim: k.victim.clone(),
                                        assister: k.assister.clone(),
                                        flags: k.flags,
                                    })
                                    .collect();
                                batch.retain(|d| {
                                    !d.killer.eq_ignore_ascii_case("World")
                                        && !d.killer.is_empty()
                                        && !d.victim.is_empty()
                                });
                                synced_kills = p.total_kills;
                                if let Ok(mut s) = shared.lock() {
                                    s.demo_dom_sync.extend(batch);
                                    if s.demo_dom_sync.len() > 400 {
                                        let drop_n = s.demo_dom_sync.len() - 400;
                                        s.demo_dom_sync.drain(0..drop_n);
                                    }
                                }
                            }
                            cur.map = if p.map.is_empty() { info.map.clone() } else { p.map };
                            cur.interval = p.interval;
                            cur.kills = p.kills;
                            cur.total_kills = p.total_kills;
                            cur.assists = p.assists;
                            cur.players = p.players;
                            cur.dom_events = p.dom_events;
                            cur.preround_skipped = p.preround_skipped;
                            cur.bytes = bytes.len() as u64;
                            cur.parse_ms = t0.elapsed().as_millis() as u32;
                            cur.updated_at = Some(Instant::now());
                            cur.error.clear();
                            push = true;
                        }
                        Err(e) => {
                            cur.status = FeedStatus::Error;
                            cur.error = format!("demo parse: {e}");
                            push = true;
                        }
                    },
                    Err(e) => {
                        // TF2 may briefly lock the file; keep the last good feed and retry.
                        cur.error = format!("demo read: {e}");
                        push = true;
                    }
                }
                last_key = Some(key);
            }
            if cur.status != FeedStatus::Error {
                let st = if info.active { FeedStatus::Live } else { FeedStatus::Finished };
                if cur.status != st {
                    cur.status = st;
                    push = true;
                }
            }
            cur.dir = dir.to_string_lossy().to_string();
            if push {
                if let Ok(mut s) = shared.lock() {
                    s.live_feed = cur.clone();
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_map_to_badges() {
        assert_eq!(flag_badges(0), Vec::<&str>::new());
        assert_eq!(flag_badges(FLAG_DOMINATION), vec!["DOMINATION"]);
        assert_eq!(
            flag_badges(FLAG_DOMINATION | FLAG_AUSTRALIUM),
            vec!["DOMINATION", "AUS"]
        );
        assert_eq!(
            flag_badges(FLAG_ASSISTER_DOMINATION | FLAG_REVENGE | FLAG_FEIGN_DEATH),
            vec!["ASSIST DOM", "REVENGE", "FEIGN"]
        );
        assert_eq!(
            flag_badges(FLAG_ASSISTER_REVENGE | FLAG_PURGATORY),
            vec!["ASSIST REV", "PURG"]
        );
    }

    #[test]
    fn crit_and_custom_badges() {
        assert_eq!(crit_badges(0, 0), Vec::<&str>::new());
        assert_eq!(crit_badges(2, 0), vec!["CRIT"]);
        assert_eq!(crit_badges(1, 1), vec!["HEADSHOT", "MINI-CRIT"]);
        assert_eq!(crit_badges(0, 2), vec!["BACKSTAB"]);
        assert_eq!(crit_badges(0, 20), vec!["DECAP"]);
        // 11 is penetrate-team, not a headshot (ETFDmgCustom)
        assert_eq!(crit_badges(0, 11), Vec::<&str>::new());
    }

    #[test]
    fn invisible_name_characters_are_stripped() {
        assert_eq!(clean_name("Alice"), "Alice");
        assert_eq!(clean_name("\u{200B}\u{FEFF}Bob\u{2060}"), "Bob");
        assert_eq!(clean_name("\u{E0021}\u{E0022}"), "");
        assert_eq!(clean_name("  Ivan  "), "Ivan");
    }

    #[test]
    fn preround_kills_are_not_in_active_round() {
        let rounds = [
            (100u32, RoundKind::Start),
            (200, RoundKind::Active),
            (900, RoundKind::End),
            (1000, RoundKind::Start),
            (1100, RoundKind::Active),
        ];
        assert!(!in_active_round(50, &rounds)); // waiting before first round start
        assert!(!in_active_round(150, &rounds)); // setup after round start
        assert!(in_active_round(200, &rounds)); // active
        assert!(in_active_round(850, &rounds)); // still active
        assert!(in_active_round(950, &rounds)); // post-round/humiliation kept
        assert!(!in_active_round(1050, &rounds)); // next round setup skipped
        assert!(in_active_round(1150, &rounds));
        // Demo started mid-round: no earlier boundary, first boundary is a win -> keep.
        assert!(in_active_round(50, &[(900, RoundKind::End)]));
        // Demo started during waiting before the first round.
        assert!(!in_active_round(50, &[(900, RoundKind::Start)]));
    }

    #[test]
    fn console_tail_is_newer_than_demo_newest() {
        let demo = vec![KillRow { killer: "Alice".into(), victim: "Bob".into(), ..Default::default() }];
        let ck = |k: &str, v: &str| ConsoleKill { killer: k.into(), victim: v.into(), ..Default::default() };
        // newest first: two people died after Alice -> Bob (demo's newest)
        let console = vec![ck("Cara", "Dan"), ck("Eve", "Finn"), ck("Alice", "Bob"), ck("Old", "Kill")];
        assert_eq!(pending_console_kills(&demo, &console), 2);
        // demo has nothing -> every console kill is pending
        assert_eq!(pending_console_kills(&[], &console), 4);
        // console empty -> none
        assert_eq!(pending_console_kills(&demo, &[]), 0);
        // no matching demo kill -> no pending rows (avoid duplicates)
        let other = vec![KillRow { killer: "Zed".into(), victim: "Yan".into(), ..Default::default() }];
        assert_eq!(pending_console_kills(&other, &console), 0);
    }

    #[test]
    fn weapon_and_class_labels() {
        assert_eq!(pretty_weapon("tf_projectile_rocket"), "rocket");
        assert_eq!(pretty_weapon("obj_sentrygun"), "obj sentrygun");
        assert_eq!(pretty_weapon("worldspawn"), "world");
        assert_eq!(pretty_weapon(""), "unknown");
        assert_eq!(class_name(2), "Sniper");
        assert_eq!(class_name(9), "Engineer");
        assert_eq!(class_name(0), "");
        assert_eq!(clock(75.4), "01:15");
    }

    #[test]
    fn header_requires_enough_bytes_and_magic() {
        let dir = std::env::temp_dir().join(format!("tf2ct_livefeed_hdr_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("a.dem");
        // too small
        std::fs::write(&p, b"HL2DEMO\0short").unwrap();
        assert!(read_demo_header(&p).is_none());
        // bad magic
        let mut buf = vec![0u8; 1072];
        std::fs::write(&p, &buf).unwrap();
        assert!(read_demo_header(&p).is_none());
        // active header (ticks=frames=0) with map name
        buf[..8].copy_from_slice(b"HL2DEMO\0");
        buf[536..536 + 13].copy_from_slice(b"plr_hightower");
        std::fs::write(&p, &buf).unwrap();
        let info = read_demo_header(&p).unwrap();
        assert!(info.active);
        assert_eq!(info.map, "plr_hightower");
        // finished header
        buf[1060..1064].copy_from_slice(&123i32.to_le_bytes());
        buf[1064..1068].copy_from_slice(&120i32.to_le_bytes());
        std::fs::write(&p, &buf).unwrap();
        assert!(!read_demo_header(&p).unwrap().active);
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn empty_or_garbage_demo_is_not_a_valid_recording() {
        assert!(parse_demo(b"").is_err());
        assert!(parse_demo(&[0u8; 200]).is_err());
    }

    #[test]
    fn find_demo_prefers_active_recording() {
        let dir = std::env::temp_dir().join(format!("tf2ct_livefeed_find_{}", std::process::id()));
        let demos = dir.join("demos");
        let _ = std::fs::create_dir_all(&demos);
        let finished = demos.join("highlight_old.dem");
        let active = demos.join("highlight_new.dem");
        let mut h = vec![0u8; 1072];
        h[..8].copy_from_slice(b"HL2DEMO\0");
        h[536..536 + 5].copy_from_slice(b"ctf_w");
        let mut fin = h.clone();
        fin[1060..1064].copy_from_slice(&10i32.to_le_bytes());
        fin[1064..1068].copy_from_slice(&10i32.to_le_bytes());
        std::fs::write(&finished, &fin).unwrap();
        std::fs::write(&active, &h).unwrap();
        // make the active one older so only the active-header rule picks it
        let old = SystemTime::now() - Duration::from_secs(30);
        let _ = filetime_set(&finished, old);
        let (p, info) = find_demo(&dir).expect("active recording");
        assert_eq!(p, active);
        assert!(info.active);
        let _ = std::fs::remove_file(&finished);
        let _ = std::fs::remove_file(&active);
        let _ = std::fs::remove_dir(&demos);
        let _ = std::fs::remove_dir(&dir);
    }

    // std has no file-mtime setter; use a tiny best-effort no-op on non-unix, real on unix.
    fn filetime_set(path: &Path, t: SystemTime) -> std::io::Result<()> {
        let f = std::fs::OpenOptions::new().write(true).open(path)?;
        f.set_modified(t)
    }
}
