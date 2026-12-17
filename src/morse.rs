//! International Morse Code: encoder, decoder and conservative auto-detection.
//!
//! Letters are separated by one space, words by ` / `. The decoder accepts multiple
//! spaces, `|` as an alternative word separator and the Unicode dot/dash look-alikes
//! (`·`, `−`, `–`, `—`) that some players type.

/// ITU-R M.1677-1 International Morse Code.
pub const TABLE: &[(&str, &str)] = &[
    ("A", ".-"),
    ("B", "-..."),
    ("C", "-.-."),
    ("D", "-.."),
    ("E", "."),
    ("F", "..-."),
    ("G", "--."),
    ("H", "...."),
    ("I", ".."),
    ("J", ".---"),
    ("K", "-.-"),
    ("L", ".-.."),
    ("M", "--"),
    ("N", "-."),
    ("O", "---"),
    ("P", ".--."),
    ("Q", "--.-"),
    ("R", ".-."),
    ("S", "..."),
    ("T", "-"),
    ("U", "..-"),
    ("V", "...-"),
    ("W", ".--"),
    ("X", "-..-"),
    ("Y", "-.--"),
    ("Z", "--.."),
    ("0", "-----"),
    ("1", ".----"),
    ("2", "..---"),
    ("3", "...--"),
    ("4", "....-"),
    ("5", "....."),
    ("6", "-...."),
    ("7", "--..."),
    ("8", "---.."),
    ("9", "----."),
    (".", ".-.-.-"),
    (",", "--..--"),
    ("?", "..--.."),
    ("'", ".----."),
    ("!", "-.-.--"),
    ("/", "-..-."),
    ("(", "-.--."),
    (")", "-.--.-"),
    ("&", ".-..."),
    (":", "---..."),
    (";", "-.-.-."),
    ("=", "-...-"),
    ("+", ".-.-."),
    ("-", "-....-"),
    ("_", "..--.-"),
    ("\"", ".-..-."),
    ("$", "...-..-"),
    ("@", ".--.-."),
];

fn encode_char(c: char) -> Option<&'static str> {
    let upper = c.to_ascii_uppercase();
    TABLE
        .iter()
        .find(|(k, _)| k.chars().next() == Some(upper))
        .map(|(_, v)| *v)
}

fn decode_token(tok: &str) -> Option<&'static str> {
    TABLE.iter().find(|(_, v)| *v == tok).map(|(k, _)| *k)
}

/// Encodes text into Morse. Returns a descriptive error for characters outside the table
/// (emoji, accented letters, CJK...) instead of silently dropping them.
pub fn encode(text: &str) -> Result<String, String> {
    let mut words: Vec<String> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    for (idx, ch) in text.chars().enumerate() {
        if ch.is_whitespace() {
            if !cur.is_empty() {
                words.push(cur.join(" "));
                cur.clear();
            }
            continue;
        }
        match encode_char(ch) {
            Some(code) => cur.push(code.to_string()),
            None => {
                return Err(format!(
                    "Cannot encode character '{}' at position {} - Morse supports A-Z, 0-9 and standard punctuation",
                    ch,
                    idx + 1
                ))
            }
        }
    }
    if !cur.is_empty() {
        words.push(cur.join(" "));
    }
    if words.is_empty() {
        return Err("Nothing to encode".to_string());
    }
    Ok(words.join(" / "))
}

fn normalize_morse(input: &str) -> String {
    input
        .chars()
        .map(|c| match c {
            '·' | '•' | '∙' => '.',
            '−' | '–' | '—' => '-',
            '|' | '／' => '/',
            other => other,
        })
        .collect()
}

/// Decodes Morse into upper-case text. ` / ` (or any run of whitespace around `/`) separates words.
pub fn decode(morse: &str) -> Result<String, String> {
    let norm = normalize_morse(morse);
    let trimmed = norm.trim();
    if trimmed.is_empty() {
        return Err("Nothing to decode".to_string());
    }
    let mut out_words: Vec<String> = Vec::new();
    for word in trimmed.split('/') {
        let mut letters = String::new();
        for tok in word.split_whitespace() {
            match decode_token(tok) {
                Some(ch) => letters.push_str(ch),
                None => {
                    return Err(format!(
                        "Unknown Morse sequence '{tok}' - check the dots and dashes"
                    ))
                }
            }
        }
        if !letters.is_empty() {
            out_words.push(letters);
        }
    }
    if out_words.is_empty() {
        return Err("Nothing to decode".to_string());
    }
    Ok(out_words.join(" "))
}

