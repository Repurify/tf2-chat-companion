//! Message segmentation.
//!
//! TF2 restricts a chat message to 127 characters (Team Fortress Wiki, "Text chat") and the
//! Source console is byte-oriented, so both a character budget and a UTF-8 byte budget are
//! enforced. A translation that does not fit is split into numbered parts:
//!
//!   `[RU] Player123 (1/2): Hello! We're going to play on another server.`
//!   `[RU] Player123 (2/2): Would you like to join us?`
//!
//! Splitting prefers sentence boundaries, then word boundaries, then grapheme boundaries
//! (needed for Chinese / Japanese, which do not use spaces). The prefix, the continuation
//! marker and the ": " separator are all counted against the limit.

use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentConfig {
    pub max_chars: usize,
    pub max_bytes: usize,
    pub numbering: bool,
    /// Rewrite Arabic into reversed presentation forms so TF2's chat shows it connected
    /// (see crate::arabic). Applied to prefix and body before measuring/splitting.
    pub arabic_fix: bool,
}

impl Default for SegmentConfig {
    fn default() -> Self {
        // 127 characters is TF2's documented chat limit. The byte budget uses the same number
        // with the safety margin applied by the caller, and is configurable because the engine
        // is byte-oriented: Cyrillic is 2 bytes per character and CJK is 3.
        Self { max_chars: 127, max_bytes: 127, numbering: true, arabic_fix: true }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SegmentPlan {
    pub segments: Vec<String>,
    /// The prefix that was actually used (possibly shortened).
    pub prefix_used: String,
    pub prefix_shortened: bool,
}

/// Normalises a message body for sending: newlines/tabs become spaces, runs of spaces collapse.
pub fn sanitize_body(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut last_space = false;
    for ch in body.chars() {
        let c = if ch.is_whitespace() || ch.is_control() { ' ' } else { ch };
        if c == ' ' {
            if !last_space && !out.is_empty() {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(c);
            last_space = false;
        }
    }
    out.trim().to_string()
}

/// Shortens an over-long prefix at a grapheme boundary with an ellipsis.
pub fn shorten_prefix(prefix: &str, max_bytes: usize, max_chars: usize) -> (String, bool) {
    if prefix.len() <= max_bytes && prefix.chars().count() <= max_chars {
        return (prefix.to_string(), false);
    }
    let ell = "…";
    let mut out = String::new();
    let mut bytes = 0usize;
    let mut chars = 0usize;
    for g in prefix.graphemes(true) {
        if bytes + g.len() + ell.len() > max_bytes || chars + 1 + 1 > max_chars {
            break;
        }
        out.push_str(g);
        bytes += g.len();
        chars += 1;
    }
    out.push_str(ell);
    (out.trim_end().to_string(), true)
}

/// Builds the final chat segments for `prefix` + `body`.
///
/// The caller passes the prefix without the separator (e.g. `[RU] Player123`).
pub fn plan(prefix: &str, body: &str, cfg: &SegmentConfig) -> SegmentPlan {
    let max_chars = cfg.max_chars.max(16);
    let max_bytes = cfg.max_bytes.max(16);
    let body = sanitize_body(body);
    // TF2 renders Arabic disconnected and mirrored ("letter by letter"): convert Arabic runs
    // to reversed presentation forms before measuring, so the 127-byte budget is measured on
    // what is really sent (presentation forms are 3 UTF-8 bytes per letter).
    let body = if cfg.arabic_fix { crate::arabic::fix_for_tf2(&body) } else { body };
    let raw_prefix_raw = prefix.trim_end();
    let prefix_fixed = if cfg.arabic_fix { crate::arabic::fix_for_tf2(raw_prefix_raw) } else { raw_prefix_raw.to_string() };
    let raw_prefix = prefix_fixed.as_str();
    let (prefix_used, shortened) = if raw_prefix.is_empty() {
        (String::new(), false)
    } else {
        shorten_prefix(
            raw_prefix,
            (max_bytes * 45 / 100).max(12),
            (max_chars * 45 / 100).max(12),
        )
    };
    let sep = if prefix_used.is_empty() { "" } else { ": " };

    let fits = |s: &str| s.chars().count() <= max_chars && s.len() <= max_bytes;

    let single = format!("{prefix_used}{sep}{body}");
    if fits(&single) {
        return SegmentPlan { segments: vec![single], prefix_used, prefix_shortened: shortened };
    }

    let mut n: usize = 2;
    let mut chunks: Vec<String> = Vec::new();
    for _ in 0..12 {
        let marker_max = if cfg.numbering {
            if prefix_used.is_empty() {
                format!("({n}/{n}) ")
            } else {
                format!(" ({n}/{n})")
            }
        } else {
            String::new()
        };
        let fixed_bytes = prefix_used.len() + marker_max.len() + sep.len();
        let fixed_chars =
            prefix_used.chars().count() + marker_max.chars().count() + sep.chars().count();
        if fixed_bytes + 4 > max_bytes || fixed_chars + 4 > max_chars {
            return SegmentPlan {
                segments: vec![format!("{prefix_used}{sep}{body}")],
                prefix_used,
                prefix_shortened: shortened,
            };
        }
        chunks = split_body(&body, max_bytes - fixed_bytes, max_chars - fixed_chars);
        if chunks.len() == n || chunks.len() <= 1 {
            break;
        }
        n = chunks.len();
    }
    if chunks.len() <= 1 {
        // Could not make progress - emit what we have rather than dropping the message.
        return SegmentPlan {
            segments: vec![format!("{prefix_used}{sep}{body}")],
            prefix_used,
            prefix_shortened: shortened,
        };
    }
    let total = chunks.len();
    let mut segments = Vec::with_capacity(total);
    for (i, chunk) in chunks.iter().enumerate() {
        let segment = if cfg.numbering && total > 1 {
            if prefix_used.is_empty() {
                format!("({}/{}) {chunk}", i + 1, total)
            } else {
                format!("{prefix_used} ({}/{}){sep}{chunk}", i + 1, total)
            }
        } else {
            format!("{prefix_used}{sep}{chunk}")
        };
        segments.push(segment);
    }
    SegmentPlan { segments, prefix_used, prefix_shortened: shortened }
}

/// Splits text into chunks that each fit `max_bytes` and `max_chars`.
pub fn split_body(text: &str, max_bytes: usize, max_chars: usize) -> Vec<String> {
    let max_bytes = max_bytes.max(1);
    let max_chars = max_chars.max(1);
    let mut out = Vec::new();
    let mut rest = text.trim();
    let mut guard = 0;
    while !rest.is_empty() && guard < 4096 {
        guard += 1;
        let (end, next) = take_chunk(rest, max_bytes, max_chars);
        let chunk = rest[..end].trim_end();
        if !chunk.is_empty() {
            out.push(chunk.to_string());
        }
        if next >= rest.len() {
            break;
        }
        rest = rest[next..].trim_start();
    }
    out
}

/// Returns `(chunk_end_byte, next_chunk_start_byte)` for the first chunk of `rest`.
fn take_chunk(rest: &str, max_bytes: usize, max_chars: usize) -> (usize, usize) {
    let mut gs: Vec<(usize, usize)> = Vec::new();
    let mut bytes = 0usize;
    let mut chars = 0usize;
    for (start, g) in rest.grapheme_indices(true) {
        if bytes + g.len() > max_bytes || chars + 1 > max_chars {
            break;
        }
        gs.push((start, g.len()));
        bytes += g.len();
        chars += 1;
    }
    if gs.is_empty() {
        // One grapheme is larger than the whole budget; emit it alone so nothing is lost.
        if let Some((start, g)) = rest.grapheme_indices(true).next() {
            let end = start + g.len();
            return (end, end);
        }
        return (rest.len(), rest.len());
    }
    let fit_end = {
        let (s, l) = *gs.last().unwrap();
        s + l
    };
    if fit_end >= rest.len() {
        return (rest.len(), rest.len());
    }

    // 1. Sentence boundary (only if it uses a reasonable part of the budget).
    let min_sentence = (fit_end as f32 * 0.35) as usize;
    let mut sentence_end: Option<usize> = None;
    for &(s, l) in &gs {
        let g = &rest[s..s + l];
        let after = s + l;
        let cjk_term = g.ends_with('。') || g.ends_with('！') || g.ends_with('？') || g.ends_with('；');
        let ascii_term = g.ends_with('.') || g.ends_with('!') || g.ends_with('?') || g.ends_with(';');
        if !cjk_term && !ascii_term {
            continue;
        }
        let boundary_ok = if cjk_term {
            true
        } else {
            rest[after..].chars().next().map_or(true, |c| c.is_whitespace())
        };
        if boundary_ok && after >= min_sentence {
            sentence_end = Some(after);
        }
    }
    if let Some(e) = sentence_end {
        return (e, skip_ws(rest, e));
    }

    // 2. Word boundary.
    let min_word = (fit_end as f32 * 0.25) as usize;
    let mut word_break: Option<usize> = None;
    for &(s, l) in gs.iter().rev() {
        let g = &rest[s..s + l];
        if g.chars().all(char::is_whitespace) {
            if s >= min_word {
                word_break = Some(s);
                break;
            }
        }
    }
    if let Some(w) = word_break {
        return (w, skip_ws(rest, w));
    }

    // 3. Grapheme boundary (CJK, long unbroken strings).
    (fit_end, fit_end)
}

fn skip_ws(s: &str, mut i: usize) -> usize {
    while i < s.len() {
        let c = s[i..].chars().next().unwrap();
        if c.is_whitespace() {
            i += c.len_utf8();
        } else {
            break;
        }
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(max: usize) -> SegmentConfig {
        SegmentConfig { max_chars: max, max_bytes: max, numbering: true, arabic_fix: true }
    }

    /// Reverses `plan()`: strips prefix and any " (i/n)" marker, returns the body part.
    fn body_of(seg: &str, prefix_used: &str) -> String {
        let mut s = seg;
        if !prefix_used.is_empty() {
            assert!(s.starts_with(prefix_used), "prefix missing in {seg:?}");
            s = &s[prefix_used.len()..];
        }
        if s.starts_with(" (") {
            if let Some(pos) = s.find("): ") {
                let inside = &s[2..pos];
                if let Some((a, b)) = inside.split_once('/') {
                    if a.parse::<usize>().is_ok() && b.parse::<usize>().is_ok() {
                        return s[pos + 3..].to_string();
                    }
                }
            }
        }
        if let Some(r) = s.strip_prefix(": ") {
            return r.to_string();
        }
        if let Some(rest) = s.strip_prefix('(') {
            if let Some(pos) = rest.find(") ") {
                let inside = &rest[..pos];
                if let Some((a, b)) = inside.split_once('/') {
                    if a.parse::<usize>().is_ok() && b.parse::<usize>().is_ok() {
                        return rest[pos + 2..].to_string();
                    }
                }
            }
        }
        s.to_string()
    }

    fn check_plan(prefix: &str, body: &str, c: &SegmentConfig) -> SegmentPlan {
        let plan = plan(prefix, body, c);
        for seg in &plan.segments {
            assert!(
                seg.chars().count() <= c.max_chars,
                "segment too many chars ({}): {seg:?}",
                seg.chars().count()
            );
            assert!(seg.len() <= c.max_bytes, "segment too many bytes ({}): {seg:?}", seg.len());
        }
        let joined: Vec<String> =
            plan.segments.iter().map(|s| body_of(s, &plan.prefix_used)).collect();
        let expected = sanitize_body(body);
        let with_space = joined.join(" ");
        let without_space = joined.join("");
        assert!(
            with_space == expected || without_space == expected,
            "content changed by segmentation: {joined:?} (expected {expected:?})"
        );
        plan
    }

    #[test]
    fn single_short_message_has_no_marker() {
        let p = plan("[RU] Player123", "Hello, how are you?", &cfg(127));
        assert_eq!(p.segments, vec!["[RU] Player123: Hello, how are you?"]);
        assert!(!p.prefix_shortened);
    }

    #[test]
    fn exactly_two_segments() {
        let body = "Hello! We're going to play on another server. Would you like to join us?";
        let p = check_plan("[RU] Player123", body, &cfg(80));
        assert_eq!(p.segments.len(), 2, "{:?}", p.segments);
        assert!(p.segments[0].contains("(1/2)"), "{:?}", p.segments);
        assert!(p.segments[1].contains("(2/2)"), "{:?}", p.segments);
    }

    #[test]
    fn three_or_more_segments_keep_order_and_numbering() {
        let body = "One two three four five six seven eight nine ten. \
                    Eleven twelve thirteen fourteen fifteen sixteen seventeen. \
                    Eighteen nineteen twenty twenty-one twenty-two twenty-three. \
                    Twenty-four twenty-five twenty-six twenty-seven twenty-eight.";
        let p = check_plan("[DE] SomePlayer", body, &cfg(70));
        assert!(p.segments.len() >= 3, "{:?}", p.segments);
        let n = p.segments.len();
        for (i, seg) in p.segments.iter().enumerate() {
            assert!(seg.contains(&format!("({}/{})", i + 1, n)), "{seg:?}");
        }
    }

    #[test]
    fn very_long_username_is_shortened_but_kept_in_prefix_used() {
        let name = "A_Really_Extremely_Long_Player_Name_That_Keeps_Going_And_Going_2026";
        let prefix = format!("[RU] {name}");
        let p = plan(&prefix, "This is a reasonably long translated sentence that must wrap across messages.", &cfg(80));
        assert!(p.prefix_shortened);
        assert!(p.prefix_used.ends_with('…'), "{}", p.prefix_used);
        for seg in &p.segments {
            assert!(seg.chars().count() <= 80, "{seg:?}");
        }
        // The body is still complete.
        let joined: Vec<String> =
            p.segments.iter().map(|s| body_of(s, &p.prefix_used)).collect();
        assert_eq!(
            joined.join(" "),
            sanitize_body("This is a reasonably long translated sentence that must wrap across messages.")
        );
    }

    #[test]
    fn emoji_are_preserved_and_not_split() {
        let family = "👨‍👩‍👧‍👦";
        let body = format!("{family} hello {family} this message has emoji {family} and more words {family} to force a split somewhere in the middle of it");
        let p = check_plan("[FR] Joueur", &body, &cfg(60));
        assert!(p.segments.len() >= 2);
        for seg in &p.segments {
            assert!(seg.contains(family) || !seg.contains('\u{200d}'), "{seg:?}");
        }
        let count_before = body.matches(family).count();
        let count_after: usize = p.segments.iter().map(|s| s.matches(family).count()).sum();
        assert_eq!(count_before, count_after);
    }

    #[test]
    fn japanese_without_spaces_wraps_at_grapheme_boundaries() {
        let body = "こんにちは！今日は一緒にゲームをしませんか？私たちはとても楽しい時間を過ごしています。あなたも参加してください。";
        let p = check_plan("[JA] プレイヤー", body, &cfg(40));
        assert!(p.segments.len() >= 2, "{:?}", p.segments);
        for seg in &p.segments {
            assert!(seg.chars().count() <= 40);
            assert!(seg.is_char_boundary(seg.len()));
        }
    }

    #[test]
    fn chinese_without_spaces_wraps_at_grapheme_boundaries() {
        let body = "你好，你今天过得怎么样？我们正在玩一个非常有趣的游戏，你想加入我们吗？我们会在服务器里等你。";
        let p = check_plan("[ZH] 玩家", body, &cfg(36));
        assert!(p.segments.len() >= 2, "{:?}", p.segments);
        for seg in &p.segments {
            assert!(seg.chars().count() <= 36);
        }
    }

    #[test]
    fn long_unbroken_text_is_split_without_loss() {
        let body = "a".repeat(300);
        let p = check_plan("", &body, &cfg(64));
        assert!(p.segments.len() >= 5);
        let total: usize = p.segments.iter().map(|s| body_of(s, &p.prefix_used).len()).sum();
        assert_eq!(total, 300);
        // Outgoing multi-part commands are numbered too.
        assert!(p.segments[0].starts_with("(1/"), "{:?}", p.segments[0]);
    }

    #[test]
    fn multibyte_bytes_are_respected() {
        // Cyrillic is 2 bytes per char: 127-byte budget allows at most 63 characters.
        let body = "Привет! ".repeat(30);
        let p = check_plan("[RU] Игрок", &body, &cfg(127));
        for seg in &p.segments {
            assert!(seg.len() <= 127, "{} bytes: {seg:?}", seg.len());
            assert!(seg.chars().count() <= 127);
        }
    }

    #[test]
    fn russian_expanding_into_longer_english() {
        let english = "Hello! I wanted to tell you that we are going to play on another server now, and we would really like you to join us there. We will wait for you near the spawn point.";
        let p = check_plan("[RU] Player123", english, &cfg(90));
        assert!(p.segments.len() >= 3);
        assert!(!p.prefix_shortened);
    }

    #[test]
    fn numbering_can_be_disabled() {
        let c = SegmentConfig { max_chars: 60, max_bytes: 60, numbering: false, arabic_fix: true };
        let p = plan("[ES] Player", "This is a long sentence that will need to be split over more than one chat message for sure.", &c);
        assert!(p.segments.len() >= 2);
        for seg in &p.segments {
            assert!(!seg.contains("(1/"), "{seg:?}");
            assert!(seg.ends_with(':') || seg.contains(": "), "{seg:?}");
        }
    }

    #[test]
    fn long_morse_message_segments_without_breaking_tokens() {
        let morse = crate::morse::encode("HELLO WORLD THIS IS A LONG MORSE MESSAGE THAT NEEDS SEVERAL PARTS").unwrap();
        let p = check_plan("", &morse, &cfg(40));
        assert!(p.segments.len() >= 2);
        for seg in &p.segments {
            assert!(seg.chars().count() <= 40);
            let body = body_of(seg, &p.prefix_used);
            for tok in body.split_whitespace() {
                assert!(tok == "/" || tok.chars().all(|c| c == '.' || c == '-'), "broken token {tok:?} in {seg:?}");
            }
        }
    }

    #[test]
    fn punctuation_is_preserved_and_sentence_breaks_preferred() {
        let body = "First sentence here! Second sentence follows. Third sentence ends it?";
        let p = check_plan("[IT] Mario", body, &cfg(52));
        assert!(p.segments.len() >= 2);
        // Each chunk should end on a terminator rather than mid-sentence.
        let bodies: Vec<String> = p.segments.iter().map(|s| body_of(s, &p.prefix_used)).collect();
        for b in &bodies[..bodies.len() - 1] {
            assert!(b.ends_with('!') || b.ends_with('.') || b.ends_with('?'), "mid-sentence break: {b:?}");
        }
    }

    #[test]
    fn empty_body_still_produces_a_prefix_only_segment() {
        let p = plan("[RU] Player", "", &cfg(127));
        assert_eq!(p.segments.len(), 1);
    }
}