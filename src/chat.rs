//! Parsing of Team Fortress 2 `console.log` chat lines.
//!
//! Formats verified against a live TF2 client console.log (December 2026 build):
//!   `Name :  message`                 public chat
//!   `(TEAM) Name :  message`          team chat
//!   `*DEAD* Name :  message`          dead players (public)
//!   `*DEAD*(TEAM) Name :  message`    dead players (team)
//!   `(Party) Name :  message`         party chat (party chat is mirrored in the HUD chat)
//!   `(Voice) Name :  MEDIC!`          voice command - never translated
//!
//! The separator between the name and the message is a space, a colon and TWO spaces.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Channel {
    Public,
    Team,
    Party,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Public => "public",
            Channel::Team => "team",
            Channel::Party => "party",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Channel::Public => "Public",
            Channel::Team => "Team",
            Channel::Party => "Party",
        }
    }

    pub fn from_str(s: &str) -> Option<Channel> {
        match s.trim().to_ascii_lowercase().as_str() {
            "public" | "say" | "all" => Some(Channel::Public),
            "team" | "say_team" => Some(Channel::Team),
            "party" | "say_party" => Some(Channel::Party),
            _ => None,
        }
    }

    /// The console command that sends to this channel.
    pub fn say_command(self) -> &'static str {
        match self {
            Channel::Public => "say",
            Channel::Team => "say_team",
            Channel::Party => "say_party",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub channel: Channel,
    pub dead: bool,
    pub spec: bool,
    pub player: String,
    pub text: String,
    pub raw: String,
    /// Set for party-chat lines read from the TF2 party-client debug log
    /// (`tf_mm_partyclient_debug 1`): the raw SteamID3, e.g. `U:1:123456`. The nickname is
    /// resolved separately by the engine.
    pub steam_id: Option<String>,
}

/// Party chat is not printed to the console by the HUD. With the client cvar
/// `tf_mm_partyclient_debug 1` the party client logs every party chat message (incoming and
/// the local echo) as:
///   `[PartyClientDbg] [Chat] [U:1:123456] [k_eTFPartyChatType_MemberChat (1)]: /morse hey`
fn parse_party_debug_line(raw: &str) -> Option<ChatMessage> {
    let rest = raw.trim_start().strip_prefix("[PartyClientDbg] [Chat] ")?;
    let rest = rest.strip_prefix('[')?;
    let (sid, after) = rest.split_once("] ")?;
    let after = after.strip_prefix('[')?;
    let (kind, text) = after.split_once("]: ")?;
    if !kind.contains("MemberChat") {
        return None; // join/leave/system party events
    }
    let text = text.trim();
    if text.is_empty() || sid.is_empty() {
        return None;
    }
    Some(ChatMessage {
        channel: Channel::Party,
        dead: false,
        spec: false,
        player: format!("[{}]", sid),
        text: text.to_string(),
        raw: raw.to_string(),
        steam_id: Some(sid.to_string()),
    })
}

/// Some TF2 setups enable `con_timestamp 1`, which prefixes every console line with
/// `M/D/YYYY - HH:MM:SS: `. Returns the rest of the line when that prefix is present so the
/// chat parser can handle timestamped logs normally.
pub fn strip_timestamp_prefix(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    let mut i = 0usize;
    let digits = |i: &mut usize| -> usize {
        let st = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - st
    };
    let n = digits(&mut i);
    if n == 0 || n > 2 || i >= b.len() || b[i] != b'/' {
        return None;
    }
    i += 1;
    let n = digits(&mut i);
    if n == 0 || n > 2 || i >= b.len() || b[i] != b'/' {
        return None;
    }
    i += 1;
    let n = digits(&mut i);
    if n != 4 {
        return None;
    }
    if i + 3 > b.len() || &b[i..i + 3] != b" - " {
        return None;
    }
    i += 3;
    let n = digits(&mut i);
    if n == 0 || n > 2 || i >= b.len() || b[i] != b':' {
        return None;
    }
    i += 1;
    let n = digits(&mut i);
    if n != 2 || i >= b.len() || b[i] != b':' {
        return None;
    }
    i += 1;
    let n = digits(&mut i);
    if n != 2 {
        return None;
    }
    if i < b.len() && b[i] == b':' {
        i += 1;
    }
    while i < b.len() && b[i] == b' ' {
        i += 1;
    }
    Some(&s[i..])
}