/// Conservative Morse detector for incoming chat.
///
/// Returns the decoded text only when the message is made exclusively of Morse symbols, every
/// token is a valid sequence, and there is enough structure (at least three tokens, or a word
/// break with two). Ordinary punctuation such as `...`, `--` or `?!` is left alone.
pub fn looks_like_morse(text: &str) -> Option<String> {
    let norm = normalize_morse(text);
    let trimmed = norm.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 600 {
        return None;
    }
    let valid_chars = trimmed
        .chars()
        .all(|c| c == '.' || c == '-' || c == '/' || c.is_whitespace());
    if !valid_chars {
        return None;
    }
    let has_signal = trimmed.chars().any(|c| c == '.' || c == '-');
    if !has_signal {
        return None;
    }
    let has_break = trimmed.contains('/');
    let tokens: Vec<&str> = trimmed
        .split(|c: char| c.is_whitespace() || c == '/')
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.len() < 3 && !(has_break && tokens.len() >= 2) {
        return None;
    }
    if tokens.iter().any(|t| t.len() > 6) {
        return None;
    }
    for t in &tokens {
        if decode_token(t).is_none() {
            return None;
        }
    }
    let signal = trimmed
        .chars()
        .filter(|c| *c == '.' || *c == '-')
        .count() as f32;
    let total = trimmed.chars().filter(|c| !c.is_whitespace()).count() as f32;
    if total > 0.0 && signal / total < 0.6 {
        return None;
    }
    let decoded = decode(trimmed).ok()?;
    if decoded.chars().filter(|c| c.is_ascii_alphanumeric()).count() < 2 {
        return None;
    }
    Some(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_hello_world() {
        assert_eq!(encode("HELLO WORLD").unwrap(), ".... . .-.. .-.. --- / .-- --- .-. .-.. -..");
    }

    #[test]
    fn case_insensitive_and_punctuation() {
        assert_eq!(encode("sos!").unwrap(), "... --- ... -.-.--");
        assert_eq!(decode("... --- ... -.-.--").unwrap(), "SOS!");
    }

    #[test]
    fn digits_and_punctuation_roundtrip() {
        let src = "TEST 123. OK?";
        let enc = encode(src).unwrap();
        assert_eq!(decode(&enc).unwrap(), src);
    }

    #[test]
    fn decode_is_lenient_with_spacing_and_lookalikes() {
        assert_eq!(decode("....   .   .-.. ·−·· ---").unwrap(), "HELLO");
        assert_eq!(decode("....   .   .-.. .-.. ---").unwrap(), "HELLO");
        assert_eq!(decode(".... . .-.. .-.. --- / .-- --- .-. .-.. -..").unwrap(), "HELLO WORLD");
        // "/" is a word break, so a slash between every letter decodes as single-letter words.
        assert_eq!(decode("...././.-../.-../---").unwrap(), "H E L L O");
    }

    #[test]
    fn rejects_unknown_tokens() {
        assert!(decode(".... .- ... ..- -..").is_err() == false);
        assert!(decode(".... ........").is_err());
    }

    #[test]
    fn rejects_unsupported_characters_on_encode() {
        let err = encode("HELLO Ж").unwrap_err();
        assert!(err.contains('Ж'), "{err}");
        assert!(encode("").is_err());
        assert!(encode("   ").is_err());
    }

    #[test]
    fn detects_real_morse_only() {
        assert_eq!(looks_like_morse(".... . .-.. .-.. ---").as_deref(), Some("HELLO"));
        assert_eq!(looks_like_morse("... --- ...").as_deref(), Some("SOS"));
        assert_eq!(looks_like_morse(".... / .").as_deref(), Some("H E"));
        // everyday punctuation must not be mistaken for Morse
        assert_eq!(looks_like_morse("..."), None);
        assert_eq!(looks_like_morse("--"), None);
        assert_eq!(looks_like_morse("?!?!"), None);
        assert_eq!(looks_like_morse("hello"), None);
        assert_eq!(looks_like_morse("ok ..."), None);
        assert_eq!(looks_like_morse(".... x .-.."), None);
        assert_eq!(looks_like_morse("hello .... . .-.. .-.. ---").is_some(), false);
    }
}