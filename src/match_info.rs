//! Live server/match info for the Server tab.
//!
//! Everything here is parsed from data the companion already receives without any cheats:
//!   * `status` blocks printed to console.log (server header + player rows)
//!   * RCON replies to `tf_lobby_debug` (GC lobby: member SteamIDs + team assignments)
//!   * RCON replies to `getpos` (local player position/angles; velocity is derived)
//!   * killfeed lines from console.log (weapons + implied class of the local player)
//!   * always-on objective / auto-balance console lines
//!
//! Nothing in this module touches the network or game memory.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

fn clean_text(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

/// Server header lines from a `status` block (each line is parsed on its own because the
/// console.log copies of a status block can arrive interleaved).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ServerInfo {
    pub hostname: String,
    pub map: String,
    pub tags: String,
    pub players: String,
    pub version: String,
}

impl ServerInfo {
    /// Feeds one console.log line. Returns true when the line was a server header line.
    pub fn apply_line(&mut self, line: &str) -> bool {
        let l = line.trim();
        if let Some(v) = l.strip_prefix("hostname:") {
            let v = clean_text(v);
            if !v.is_empty() {
                self.hostname = v;
            }
            return true;
        }
        if let Some(v) = l.strip_prefix("version :") {
            self.version = clean_text(v);
            return true;
        }
        if let Some(v) = l.strip_prefix("tags    :") {
            self.tags = clean_text(v);
            return true;
        }
        if let Some(v) = l.strip_prefix("players :") {
            self.players = clean_text(v);
            return true;
        }
        if let Some(v) = l.strip_prefix("map     :") {
            let v = v.trim();
            if let Some(name) = v.split_whitespace().next() {
                if !name.is_empty() {
                    self.map = name.to_string();
                }
            }
            return true;
        }
        false
    }
}

/// One row of the `status` player list:
///   `#    218 "Player Name"  [U:1:123456]  02:41  53  0 active`
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatusRow {
    pub userid: String,
    pub name: String,
    pub sid: String,
    pub connected: String,
    pub ping: String,
    pub loss: String,
    pub state: String,
}

pub fn parse_player_row(line: &str) -> Option<StatusRow> {
    let l = line.trim();
    let rest = l.strip_prefix('#')?.trim_start();
    let q1 = rest.find('"')?;
    let userid = rest[..q1].trim();
    if userid.is_empty() || !userid.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let after_q = &rest[q1 + 1..];
    let q2 = after_q.find('"')?;
    let name = clean_text(&after_q[..q2]);
    if name.is_empty() {
        return None;
    }
    let after = &after_q[q2 + 1..];
    let b1 = after.find("[U:1:")?;
    let after2 = &after[b1 + "[U:1:".len()..];
    let b2 = after2.find(']')?;
    let account = &after2[..b2];
    if account.is_empty() || !account.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let tail: Vec<&str> = after2[b2 + 1..].split_whitespace().collect();
    Some(StatusRow {
        userid: userid.to_string(),
        name,
        sid: format!("U:1:{account}"),
        connected: tail.first().copied().unwrap_or("").to_string(),
        ping: tail.get(1).copied().unwrap_or("").to_string(),
        loss: tail.get(2).copied().unwrap_or("").to_string(),
        state: tail.get(3).copied().unwrap_or("").to_string(),
    })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LobbyMember {
    pub sid: String,
    pub team: String,
    pub pending: bool,
}

/// Parsed `tf_lobby_debug` reply.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LobbyInfo {
    pub id: String,
    pub pending: u32,
    pub members: Vec<LobbyMember>,
}

