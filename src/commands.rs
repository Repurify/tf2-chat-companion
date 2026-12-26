//! Slash-command parsing for the companion input (overlay / composition bar / CLI).
//!
//! Only explicitly listed commands are recognised. Anything else is reported as unknown and
//! never reaches the TF2 console.

use crate::lang;

/// Optional `-team` / `-party` / `-public` suffix overriding the outgoing channel of a
/// sending command. `None` means the configured outgoing channel (public chat by default).
pub fn parse_channel_suffix(suffix: &str) -> Option<&'static str> {
    match suffix {
        "team" => Some("team"),
        "party" => Some("party"),
        "public" | "pub" | "global" => Some("public"),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Sticky mode ("+ru", "+ru-team", "-ru", "+morse", "+encrypt", ...)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StickyKind {
    Lang(String),
    Morse,
    Encrypt,
    Advance,
    OldEng,
}

impl StickyKind {
    /// Token without the sign, e.g. `ru`, `morse`, `encrypt`.
    pub fn token(&self) -> &str {
        match self {
            StickyKind::Lang(c) => c.as_str(),
            StickyKind::Morse => "morse",
            StickyKind::Encrypt => "encrypt",
            StickyKind::Advance => "advance",
            StickyKind::OldEng => "oldeng",
        }
    }
}

/// `+ru`, `+ru-team`, `-morse`, `+encrypt-party`, ...
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StickySpec {
    pub kind: StickyKind,
    /// None = the configured default outgoing channel.
    pub channel: Option<String>,
    /// true for "+..." (turn on), false for "-..." (turn off).
    pub on: bool,
}

/// Parses a sticky-mode toggle. Only a single token is accepted, so ordinary chat such as
/// "+rep", "+1" or "-_-" is never mistaken for a toggle. Channel suffixes -team/-party/-public
/// are allowed on both the + and the - form.
pub fn parse_sticky(input: &str) -> Option<StickySpec> {
    let t = input.trim();
    let (on, rest) = if let Some(r) = t.strip_prefix('+') {
        (true, r)
    } else if let Some(r) = t.strip_prefix('-') {
        (false, r)
    } else {
        return None;
    };
    if rest.is_empty() || rest.chars().any(char::is_whitespace) {
        return None;
    }
    let low = rest.to_ascii_lowercase();
    let (base, channel) = match low.rsplit_once('-') {
        Some((b, c)) if matches!(c, "team" | "party" | "public") => (b.to_string(), Some(c.to_string())),
        _ => (low.clone(), None),
    };
    let kind = match base.as_str() {
        "morse" => StickyKind::Morse,
        "encrypt" => StickyKind::Encrypt,
        "advance" => StickyKind::Advance,
        "oldeng" => StickyKind::OldEng,
        other if other.len() == 2 && lang::lookup(other).is_some() => StickyKind::Lang(other.to_string()),
        _ => return None,
    };
    Some(StickySpec { kind, channel, on })
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// `/ru text`, `/fr-team text`, ... - translate to that language and send to the channel.
    Lang { code: String, text: String, channel: Option<String> },
    /// `/detect text` - show the detected language, send nothing.
    Detect { text: String },
    /// `/morse text`, `/morse-team text`, ... - encode text to Morse and send it.
    Morse { text: String, channel: Option<String> },
    /// `/advance text`, `/advance-team text`, ... - rewrite into absurdly advanced wording.
    Advance { text: String, channel: Option<String> },
    /// `/oldeng text`, `/oldeng-party text`, ... - rewrite into medieval English.
    OldEng { text: String, channel: Option<String> },
    /// `/trashtalk [on|off]`, `/trashtalk-team` - toggle auto trash talk after own kills.
    TrashTalk { on: Option<bool>, channel: Option<String> },
    /// `/trashtalk-faces [on|off]` (`-faces-team`, `-faces-party`, `-party-faces`): auto kill chat
    /// with kaomoji face + action word instead of a sentence. Mutually exclusive with `/trashtalk`.
    TrashTalkFaces { on: Option<bool>, channel: Option<String> },
    /// `/deathsay [on|off]`, `/deathsay-team` - toggle auto death excuses when the local player dies.
    DeathSay { on: Option<bool>, channel: Option<String> },
    /// `/deathsay-faces [on|off]` - auto death chat with kaomoji face + death word instead of an
    /// excuse sentence. Mutually exclusive with `/deathsay`.
    DeathSayFaces { on: Option<bool>, channel: Option<String> },
    /// `/decode ....` - decode Morse locally, send nothing.
    Decode { text: String },
    /// `/encrypt text` - encrypt with the shared key and send the ENC1 token to the channel.
    Encrypt { text: String, channel: Option<String> },
    /// `/encrypt-ru text`, `/encrypt-fr-team text`, ... - translate into that language first,
    /// then encrypt the translation and send the ENC1 token to the channel.
    EncryptLang { code: String, text: String, channel: Option<String> },
    /// `/decrypt ENC1.…` - decrypt an ENC1 token and post `[DEC] <text>` to party chat
    /// (the `-team` / `-public` suffixes override the channel).
    Decrypt { text: String, channel: Option<String> },
    Languages { channel: Option<String> },
    /// `/aliases [channel suffix]` - list players currently in the match with known aliases.
    Aliases { channel: Option<String> },
    Help,
    Unknown { name: String },
    /// Plain text without a leading slash - sent as-is to the configured outgoing channel.
    Plain { text: String },
    Empty,
}

pub const SUPPORTED_SHORT_COMMANDS: &[&str] =
    &["ru", "fr", "de", "es", "it", "pt", "pl", "tr", "ja", "ko", "zh", "ar", "nl", "sv", "uk", "en"];

/// Parses a `-faces` flag on `/trashtalk` / `/deathsay`, optionally combined with a channel
/// suffix in either order (`/trashtalk-faces`, `/trashtalk-faces-party`, `/trashtalk-party-faces`).
/// Returns `(base, channel, faces)` only when a `-faces` flag is present.
fn parse_face_flag_command(name: &str) -> Option<(String, Option<String>, bool)> {
    let parts: Vec<&str> = name.split('-').collect();
    if parts.len() < 2 {
        return None;
    }
    let first = parts[0];
    if !matches!(first, "trashtalk" | "trash" | "deathsay" | "death") {
        return None;
    }
    let mut channel: Option<String> = None;
    let mut faces = false;
    for part in &parts[1..] {
        if *part == "faces" {
            faces = true;
        } else if let Some(ch) = parse_channel_suffix(part) {
            channel = Some(ch.to_string());
        } else {
            return None;
        }
    }
    if faces {
        Some((first.to_string(), channel, true))
    } else {
        None
    }
}

pub fn parse(input: &str) -> Command {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Command::Empty;
    }
    if !trimmed.starts_with('/') {
        return Command::Plain { text: trimmed.to_string() };
    }
    let without = &trimmed[1..];
    let (head, rest) = match without.find(char::is_whitespace) {
        Some(i) => (&without[..i], without[i..].trim()),
        None => (without, ""),
    };
    let name = head.to_ascii_lowercase();
    let text = rest.to_string();
    // `/morse-team hello`, `/ru-party hi`, `/fr-public bonjour` -> base command + channel override.
    // `/trashtalk-faces`, `/trashtalk-faces-party`, `/deathsay-party-faces` -> face-flag variants.
    let (base, channel, face_flag) = if let Some((b, ch, f)) = parse_face_flag_command(&name) {
        (b, ch, f)
    } else {
        let (b, ch) = match name.rsplit_once('-') {
            Some((b, suffix)) => match parse_channel_suffix(suffix) {
                Some(ch) => (b.to_string(), Some(ch.to_string())),
                None => (name.clone(), None),
            },
            None => (name.clone(), None),
        };
        (b, ch, false)
    };
    match base.as_str() {
        "morse" => Command::Morse { text, channel },
        "advance" => Command::Advance { text, channel },
        "oldeng" | "medieval" => Command::OldEng { text, channel },
        "trashtalk" | "trash" if face_flag => match text.trim().to_ascii_lowercase().as_str() {
            "" | "toggle" => Command::TrashTalkFaces { on: None, channel },
            "on" | "1" | "true" | "enable" | "start" => Command::TrashTalkFaces { on: Some(true), channel },
            "off" | "0" | "false" | "disable" | "stop" => Command::TrashTalkFaces { on: Some(false), channel },
            _ => Command::Unknown { name: head.to_string() },
        },
        "trashtalk" | "trash" => match text.trim().to_ascii_lowercase().as_str() {
            "" | "toggle" => Command::TrashTalk { on: None, channel },
            "on" | "1" | "true" | "enable" | "start" => Command::TrashTalk { on: Some(true), channel },
            "off" | "0" | "false" | "disable" | "stop" => Command::TrashTalk { on: Some(false), channel },
            _ => Command::Unknown { name: head.to_string() },
        },
        "deathsay" | "death" if face_flag => match text.trim().to_ascii_lowercase().as_str() {
            "" | "toggle" => Command::DeathSayFaces { on: None, channel },
            "on" | "1" | "true" | "enable" | "start" => Command::DeathSayFaces { on: Some(true), channel },
            "off" | "0" | "false" | "disable" | "stop" => Command::DeathSayFaces { on: Some(false), channel },
            _ => Command::Unknown { name: head.to_string() },
        },
        "deathsay" | "death" => match text.trim().to_ascii_lowercase().as_str() {
            "" | "toggle" => Command::DeathSay { on: None, channel },
            "on" | "1" | "true" | "enable" | "start" => Command::DeathSay { on: Some(true), channel },
            "off" | "0" | "false" | "disable" | "stop" => Command::DeathSay { on: Some(false), channel },
            _ => Command::Unknown { name: head.to_string() },
        },
        // Shortcut aliases for /trashtalk-faces (the flag form is the advertised command).
        "faces" | "face" | "kaomoji" | "emote" | "emotes" => match text.trim().to_ascii_lowercase().as_str() {
            "" | "toggle" => Command::TrashTalkFaces { on: None, channel },
            "on" | "1" | "true" | "enable" | "start" => Command::TrashTalkFaces { on: Some(true), channel },
            "off" | "0" | "false" | "disable" | "stop" => Command::TrashTalkFaces { on: Some(false), channel },
            _ => Command::Unknown { name: head.to_string() },
        },
        "encrypt" => Command::Encrypt { text, channel },
        "detect" if channel.is_none() => Command::Detect { text },
        "decode" if channel.is_none() => Command::Decode { text },
        "decrypt" => Command::Decrypt { text, channel },
        "languages" | "langs" => Command::Languages { channel },
        "aliases" | "alias" | "al" => Command::Aliases { channel },
        "help" | "?" if channel.is_none() => Command::Help,
        other => {
            // `/encrypt-ru`, `/encrypt-fr-team`, ...: translate to the language, then encrypt.
            if let Some(code) = other.strip_prefix("encrypt-") {
                if code.len() == 2 && code.chars().all(|c| c.is_ascii_alphabetic()) && lang::lookup(code).is_some() {
                    return Command::EncryptLang { code: code.to_string(), text, channel };
                }
            }
            if other.len() == 2 && other.chars().all(|c| c.is_ascii_alphabetic()) && lang::lookup(other).is_some() {
                Command::Lang { code: other.to_string(), text, channel }
            } else {
                Command::Unknown { name: head.to_string() }
            }
        }
    }
}