/// Zero-width / bidi / BOM character used to decorate some player names.
fn is_invisible_char(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{00AD}'
            | '\u{180E}'
    )
}

/// Removes zero-width / bidi / BOM characters (decorated player names and junk chat lines
/// contain them; a message of only these characters is empty).
fn strip_zero_width(s: &str) -> String {
    s.chars().filter(|c| !is_invisible_char(*c)).collect()
}

/// Parses one console.log line. Returns `None` for anything that is not a text chat message.
pub fn parse_chat_line(line: &str) -> Option<ChatMessage> {
    let full = line.trim_end_matches(['\r', '\n']);
    let raw = match strip_timestamp_prefix(full) {
        Some(rest) => rest.to_string(),
        None => full.to_string(),
    };
    if let Some(m) = parse_party_debug_line(&raw) {
        return Some(m);
    }
    let mut rest: &str = raw.trim_start();
    let mut channel: Option<Channel> = None;
    let mut dead = false;
    let mut spec = false;
    let mut guard = 0;
    loop {
        guard += 1;
        if guard > 8 {
            return None;
        }
        // Decorated names can leave invisible characters around/before channel tags
        // (e.g. "<zwsp>(TEAM) <zwsp>Name :  /ru test"); skip them before matching tags.
        rest = rest.trim_start_matches(|c: char| is_invisible_char(c) || c == ' ');
        let lower = rest.to_ascii_lowercase();
        if let Some(r) = rest.strip_prefix("*DEAD*") {
            dead = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("*SPEC*") {
            spec = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("(TEAM)") {
            channel = Some(Channel::Team);
            rest = r;
        } else if lower.starts_with("(party)") {
            channel = Some(Channel::Party);
            rest = &rest[7..];
        } else if lower.starts_with("(voice)") {
            // Voice command lines (e.g. "(Voice) Scout :  MEDIC!") are not typed chat.
            return None;
        } else {
            break;
        }
    }
    // Strip the single space TF2 puts between prefix tags and the name.
    let rest = rest.strip_prefix(' ').unwrap_or(rest);
    // TF2 itself prints `Name :  text` (two spaces), but some community servers / plugins echo
    // chat as `Name : text` (one space). Accept both: the double-space form first, then the
    // single-space form - which must have exactly one space before the colon too, so console
    // `key  : value` rows never match.
    let (sep, sep_len) = if let Some(i) = rest.find(" :  ") {
        (i, 4)
    } else if let Some(i) = rest.find(" : ") {
        if i > 0 && !rest[..i].ends_with(' ') {
            (i, 3)
        } else {
            return None;
        }
    } else {
        return None;
    };
    let player = rest[..sep].trim();
    let text = strip_zero_width(rest[sep + sep_len..].trim());
    if player.is_empty() || text.is_empty() {
        return None;
    }
    if player.chars().count() > 80 {
        return None;
    }
    if player.starts_with('#') || player.contains('\t') {
        return None;
    }
    // Server status / info rows (`key : value`, e.g. from `status`) must never be chat.
    let lower_name = player.to_ascii_lowercase();
    if matches!(
        lower_name.as_str(),
        "account" | "map" | "tags" | "players" | "edicts" | "version" | "steamid" | "hostname"
            | "udp/ip" | "ip" | "port" | "protocol" | "cpu" | "frames" | "spawns" | "gametime"
            | "network" | "server" | "sv_" | "tags" | "deathmatch" | "coop"
    ) || lower_name.starts_with("account")
        || lower_name.starts_with("map")
        || lower_name.starts_with("tags")
        || lower_name.starts_with("players")
        || lower_name.starts_with("edicts")
    {
        return None;
    }
    Some(ChatMessage {
        channel: channel.unwrap_or(Channel::Public),
        dead,
        spec,
        player: player.to_string(),
        text: text.to_string(),
        raw,
        steam_id: None,

    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_space_chat_lines_are_parsed() {
        // community server / plugin format: one space around the colon
        let m = parse_chat_line("ragad.rgm1 : ha").unwrap();
        assert_eq!(m.player, "ragad.rgm1");
        assert_eq!(m.text, "ha");
        assert_eq!(m.channel, Channel::Public);

        let m = parse_chat_line("(TEAM) PlayerOne : /trashtalk").unwrap();
        assert_eq!(m.player, "PlayerOne");
        assert_eq!(m.text, "/trashtalk");
        assert_eq!(m.channel, Channel::Team);

        let m = parse_chat_line("*DEAD* (TEAM) Some Guy :  hello there").unwrap();
        assert_eq!(m.player, "Some Guy");
        assert_eq!(m.text, "hello there");
        assert_eq!(m.channel, Channel::Team);
        assert!(m.dead);
    }

    #[test]
    fn status_rows_are_never_chat() {
        for l in [
            "udp/ip  : 193.221.192.10:27015  (public ip: 193.221.192.10)",
            "version : 11365273/24 11365273 secure",
            "steamid : [G:1:5944] (85568392920045368)",
            "account : not logged in  (No account specified)",
            "map     : plr_hightower at: 0 x, 0 y, 0 z",
            "tags    : ,10x,fast,high,hightower",
            "players : 14 humans, 0 bots (24 max)",
            "edicts  : 864 used of 2048 max",
            "#    129 \"Uncle Ted\"         [U:1:838539406]     00:03:45    63    0 active",
        ] {
            assert!(parse_chat_line(l).is_none(), "should not parse: {l}");
        }
    }

    use super::*;

    #[test]
    fn parses_timestamped_console_lines() {
        // `con_timestamp 1` prefixes every console line with "M/D/YYYY - HH:MM:SS: ".
        let m = parse_chat_line("12/20/2026 - 14:50:39: *SPEC* Player :  Привет, как дела?").unwrap();
        assert_eq!(m.channel, Channel::Public);
        assert_eq!(m.player, "Player");
        assert_eq!(m.text, "Привет, как дела?");
        assert!(m.spec);
        let m = parse_chat_line("12/20/2026 - 14:45:05: (TEAM) PlayerTwo :  hallo").unwrap();
        assert_eq!(m.channel, Channel::Team);
        assert_eq!(m.player, "PlayerTwo");
        let m = parse_chat_line("1/2/2026 - 3:04:05: Foo :  bar").unwrap();
        assert_eq!(m.player, "Foo");
        // timestamped party-chat debug lines work too
        let m = parse_chat_line(
            "12/20/2026 - 14:45:04: [PartyClientDbg] [Chat] [U:1:123456] [k_eTFPartyChatType_MemberChat (1)]: /fr hey",
        )
        .unwrap();
        assert_eq!(m.channel, Channel::Party);
        // zero-width-only junk lines are dropped
        assert!(parse_chat_line("12/20/2026 - 14:51:29: \u{200b}\u{2060}Player :  \u{200b}\u{200c}").is_none());
        // normal lines still parse
        assert!(parse_chat_line("PlayerOne :  hi").is_some());
    }

    #[test]
    fn parses_public_chat() {
        let m = parse_chat_line("PlayerOne :  just talking about hats\r").unwrap();
        assert_eq!(m.channel, Channel::Public);
        assert_eq!(m.player, "PlayerOne");
        assert_eq!(m.text, "just talking about hats");
        assert!(!m.dead && !m.spec);
    }

    #[test]
    fn parses_team_and_dead_tags() {
        let m = parse_chat_line("(TEAM) PlayerTwo :  enemy on blu").unwrap();
        assert_eq!(m.channel, Channel::Team);
        assert_eq!(m.player, "PlayerTwo");
        assert_eq!(m.text, "enemy on blu");

        let m = parse_chat_line("*DEAD*(TEAM) PlayerThree :  spy behind").unwrap();
        assert_eq!(m.channel, Channel::Team);
        assert!(m.dead);
        assert_eq!(m.player, "PlayerThree");
        assert_eq!(m.text, "spy behind");

        let m = parse_chat_line("*DEAD* Игрок (RU) :  mb u just suck?").unwrap();
        assert_eq!(m.channel, Channel::Public);
        assert!(m.dead);
        assert_eq!(m.player, "Игрок (RU)");
        assert_eq!(m.text, "mb u just suck?");
    }

    #[test]
    fn parses_party_and_spectator_tags() {
        let m = parse_chat_line("(Party) Friendly :  hello there").unwrap();
        assert_eq!(m.channel, Channel::Party);
        assert_eq!(m.player, "Friendly");
        assert_eq!(m.text, "hello there");

        let m = parse_chat_line("*SPEC* Watcher :  gg").unwrap();
        assert!(m.spec);
        assert_eq!(m.player, "Watcher");
    }

    #[test]
    fn parses_non_latin_names_and_messages() {
        let m = parse_chat_line("Игрок :  где пруфы?").unwrap();
        assert_eq!(m.player, "Игрок");
        assert_eq!(m.text, "где пруфы?");
        let m = parse_chat_line("ユーザー :  こんにちは").unwrap();
        assert_eq!(m.player, "ユーザー");
        assert_eq!(m.text, "こんにちは");
    }

    #[test]
    fn ignores_non_chat_lines() {
        assert!(parse_chat_line("account : not logged in  (No account specified)").is_none());
        assert!(parse_chat_line("map     : pl_badwater at: 0 x, 0 y, 0 z").is_none());
        assert!(parse_chat_line("sementary killed V1 with sniperrifle.").is_none());
        assert!(parse_chat_line("No caption found for 'scout.no01'").is_none());
        assert!(parse_chat_line("[ReliableMsg] PartyQueueForMatch started for Party ID 1").is_none());
        assert!(parse_chat_line("(Voice) Scout :  MEDIC!").is_none());
        assert!(parse_chat_line("Lobby updated").is_none());
        assert!(parse_chat_line("").is_none());
        assert!(parse_chat_line("Bob :  ").is_none());
        assert!(parse_chat_line("#     44 \"PlayerOne\"         [U:1:100000001]     38:39      122    0 active").is_none());
    }

    #[test]
    fn handles_message_containing_colon_and_spaces() {
        let m = parse_chat_line("Name :  well :  that is odd a :  b").unwrap();
        assert_eq!(m.player, "Name");
        assert_eq!(m.text, "well :  that is odd a :  b");
    }

    #[test]
    fn parses_party_chat_from_the_party_client_debug_log() {
        let m = parse_chat_line(
            "[PartyClientDbg] [Chat] [U:1:123456] [k_eTFPartyChatType_MemberChat (1)]: /morse hey",
        )
        .unwrap();
        assert_eq!(m.channel, Channel::Party);
        assert_eq!(m.steam_id.as_deref(), Some("U:1:123456"));
        assert_eq!(m.text, "/morse hey");
        assert_eq!(m.player, "[U:1:123456]");

        let m = parse_chat_line(
            "[PartyClientDbg] [Chat] [U:1:42] [k_eTFPartyChatType_MemberChat (1)]: Привет, как дела?",
        )
        .unwrap();
        assert_eq!(m.text, "Привет, как дела?");
        assert_eq!(m.channel, Channel::Party);

        // System party events are not chat messages.
        assert!(parse_chat_line(
            "[PartyClientDbg] [Chat] [U:1:1] [k_eTFPartyChatType_Synthetic_MemberJoin (0)]: joined"
        )
        .is_none());
        // The "Sent party chat:" debug block is not a chat line either.
        assert!(parse_chat_line("[PartyClientDbg] Sent party chat:").is_none());
        assert!(parse_chat_line("party_id: 726558816868473").is_none());
        assert!(parse_chat_line("msg: \"/ru hey\"").is_none());
    }

    #[test]
    fn handles_unicode_name_with_symbols() {
        let m = parse_chat_line("PlayerX :  all i got is 20ref").unwrap();
        assert_eq!(m.player, "PlayerX");
        assert_eq!(m.text, "all i got is 20ref");
    }
    #[test]
    fn timestamped_status_lines_strip_to_hash() {
        let l = "12/20/2026 - 16:05:32: #    287 \"Player\"   [U:1:123456]    29:03       54    0 active";
        let rest = strip_timestamp_prefix(l).unwrap();
        assert!(rest.starts_with('#'), "{rest:?}");
        assert!(rest.contains("[U:1:123456]"));
    }

    #[test]
    fn decorated_team_lines_with_invisible_prefix_parse_as_team() {
        let m = parse_chat_line(
            "12/20/2026 - 16:05:36: \u{200b}\u{2060}(TEAM) \u{200b}Player\u{200b} :  \u{200b}/ru test\u{200b}",
        )
        .unwrap();
        assert_eq!(m.channel, Channel::Team);
        assert_eq!(m.text, "/ru test");
        let m = parse_chat_line("(TEAM) Player :  plain").unwrap();
        assert_eq!(m.channel, Channel::Team);
        assert_eq!(m.player, "Player");
    }
}