/// Parses the RCON reply of `tf_lobby_debug`:
///   `CTFLobbyShared: ID:0002955d95652fe7  24 member(s), 0 pending`
///   `  Member[15] [U:1:123]  team = TF_GC_TEAM_INVADERS  type = MATCH_PLAYER`
pub fn parse_lobby_debug(text: &str) -> Option<LobbyInfo> {
    let mut info = LobbyInfo::default();
    let mut saw_header = false;
    for raw in text.lines() {
        let l = raw.trim().trim_start_matches('\u{feff}');
        if let Some(rest) = l.strip_prefix("CTFLobbyShared: ID:") {
            let mut it = rest.split_whitespace();
            let id = it.next().unwrap_or("").to_string();
            info.id = id;
            let rest_after = rest.trim_start_matches(info.id.as_str());
            let mut nums = rest_after
                .split(|c: char| !c.is_ascii_digit())
                .filter(|w| !w.is_empty());
            let _members: u32 = nums.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            info.pending = nums.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            saw_header = true;
            continue;
        }
        if l.starts_with("Member[") || l.starts_with("Pending[") {
            let pending = l.starts_with("Pending[");
            let Some(b1) = l.find("[U:1:") else { continue };
            let after = &l[b1 + "[U:1:".len()..];
            let Some(b2) = after.find(']') else { continue };
            let account = &after[..b2];
            if account.is_empty() || !account.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let team = l
                .find("team = ")
                .and_then(|i| l[i + "team = ".len()..].split_whitespace().next())
                .unwrap_or("")
                .to_string();
            info.members.push(LobbyMember {
                sid: format!("U:1:{account}"),
                team,
                pending,
            });
        }
    }
    if saw_header || !info.members.is_empty() {
        Some(info)
    } else {
        None
    }
}

/// `TF_GC_TEAM_DEFENDERS` -> "Defenders", `TF_GC_TEAM_INVADERS` -> "Invaders".
pub fn team_label(team: &str) -> String {
    match team.trim() {
        "TF_GC_TEAM_DEFENDERS" => "Defenders".to_string(),
        "TF_GC_TEAM_INVADERS" => "Invaders".to_string(),
        "TF_GC_TEAM_BROADCAST_ONLY" => "Broadcast".to_string(),
        "TF_GC_TEAM_PLAYER_POOL" => "Player pool".to_string(),
        "TF_GC_TEAM_NOTEAM" => "No team".to_string(),
        "" => String::new(),
        other => other
            .strip_prefix("TF_GC_TEAM_")
            .unwrap_or(other)
            .to_ascii_lowercase(),
    }
}

/// Parses a `getpos` RCON reply into (position, angles).
///   `setang 10.68 -81.03 0.00` / `setpos 1337.30 1664.95 223.03;`
pub fn parse_getpos(text: &str) -> Option<([f64; 3], [f64; 3])> {
    fn xyz(rest: &str) -> Option<[f64; 3]> {
        let nums: Vec<f64> = rest
            .trim()
            .trim_end_matches(';')
            .split_whitespace()
            .filter_map(|t| t.parse::<f64>().ok())
            .collect();
        if nums.len() >= 3 {
            Some([nums[0], nums[1], nums[2]])
        } else {
            None
        }
    }
    let mut pos = None;
    let mut ang = None;
    for raw in text.lines() {
        let l = raw.trim().trim_start_matches('\u{feff}');
        if let Some(rest) = l.strip_prefix("setpos ") {
            pos = xyz(rest);
        } else if let Some(rest) = l.strip_prefix("setang ") {
            ang = xyz(rest);
        }
    }
    match (pos, ang) {
        (Some(p), Some(a)) => Some((p, a)),
        (Some(p), None) => Some((p, [0.0, 0.0, 0.0])),
        _ => None,
    }
}

/// Velocity between two sampled eye positions: (2D speed, 3D speed, vertical speed) in u/s.
pub fn speed_from(prev: [f64; 3], cur: [f64; 3], dt_s: f64) -> (f32, f32, f32) {
    if !(dt_s > 0.0005) || !dt_s.is_finite() {
        return (0.0, 0.0, 0.0);
    }
    let dx = cur[0] - prev[0];
    let dy = cur[1] - prev[1];
    let dz = cur[2] - prev[2];
    let v2 = (dx * dx + dy * dy).sqrt() / dt_s;
    let v3 = (dx * dx + dy * dy + dz * dz).sqrt() / dt_s;
    (v2 as f32, v3 as f32, (dz / dt_s) as f32)
}