/// Compact `/help` reply lines posted to party chat. Each line must fit one TF2 chat message
/// (127 chars minus safety margin); tests enforce the limit.
pub fn chat_help_lines() -> Vec<&'static str> {
    vec![
        "[Help] /ru /fr /de /es /it /pt /pl /tr /ja /ko /zh /ar /nl /sv /uk /en <msg> - translate, send",
        "[Help] add -team / -party / -public to choose the channel; /languages lists all codes",
        "[Help] /detect /decode /morse /advance /oldeng /encrypt /decrypt <text>",
        "[Help] /trashtalk /deathsay [on|off]; add -faces for face+word chat (/trashtalk-faces)",
        "[Help] /aliases - players in this match with known aliases",
        "[Help] /help - this list; sticky: +ru +morse +encrypt ... then -ru to stop",
    ]
}

/// Reference text shown by `/help` and on the Morse / Live Translator pages.
pub fn help_text() -> String {
    let mut codes: Vec<String> = SUPPORTED_SHORT_COMMANDS
        .iter()
        .map(|c| format!("/{c} {}", lang::language_name(c)))
        .collect();
    codes.sort();
    let extra: Vec<&str> = lang::LANGUAGES
        .iter()
        .filter(|l| !SUPPORTED_SHORT_COMMANDS.contains(&l.code))
        .map(|l| l.code)
        .collect();
    format!(
        "TF2 Chat Companion commands\n\
         ----------------------------------------\n\
         /<code> <message>   Translate <message> into that language and send it to public chat\n\
         /<code>-team <msg>  Same, but send the translation to team chat (/<code>-party for party chat)\n\
         /detect <message>   Show the detected language (nothing is sent)\n\
         /morse <message>    Convert to Morse code and send publicly\n\
         /morse-team <msg>   Convert to Morse and send to team chat (/morse-party for party chat)\n\
         /decode <morse>     Decode Morse code (nothing is sent)\n\
         /advance <message>  Rewrite the message in absurdly advanced wording and send it\n\
         /advance-team <msg> Same, to team chat (/advance-party for party chat)\n\
         /oldeng <message>   Rewrite the message in medieval English (thou, art, doth) and send it\n\
         /oldeng-team <msg>  Same, to team chat (/oldeng-party for party chat)\n\
         /trashtalk          Toggle auto trash talk: after each kill you get, a short line is sent\n\
                             to public chat. /trashtalk on | off, or add -team / -party to\n\
                             pick the channel (e.g. /trashtalk-team, /trashtalk-party on).\n\
         /trashtalk-faces    Face flag for /trashtalk: sends ONLY a kaomoji face + action word\n\
                             (e.g. (⌐■_■) clapped, (ಠ_ಠ) dominated, (¬‿¬) avenged) instead of\n\
                             a trash-talk sentence. /trashtalk-faces on | off, add -team /\n\
                             -party in either order (-faces-party / -party-faces). Enabling\n\
                             it disables plain /trashtalk, and vice versa.\n\
         /deathsay           Toggle auto death excuses: when the killfeed shows YOU died, a\n\
                             creative excuse ({{name}} = killer) is posted to public chat.\n\
                             /deathsay on | off, -team / -party suffixes work too.\n\
         /deathsay-faces     Face flag for /deathsay: sends ONLY a kaomoji face + death word\n\
                             (e.g. (T_T) died, (x_x) folded) instead of an excuse sentence.\n\
                             Enabling it disables plain /deathsay, and vice versa.\n\
         /encrypt <msg>      Encrypt with your shared key and send the ENC1 token publicly\n\
         /encrypt-team <m>   Same, to team chat (/encrypt-party for party chat)\n\
         /encrypt-<code> <m> Translate to that language first, then encrypt and send the token\n\
                             (e.g. /encrypt-ru <msg>, /encrypt-fr-team <msg>)\n\
         /decrypt <ENC1...>  Decrypt an ENC1 token and post the text to party chat as [DEC] text\n\
         /languages          List available language codes (party chat; /languages-team, /languages-public)\n\
         /aliases            List custom aliases you set in the Players tab, in party chat\n\
                             (-team / -public suffixes work too)\n\
         /help               Show this reference (also posts a compact command list in party chat)\n\
         Sticky mode: type +ru (or +ru-team / +ru-party, +morse, +morse-team, +encrypt,\n\
         +advance, +oldeng, any /<code>) once, then every message you type is sent that way\n\
         until you type -ru (or the matching -morse / -encrypt / -advance / -oldeng\n\
         ...). Slash commands\n\
         still work meanwhile.\n\
         Text without a slash is sent as typed to the configured outgoing channel.\n\n\
         Language codes: {}\n\
         Also available: {}",
        codes.join(", "),
        extra.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_language_commands() {
        assert_eq!(parse("/ru Hello, how are you?"), Command::Lang { code: "ru".into(), text: "Hello, how are you?".into(), channel: None });
        assert_eq!(parse("/FR bonjour"), Command::Lang { code: "fr".into(), text: "bonjour".into(), channel: None });
        assert_eq!(parse("/ja こんにちは"), Command::Lang { code: "ja".into(), text: "こんにちは".into(), channel: None });
        for code in ["ru", "fr", "de", "es", "it", "pt", "pl", "tr", "ja", "ko", "zh", "ar", "nl", "sv", "uk", "en"] {
            match parse(&format!("/{code} test message")) {
                Command::Lang { code: c, text, channel } => {
                    assert_eq!(c, code);
                    assert_eq!(text, "test message");
                    assert_eq!(channel, None);
                }
                other => panic!("{code}: {other:?}"),
            }
        }
    }

    #[test]
    fn parses_encryption_commands() {
        assert_eq!(
            parse("/encrypt hello there"),
            Command::Encrypt { text: "hello there".into(), channel: None }
        );
        assert_eq!(
            parse("/encrypt-team hello"),
            Command::Encrypt { text: "hello".into(), channel: Some("team".into()) }
        );
        assert_eq!(
            parse("/encrypt-party meet up"),
            Command::Encrypt { text: "meet up".into(), channel: Some("party".into()) }
        );
        assert_eq!(parse("/decrypt ENC1.abcdef"), Command::Decrypt { text: "ENC1.abcdef".into(), channel: None });
        assert_eq!(
            parse("/encrypt-ru hello"),
            Command::EncryptLang { code: "ru".into(), text: "hello".into(), channel: None }
        );
        assert_eq!(
            parse("/encrypt-fr-team bonjour"),
            Command::EncryptLang { code: "fr".into(), text: "bonjour".into(), channel: Some("team".into()) }
        );
        assert_eq!(
            parse("/encrypt-ru-party slovo hello"),
            Command::EncryptLang { code: "ru".into(), text: "slovo hello".into(), channel: Some("party".into()) }
        );
        assert!(matches!(parse("/encrypt-zz hi"), Command::Unknown { .. }));
        assert_eq!(parse("/decrypt-team ENC1.abcdef"), Command::Decrypt { text: "ENC1.abcdef".into(), channel: Some("team".into()) });
        assert!(matches!(parse("/encryption"), Command::Unknown { .. }));
    }

    #[test]
    fn parses_channel_suffixed_commands() {
        assert_eq!(parse("/morse-team hello"), Command::Morse { text: "hello".into(), channel: Some("team".into()) });
        assert_eq!(parse("/morse-party hello"), Command::Morse { text: "hello".into(), channel: Some("party".into()) });
        assert_eq!(parse("/morse-public hello"), Command::Morse { text: "hello".into(), channel: Some("public".into()) });
        assert_eq!(parse("/ru-team hello there"), Command::Lang { code: "ru".into(), text: "hello there".into(), channel: Some("team".into()) });
        assert_eq!(parse("/fr-party bonjour"), Command::Lang { code: "fr".into(), text: "bonjour".into(), channel: Some("party".into()) });
        // Suffixes are not valid on non-sending commands.
        assert!(matches!(parse("/decode-team ...."), Command::Unknown { .. }));
        assert!(matches!(parse("/help-team"), Command::Unknown { .. }));
        assert!(matches!(parse("/ru-bogus hi"), Command::Unknown { .. }));
    }

    #[test]
    fn parses_advance_commands() {
        assert_eq!(parse("/advance hello everyone"), Command::Advance { text: "hello everyone".into(), channel: None });
        assert_eq!(parse("/advance-party hello"), Command::Advance { text: "hello".into(), channel: Some("party".into()) });
        assert_eq!(parse("/advance-team hello"), Command::Advance { text: "hello".into(), channel: Some("team".into()) });
        assert_eq!(parse("/ADVANCE hi"), Command::Advance { text: "hi".into(), channel: None });
        let on = parse_sticky("+advance").unwrap();
        assert!(on.on);
        assert_eq!(on.kind, StickyKind::Advance);
        assert_eq!(on.channel, None);
        let off = parse_sticky("-advance-party").unwrap();
        assert!(!off.on);
        assert_eq!(off.kind, StickyKind::Advance);
        assert_eq!(off.channel.as_deref(), Some("party"));
        assert!(parse_sticky("+advanced").is_none());
        assert!(help_text().contains("/advance"));
        assert!(help_text().contains("+advance"));
    }

    #[test]
    fn parses_oldeng_commands() {
        assert_eq!(parse("/oldeng hello friend"), Command::OldEng { text: "hello friend".into(), channel: None });
        assert_eq!(parse("/oldeng-party hello"), Command::OldEng { text: "hello".into(), channel: Some("party".into()) });
        assert_eq!(parse("/oldeng-team hello"), Command::OldEng { text: "hello".into(), channel: Some("team".into()) });
        let on = parse_sticky("+oldeng").unwrap();
        assert!(on.on);
        assert_eq!(on.kind, StickyKind::OldEng);
        let off = parse_sticky("-oldeng-team").unwrap();
        assert!(!off.on);
        assert_eq!(off.channel.as_deref(), Some("team"));
        assert!(help_text().contains("/oldeng"));
        assert!(help_text().contains("+oldeng"));
    }

    #[test]
    fn parses_trashtalk_toggle() {
        assert_eq!(parse("/trashtalk"), Command::TrashTalk { on: None, channel: None });
        assert_eq!(parse("/trashtalk on"), Command::TrashTalk { on: Some(true), channel: None });
        assert_eq!(parse("/trashtalk off"), Command::TrashTalk { on: Some(false), channel: None });
        assert_eq!(parse("/trashtalk-team"), Command::TrashTalk { on: None, channel: Some("team".into()) });
        assert_eq!(parse("/trash-party on"), Command::TrashTalk { on: Some(true), channel: Some("party".into()) });
        assert!(matches!(parse("/trashtalk maybe"), Command::Unknown { .. }));
        assert_eq!(parse("/trashtalk-faces"), Command::TrashTalkFaces { on: None, channel: None });
        assert_eq!(parse("/trashtalk-faces on"), Command::TrashTalkFaces { on: Some(true), channel: None });
        assert_eq!(parse("/trashtalk-faces off"), Command::TrashTalkFaces { on: Some(false), channel: None });
        assert_eq!(parse("/trashtalk-faces-party on"), Command::TrashTalkFaces { on: Some(true), channel: Some("party".into()) });
        assert_eq!(parse("/trashtalk-party-faces"), Command::TrashTalkFaces { on: None, channel: Some("party".into()) });
        assert_eq!(parse("/trash-faces-team off"), Command::TrashTalkFaces { on: Some(false), channel: Some("team".into()) });
        assert!(matches!(parse("/trashtalk-faces maybe"), Command::Unknown { .. }));
        assert_eq!(parse("/deathsay-faces"), Command::DeathSayFaces { on: None, channel: None });
        assert_eq!(parse("/deathsay-faces on"), Command::DeathSayFaces { on: Some(true), channel: None });
        assert_eq!(parse("/deathsay-faces-team off"), Command::DeathSayFaces { on: Some(false), channel: Some("team".into()) });
        assert_eq!(parse("/death-party-faces"), Command::DeathSayFaces { on: None, channel: Some("party".into()) });
        assert_eq!(parse("/faces"), Command::TrashTalkFaces { on: None, channel: None });
        assert!(help_text().contains("/trashtalk"));
        assert!(help_text().contains("/trashtalk-faces"));
        assert!(help_text().contains("/deathsay-faces"));
        assert!(help_text().contains("/deathsay"));
        assert_eq!(parse("/deathsay"), Command::DeathSay { on: None, channel: None });
        assert_eq!(parse("/deathsay on"), Command::DeathSay { on: Some(true), channel: None });
        assert_eq!(parse("/deathsay off"), Command::DeathSay { on: Some(false), channel: None });
        assert_eq!(parse("/deathsay-team on"), Command::DeathSay { on: Some(true), channel: Some("team".into()) });
        assert_eq!(parse("/death-party"), Command::DeathSay { on: None, channel: Some("party".into()) });
        assert!(matches!(parse("/deathsay maybe"), Command::Unknown { .. }));
    }

    #[test]
    fn parses_utility_commands() {
        assert_eq!(parse("/detect hola amigo"), Command::Detect { text: "hola amigo".into() });
        assert_eq!(parse("/morse HELLO"), Command::Morse { text: "HELLO".into(), channel: None });
        assert_eq!(parse("/decode .... ."), Command::Decode { text: ".... .".into() });
        assert_eq!(parse("/languages"), Command::Languages { channel: None });
        assert_eq!(parse("/languages-party"), Command::Languages { channel: Some("party".into()) });
        assert_eq!(parse("/langs-team"), Command::Languages { channel: Some("team".into()) });
        assert_eq!(parse("/languages-public"), Command::Languages { channel: Some("public".into()) });
        assert_eq!(parse("/aliases"), Command::Aliases { channel: None });
        assert_eq!(parse("/alias-team"), Command::Aliases { channel: Some("team".into()) });
        assert_eq!(parse("/al-party"), Command::Aliases { channel: Some("party".into()) });
        assert_eq!(parse("/help"), Command::Help);
        assert_eq!(parse("  /help  "), Command::Help);
    }

    #[test]
    fn chat_help_lines_fit_one_tf2_message_and_cover_commands() {
        let lines = chat_help_lines();
        assert!(lines.len() >= 5);
        for l in &lines {
            assert!(l.chars().count() <= 123, "help line too long ({}): {l}", l.chars().count());
            assert!(l.starts_with("[Help] "), "{l}");
        }
        let all = lines.join("\n");
        for needle in ["/trashtalk", "/deathsay", "/aliases", "/help", "/morse", "-faces"] {
            assert!(all.contains(needle), "chat help missing {needle}");
        }
    }

    #[test]
    fn plain_and_empty() {
        assert_eq!(parse("hello world"), Command::Plain { text: "hello world".into() });
        assert_eq!(parse("   "), Command::Empty);
    }

    #[test]
    fn rejects_unknown_and_unsafe_commands() {
        assert_eq!(parse("/nuke"), Command::Unknown { name: "nuke".into() });
        assert_eq!(parse("/quit"), Command::Unknown { name: "quit".into() });
        assert_eq!(parse("/exec autoexec.cfg"), Command::Unknown { name: "exec".into() });
        assert_eq!(parse("/rcon_password x"), Command::Unknown { name: "rcon_password".into() });
        assert_eq!(parse("/zz test"), Command::Unknown { name: "zz".into() });
    }

    #[test]
    fn parses_sticky_toggles() {
        let on_ru = parse_sticky("+ru").unwrap();
        assert!(on_ru.on);
        assert_eq!(on_ru.kind, StickyKind::Lang("ru".into()));
        assert_eq!(on_ru.channel, None);

        let ru_team = parse_sticky("+ru-team").unwrap();
        assert!(ru_team.on);
        assert_eq!(ru_team.kind, StickyKind::Lang("ru".into()));
        assert_eq!(ru_team.channel.as_deref(), Some("team"));

        let off_morse = parse_sticky("-morse-party").unwrap();
        assert!(!off_morse.on);
        assert_eq!(off_morse.kind, StickyKind::Morse);
        assert_eq!(off_morse.channel.as_deref(), Some("party"));

        assert_eq!(parse_sticky("+encrypt").unwrap().kind, StickyKind::Encrypt);

        // ordinary chat is never a toggle
        assert!(parse_sticky("+rep").is_none());
        assert!(parse_sticky("+rep nice trader").is_none());
        assert!(parse_sticky("+1").is_none());
        assert!(parse_sticky("-_-").is_none());
        assert!(parse_sticky("+").is_none());
        assert!(parse_sticky("+ru hello").is_none());
        assert!(parse_sticky("hello").is_none());
        assert!(parse_sticky("/ru hello").is_none());
    }

    #[test]
    fn help_lists_every_language_command() {
        let h = help_text();
        for code in SUPPORTED_SHORT_COMMANDS {
            assert!(h.contains(&format!("/{code} ")), "help missing /{code}");
        }
        assert!(h.contains("/oldeng"));
        assert!(h.contains("/morse"));
        assert!(h.contains("Sticky mode"));
        assert!(h.contains("+ru"));
    }
}