/// Human-readable weapon name from a killfeed logname.
pub fn weapon_label(weapon: &str) -> String {
    let w = weapon.trim().to_ascii_lowercase();
    if w.is_empty() {
        return "unknown".to_string();
    }
    let rules: &[(&[&str], &str)] = &[
        (&["market_gardener"], "Market Gardener"),
        (&["scattergun"], "Scattergun"),
        (&["soda_popper"], "Soda Popper"),
        (&["force_a_nature", "force-a-nature"], "Force-A-Nature"),
        (&["short_stop"], "Shortstop"),
        (&["back_scatter"], "Back Scatter"),
        (&["baby_face"], "Baby Face's Blaster"),
        (&["direct_hit", "directhit"], "Direct Hit"),
        (&["blackbox", "black_box"], "Black Box"),
        (&["beggars"], "Beggar's Bazooka"),
        (&["liberty_launcher"], "Liberty Launcher"),
        (&["cow_mangler"], "Cow Mangler 5000"),
        (&["reserve_shooter"], "Reserve Shooter"),
        (&["rocket"], "Rocket Launcher"),
        (&["degreaser"], "Degreaser"),
        (&["backburner"], "Backburner"),
        (&["phlog"], "Phlogistinator"),
        (&["dragons_fury"], "Dragon's Fury"),
        (&["flame"], "Flamethrower"),
        (&["scorch"], "Scorch Shot"),
        (&["flare"], "Flare Gun"),
        (&["iron_bomber"], "Iron Bomber"),
        (&["loch"], "Loch-n-Load"),
        (&["sticky", "pipe_remote"], "Stickybomb Launcher"),
        (&["pipe"], "Grenade Launcher"),
        (&["eyelander"], "Eyelander"),
        (&["skullcutter"], "Scotsman's Skullcutter"),
        (&["claymore"], "Claymore"),
        (&["sword"], "Sword"),
        (&["tomislav"], "Tomislav"),
        (&["natascha"], "Natascha"),
        (&["brass_beast"], "Brass Beast"),
        (&["minigun"], "Minigun"),
        (&["sentry"], "Sentry Gun"),
        (&["gunslinger"], "Gunslinger"),
        (&["wrench"], "Wrench"),
        (&["jag"], "Jag"),
        (&["crusaders", "crossbow"], "Crusader's Crossbow"),
        (&["syringe"], "Syringe Gun"),
        (&["ubersaw"], "Ubersaw"),
        (&["bonesaw"], "Bonesaw"),
        (&["the_classic", "classic"], "The Classic"),
        (&["sniper_rifle", "sniperrifle"], "Sniper Rifle"),
        (&["huntsman", "arrow"], "Huntsman"),
        (&["machina"], "Machina"),
        (&["kukri"], "Kukri"),
        (&["jarate", "jar"], "Jarate"),
        (&["kunai"], "Kunai"),
        (&["spy_cicle"], "Spy-cicle"),
        (&["knife"], "Knife"),
        (&["ambassador"], "Ambassador"),
        (&["revolver"], "Revolver"),
        (&["frying_pan", "fryingpan"], "Frying Pan"),
        (&["sandman"], "Sandman"),
        (&["cleaver"], "Flying Guillotine"),
        (&["wrap_assassin"], "Wrap Assassin"),
        (&["boston_basher"], "Boston Basher"),
        (&["candy_cane"], "Candy Cane"),
        (&["sun_stick"], "Sun-on-a-Stick"),
        (&["bat"], "Bat"),
        (&["bottle"], "Bottle"),
        (&["world"], "World"),
        (&["fall"], "Fall"),
    ];
    for (keys, pretty) in rules {
        if keys.iter().any(|k| w.contains(k)) {
            return (*pretty).to_string();
        }
    }
    let mut out = String::new();
    for (i, part) in w.split('_').filter(|p| !p.is_empty()).enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let mut chars = part.chars();
        if let Some(c) = chars.next() {
            out.extend(c.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        "unknown".to_string()
    } else {
        out
    }
}

/// Always-on objective / auto-balance console lines worth showing in the Server tab.
pub fn parse_event_line(line: &str) -> Option<String> {
    let l = line.trim();
    if l.is_empty() || l.len() > 200 || l.contains(" : ") {
        return None;
    }
    if l.contains(" captured ") || l.contains(" defended ") || l.contains("was moved to the other team for game balance") {
        return Some(clean_text(l));
    }
    None
}

/// A killfeed entry for the live feed.
#[derive(Debug, Clone)]
pub struct KillView {
    pub killer: String,
    pub victim: String,
    pub weapon: String,
    pub crit: bool,
    pub own_kill: bool,
    pub own_death: bool,
    pub at: Instant,
}

impl Default for KillView {
    fn default() -> Self {
        Self {
            killer: String::new(),
            victim: String::new(),
            weapon: String::new(),
            crit: false,
            own_kill: false,
            own_death: false,
            at: Instant::now(),
        }
    }
}

/// The local player's own live state (all from `getpos` + killfeed inference).
#[derive(Debug, Clone, Default)]
pub struct MeInfo {
    pub class_guess: Option<String>,
    pub class_weapon: String,
    pub weapons: Vec<String>,
    pub kills: u32,
    pub deaths: u32,
    pub streak: u32,
    pub best_streak: u32,
    pub dominating: Vec<String>,
    pub dominated_by: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SpeedReadout {
    pub speed2d: f32,
    pub speed3d: f32,
    pub vz: f32,
    pub pos: Option<[f32; 3]>,
    pub angles: Option<[f32; 3]>,
    pub ready: bool,
}

/// One row of the Server tab player table.
#[derive(Debug, Clone, Default)]
pub struct PlayerView {
    pub sid: String,
    pub name: String,
    pub connected: String,
    pub ping: String,
    pub state: String,
    pub team: String,
    pub is_me: bool,
    /// Guessed from the last weapon this player got a kill with.
    pub class_guess: String,
    pub kills: u32,
    pub deaths: u32,
    /// Players this player currently dominates (4 unanswered kills, TF2's own rule).
    pub dominates: Vec<String>,
    /// Players currently dominating this player.
    pub dominated_by: Vec<String>,
}

/// Domination / revenge reconstructed from the killfeed.
///
/// Mirrors TF2's server logic (`CTFGameRules::CalcDominationAndRevenge` +
/// `CTFGameStats::TrackKillStats`): a killfeed with "unanswered kills" per (killer, victim) pair.
/// Killing the same victim a 4th time without the victim having killed you in between
/// (`TF_KILLS_DOMINATION == 4`) starts a domination; a victim killing their dominator earns
/// revenge and clears it. Killing someone already dominated changes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomEvent {
    Domination { dominator: String, victim: String, total: u32 },
    Revenge { avenger: String, former_dominator: String },
}

#[derive(Debug, Default)]
pub struct DomTracker {
    /// (killer, victim) -> unanswered kills by killer on victim since the victim last killed
    /// the killer. Capped to keep it small.
    counts: HashMap<(String, String), u8>,
    /// (dominator, victim) pairs currently dominating.
    dominated: HashSet<(String, String)>,
}

impl DomTracker {
    /// Records one killfeed kill (never call for team kills, suicides or "world" deaths).
    pub fn on_kill(&mut self, killer: &str, victim: &str) -> Option<DomEvent> {
        let (k, v) = (killer.trim(), victim.trim());
        if k.is_empty() || v.is_empty() || k.eq_ignore_ascii_case(v) {
            return None;
        }
        let key = (k.to_string(), v.to_string());
        let rev = (v.to_string(), k.to_string());
        let n = self.counts.get(&key).copied().unwrap_or(0).saturating_add(1);
        let event = if n == 4 && !self.dominated.contains(&key) {
            self.dominated.insert(key.clone());
            let total = self.dominated.iter().filter(|(d, _)| d == k).count() as u32;
            Some(DomEvent::Domination { dominator: k.to_string(), victim: v.to_string(), total })
        } else if self.dominated.contains(&rev) {
            // The killer was being dominated by the victim -> revenge, domination ends.
            self.dominated.remove(&rev);
            Some(DomEvent::Revenge { avenger: k.to_string(), former_dominator: v.to_string() })
        } else {
            None
        };
        self.counts.insert(key, n.min(12));
        self.counts.insert(rev, 0);
        event
    }

    /// A player left / changed team: TF2's RemoveNemesisRelationships clears every relation
    /// between that player and everyone else.
    pub fn on_leave(&mut self, player: &str) {
        let p = player.trim();
        self.counts.retain(|(a, b), _| a != p && b != p);
        self.dominated.retain(|(a, b)| a != p && b != p);
    }

    /// Everyone this player currently dominates.
    pub fn dominates(&self, dominator: &str) -> Vec<String> {
        let d = dominator.trim();
        let mut out: Vec<String> = self.dominated.iter().filter(|(a, _)| a == d).map(|(_, b)| b.clone()).collect();
        out.sort();
        out
    }

    /// Everyone currently dominating this player.
    pub fn dominated_by(&self, victim: &str) -> Vec<String> {
        let v = victim.trim();
        let mut out: Vec<String> = self.dominated.iter().filter(|(_, b)| b == v).map(|(a, _)| a.clone()).collect();
        out.sort();
        out
    }

    pub fn total_dominations(&self, dominator: &str) -> u32 {
        let d = dominator.trim();
        self.dominated.iter().filter(|(a, _)| a == d).count() as u32
    }

    pub fn reset(&mut self) {
        self.counts.clear();
        self.dominated.clear();
    }
}

/// Everything the Server tab renders, rebuilt on each engine publish.
#[derive(Debug, Clone, Default)]
pub struct LiveInfo {
    pub server: ServerInfo,
    pub players: Vec<PlayerView>,
    pub lobby_id: String,
    pub lobby_pending: u32,
    pub lobby_known: bool,
    pub me: MeInfo,
    pub speed: SpeedReadout,
    pub kills: Vec<KillView>,
    pub events: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_status_rows() {
        let r = parse_player_row("#    218 \"Player One\"  [U:1:123456]  02:41  53  0 active").unwrap();
        assert_eq!(r.userid, "218");
        assert_eq!(r.name, "Player One");
        assert_eq!(r.sid, "U:1:123456");
        assert_eq!(r.connected, "02:41");
        assert_eq!(r.ping, "53");
        assert_eq!(r.state, "active");
        assert!(parse_player_row("# userid name uniqueid connected ping loss state").is_none());
        assert!(parse_player_row("Player One killed Player Two with bat.").is_none());
    }

    #[test]
    fn parses_server_header_lines() {
        let mut s = ServerInfo::default();
        assert!(s.apply_line("hostname: Valve Matchmaking Server (test #1)"));
        assert!(s.apply_line("map     : ctf_doublecross at: 0 x, 0 y, 0 z"));
        assert!(s.apply_line("tags    : ctf,hidden,valve"));
        assert!(s.apply_line("players : 24 humans, 0 bots (32 max)"));
        assert!(!s.apply_line("Player One killed Player Two with bat."));
        assert_eq!(s.hostname, "Valve Matchmaking Server (test #1)");
        assert_eq!(s.map, "ctf_doublecross");
        assert_eq!(s.tags, "ctf,hidden,valve");
        assert_eq!(s.players, "24 humans, 0 bots (32 max)");
    }

    #[test]
    fn parses_lobby_debug_reply() {
        let text = "CTFLobbyShared: ID:0002955d95652fe7  3 member(s), 1 pending\n\
                    \x20 Member[1] [U:1:111]  team = TF_GC_TEAM_INVADERS  type = MATCH_PLAYER\n\
                    \x20 Member[5] [U:1:222]  team = TF_GC_TEAM_DEFENDERS  type = MATCH_PLAYER\n\
                    \x20 Pending[0] [U:1:333]  team = TF_GC_TEAM_DEFENDERS  type = MATCH_PLAYER\n";
        let l = parse_lobby_debug(text).unwrap();
        assert_eq!(l.id, "0002955d95652fe7");
        assert_eq!(l.pending, 1);
        assert_eq!(l.members.len(), 3);
        assert_eq!(l.members[0].sid, "U:1:111");
        assert_eq!(team_label(&l.members[0].team), "Invaders");
        assert!(l.members[2].pending);
        assert!(parse_lobby_debug("Failed to find lobby shared object").is_none());
    }

    #[test]
    fn parses_getpos_and_speed() {
        let (pos, ang) = parse_getpos("setang 10.5 -81.0 0.0\nsetpos 1337.5 1664.25 223.0;\n").unwrap();
        assert_eq!(pos, [1337.5, 1664.25, 223.0]);
        assert_eq!(ang, [10.5, -81.0, 0.0]);
        let (v2, v3, vz) = speed_from([0.0, 0.0, 0.0], [30.0, 40.0, 0.0], 0.1);
        assert!((v2 - 500.0).abs() < 0.01);
        assert!((v3 - 500.0).abs() < 0.01);
        assert!(vz.abs() < 0.01);
        assert_eq!(speed_from([0.0; 3], [1.0, 0.0, 0.0], 0.0), (0.0, 0.0, 0.0));
    }

    #[test]
    fn weapon_labels() {
        assert_eq!(weapon_label("scattergun"), "Scattergun");
        assert_eq!(weapon_label("rocketlauncher_directhit"), "Direct Hit");
        assert_eq!(weapon_label("tf_projectile_pipe_remote"), "Stickybomb Launcher");
        assert_eq!(weapon_label("obj_sentrygun3"), "Sentry Gun");
        assert_eq!(weapon_label("the_classic"), "The Classic");
        assert_eq!(weapon_label("scattergun_custom"), "Scattergun");
        assert_eq!(weapon_label(""), "unknown");
    }

    #[test]
    fn event_lines() {
        assert!(parse_event_line("Player One captured Second Capture point for team #3").is_some());
        assert!(parse_event_line("Player One defended Intelligence for team #2").is_some());
        assert!(parse_event_line("Player One was moved to the other team for game balance").is_some());
        assert!(parse_event_line("Player One :  hello there captured ").is_none());
        assert!(parse_event_line("Player One killed Player Two with bat.").is_none());
    }

    #[test]
    fn domination_after_four_unanswered_kills_and_revenge_resets() {
        let mut d = DomTracker::default();
        assert!(d.on_kill("A", "B").is_none());
        assert!(d.on_kill("A", "B").is_none());
        assert!(d.on_kill("A", "B").is_none());
        let ev = d.on_kill("A", "B");
        assert_eq!(
            ev,
            Some(DomEvent::Domination { dominator: "A".into(), victim: "B".into(), total: 1 })
        );
        assert_eq!(d.dominates("A"), vec!["B".to_string()]);
        assert_eq!(d.dominated_by("B"), vec!["A".to_string()]);
        // Further kills on someone already dominated change nothing.
        assert!(d.on_kill("A", "B").is_none());
        // Revenge: the dominated player kills the dominator.
        assert_eq!(
            d.on_kill("B", "A"),
            Some(DomEvent::Revenge { avenger: "B".into(), former_dominator: "A".into() })
        );
        assert!(d.dominates("A").is_empty());
        // After revenge the old dominator needs 4 new unanswered kills again.
        assert!(d.on_kill("A", "B").is_none());
        assert!(d.on_kill("A", "B").is_none());
        assert!(d.on_kill("A", "B").is_none());
        assert!(matches!(d.on_kill("A", "B"), Some(DomEvent::Domination { .. })));
    }

    #[test]
    fn killer_dying_to_others_does_not_reset_the_count() {
        let mut d = DomTracker::default();
        for _ in 0..3 {
            assert!(d.on_kill("A", "B").is_none());
        }
        // C kills A: unrelated pair B->A resets, but A's count on B stays.
        assert!(d.on_kill("C", "A").is_none());
        assert!(matches!(d.on_kill("A", "B"), Some(DomEvent::Domination { .. })));
        // B killing someone else also does not answer A's kills on B.
        let mut d2 = DomTracker::default();
        for _ in 0..3 {
            assert!(d2.on_kill("A", "B").is_none());
        }
        assert!(d2.on_kill("B", "C").is_none());
        assert!(matches!(d2.on_kill("A", "B"), Some(DomEvent::Domination { .. })));
    }

    #[test]
    fn domination_totals_and_leave() {
        let mut d = DomTracker::default();
        for _ in 0..4 {
            d.on_kill("A", "B");
            d.on_kill("A", "C");
        }
        assert_eq!(d.total_dominations("A"), 2);
        assert_eq!(d.dominates("A"), vec!["B".to_string(), "C".to_string()]);
        d.on_leave("B");
        assert_eq!(d.dominates("A"), vec!["C".to_string()]);
        assert_eq!(d.total_dominations("A"), 1);
        d.on_leave("A");
        assert!(d.dominated_by("C").is_empty());
    }
}
