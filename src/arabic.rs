//! "Arabic for TF2" — the classic Photoshop/game trick: TF2's chat renderer draws Arabic
//! code points one at a time, left to right: it does no contextual shaping (letters show
//! isolated instead of connected) and no bidi (words/letters come out mirrored).
//!
//! The work-around used by "Arabic in Photoshop" web tools: replace every Arabic letter with
//! its Unicode Arabic Presentation Form (isolated / final / initial / medial glyph, plus the
//! lam-alef ligatures, U+FE80..U+FEFC) and reverse the order of each Arabic run (keeping digit
//! runs and mirroring brackets), so a shaping-less left-to-right renderer draws connected
//! right-to-left Arabic.
//!
//! * [`fix_for_tf2`] — logical Arabic -> presentation forms, reversed (outgoing chat text).
//! * [`unfix_from_tf2`] — the inverse (incoming text that another app/player converted).
//!
//! Non-Arabic runs (Latin words, Cyrillic, CJK, emoji, ...) are left untouched.

/// Presentation forms for one base letter: `[isolated, final, initial, medial]`; 0 = the form
/// does not exist (e.g. alef only has isolated/final).
fn forms(c: char) -> Option<[u32; 4]> {
    Some(match c {
        'ء' => [0xFE80, 0, 0, 0],
        'آ' => [0xFE81, 0xFE82, 0, 0],
        'أ' => [0xFE83, 0xFE84, 0, 0],
        'ؤ' => [0xFE85, 0xFE86, 0, 0],
        'إ' => [0xFE87, 0xFE88, 0, 0],
        'ئ' => [0xFE89, 0xFE8A, 0xFE8B, 0xFE8C],
        'ا' => [0xFE8D, 0xFE8E, 0, 0],
        'ب' => [0xFE8F, 0xFE90, 0xFE91, 0xFE92],
        'ة' => [0xFE93, 0xFE94, 0, 0],
        'ت' => [0xFE95, 0xFE96, 0xFE97, 0xFE98],
        'ث' => [0xFE99, 0xFE9A, 0xFE9B, 0xFE9C],
        'ج' => [0xFE9D, 0xFE9E, 0xFE9F, 0xFEA0],
        'ح' => [0xFEA1, 0xFEA2, 0xFEA3, 0xFEA4],
        'خ' => [0xFEA5, 0xFEA6, 0xFEA7, 0xFEA8],
        'د' => [0xFEA9, 0xFEAA, 0, 0],
        'ذ' => [0xFEAB, 0xFEAC, 0, 0],
        'ر' => [0xFEAD, 0xFEAE, 0, 0],
        'ز' => [0xFEAF, 0xFEB0, 0, 0],
        'س' => [0xFEB1, 0xFEB2, 0xFEB3, 0xFEB4],
        'ش' => [0xFEB5, 0xFEB6, 0xFEB7, 0xFEB8],
        'ص' => [0xFEB9, 0xFEBA, 0xFEBB, 0xFEBC],
        'ض' => [0xFEBD, 0xFEBE, 0xFEBF, 0xFEC0],
        'ط' => [0xFEC1, 0xFEC2, 0xFEC3, 0xFEC4],
        'ظ' => [0xFEC5, 0xFEC6, 0xFEC7, 0xFEC8],
        'ع' => [0xFEC9, 0xFECA, 0xFECB, 0xFECC],
        'غ' => [0xFECD, 0xFECE, 0xFECF, 0xFED0],
        'ف' => [0xFED1, 0xFED2, 0xFED3, 0xFED4],
        'ق' => [0xFED5, 0xFED6, 0xFED7, 0xFED8],
        'ك' => [0xFED9, 0xFEDA, 0xFEDB, 0xFEDC],
        'ل' => [0xFEDD, 0xFEDE, 0xFEDF, 0xFEE0],
        'م' => [0xFEE1, 0xFEE2, 0xFEE3, 0xFEE4],
        'ن' => [0xFEE5, 0xFEE6, 0xFEE7, 0xFEE8],
        'ه' => [0xFEE9, 0xFEEA, 0xFEEB, 0xFEEC],
        'و' => [0xFEED, 0xFEEE, 0, 0],
        'ى' => [0xFEEF, 0xFEF0, 0, 0],
        'ي' => [0xFEF1, 0xFEF2, 0xFEF3, 0xFEF4],
        _ => return None,
    })
}

/// Tatweel (kashida) joins both ways and keeps its own code point.
const TATWEEL: char = '\u{0640}';

fn is_arabic_letter(c: char) -> bool {
    forms(c).is_some() || c == TATWEEL
}

/// Harakat / short vowels: written inside a word but transparent for joining.
fn is_transparent(c: char) -> bool {
    matches!(c, '\u{064B}'..='\u{065F}' | '\u{0670}')
}

fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || ('\u{0660}'..='\u{0669}').contains(&c) || ('\u{06F0}'..='\u{06F9}').contains(&c)
}

/// True for presentation-form code points produced by `fix_for_tf2`.
pub fn is_presentation_form(c: char) -> bool {
    ('\u{FE70}'..='\u{FEFC}').contains(&c)
}

pub fn contains_arabic(text: &str) -> bool {
    text.chars().any(is_arabic_letter)
}

pub fn contains_presentation_forms(text: &str) -> bool {
    text.chars().any(is_presentation_form)
}

/// A character that belongs to an Arabic run (bidi-neutral: digits, spaces, punctuation and
/// Arabic letters). Any letter of another script (Latin, Cyrillic, CJK, ...) ends the run.
fn is_run_char(c: char) -> bool {
    if is_arabic_letter(c) || is_transparent(c) {
        return true;
    }
    !(c.is_alphabetic() && !c.is_ascii_alphabetic() && !is_presentation_form(c))
        && !c.is_ascii_alphabetic()
}

/// Leading/trailing punctuation of a run is emitted unchanged (not part of the reversal).
fn is_trimmed_at_edge(c: char) -> bool {
    !(c.is_alphanumeric() || is_transparent(c) || c == TATWEEL || is_presentation_form(c))
}

fn prev_letter(cs: &[char], i: usize) -> Option<char> {
    let mut k = i;
    while k > 0 {
        k -= 1;
        if is_transparent(cs[k]) {
            continue;
        }
        return Some(cs[k]);
    }
    None
}

fn next_letter(cs: &[char], i: usize) -> Option<char> {
    let mut k = i + 1;
    while k < cs.len() {
        if is_transparent(cs[k]) {
            k += 1;
            continue;
        }
        return Some(cs[k]);
    }
    None
}

/// Lam-alef ligatures: (isolated, final) presentation forms.
fn lam_alef(c: char) -> Option<(u32, u32)> {
    Some(match c {
        'آ' => (0xFEF5, 0xFEF6),
        'أ' => (0xFEF7, 0xFEF8),
        'إ' => (0xFEF9, 0xFEFA),
        'ا' => (0xFEFB, 0xFEFC),
        _ => return None,
    })
}

/// Contextually shapes an Arabic run into presentation forms (logical order, not reversed).
fn shape(seg: &str) -> String {
    let cs: Vec<char> = seg.chars().collect();
    let mut out = String::with_capacity(seg.len());
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == TATWEEL || is_transparent(c) {
            out.push(c);
            i += 1;
            continue;
        }
        if let Some(f) = forms(c) {
            // lam + alef ligature
            if c == 'ل' {
                if let Some(nx) = next_letter(&cs, i) {
                    if let Some((iso, fin)) = lam_alef(nx) {
                        // position of the alef char (after transparent chars)
                        let mut j = i + 1;
                        while j < cs.len() && is_transparent(cs[j]) {
                            j += 1;
                        }
                        let prev_joins = prev_letter(&cs, i).map(|p| p == TATWEEL || forms(p).map(|pf| pf[2] != 0).unwrap_or(false)).unwrap_or(false);
                        let ch = if prev_joins { fin } else { iso };
                        out.push(char::from_u32(ch).unwrap_or(c));
                        i = j + 1;
                        continue;
                    }
                }
            }
            let prev_joins = prev_letter(&cs, i)
                .map(|p| p == TATWEEL || forms(p).map(|pf| pf[2] != 0).unwrap_or(false))
                .unwrap_or(false);
            let next_accepts = next_letter(&cs, i)
                .map(|n| n == TATWEEL || forms(n).map(|nf| nf[1] != 0).unwrap_or(false))
                .unwrap_or(false);
            let connects_prev = prev_joins && f[1] != 0;
            let connects_next = f[2] != 0 && next_accepts;
            let code = if connects_prev && connects_next && f[3] != 0 {
                f[3]
            } else if connects_prev {
                f[1]
            } else if connects_next {
                f[2]
            } else {
                f[0]
            };
            out.push(char::from_u32(code).unwrap_or(c));
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Maps presentation forms back to base letters (lam-alef ligatures become two letters).
fn unshape(seg: &str) -> String {
    let mut out = String::with_capacity(seg.len());
    for c in seg.chars() {
        let mapped: String = match c {
            '\u{FEF5}' | '\u{FEF6}' => "لآ".into(),
            '\u{FEF7}' | '\u{FEF8}' => "لأ".into(),
            '\u{FEF9}' | '\u{FEFA}' => "لإ".into(),
            '\u{FEFB}' | '\u{FEFC}' => "لا".into(),
            '\u{FE80}' => "ء".into(),
            '\u{FE81}' | '\u{FE82}' => "آ".into(),
            '\u{FE83}' | '\u{FE84}' => "أ".into(),
            '\u{FE85}' | '\u{FE86}' => "ؤ".into(),
            '\u{FE87}' | '\u{FE88}' => "إ".into(),
            '\u{FE89}' | '\u{FE8A}' | '\u{FE8B}' | '\u{FE8C}' => "ئ".into(),
            '\u{FE8D}' | '\u{FE8E}' => "ا".into(),
            '\u{FE8F}' | '\u{FE90}' | '\u{FE91}' | '\u{FE92}' => "ب".into(),
            '\u{FE93}' | '\u{FE94}' => "ة".into(),
            '\u{FE95}' | '\u{FE96}' | '\u{FE97}' | '\u{FE98}' => "ت".into(),
            '\u{FE99}' | '\u{FE9A}' | '\u{FE9B}' | '\u{FE9C}' => "ث".into(),
            '\u{FE9D}' | '\u{FE9E}' | '\u{FE9F}' | '\u{FEA0}' => "ج".into(),
            '\u{FEA1}' | '\u{FEA2}' | '\u{FEA3}' | '\u{FEA4}' => "ح".into(),
            '\u{FEA5}' | '\u{FEA6}' | '\u{FEA7}' | '\u{FEA8}' => "خ".into(),
            '\u{FEA9}' | '\u{FEAA}' => "د".into(),
            '\u{FEAB}' | '\u{FEAC}' => "ذ".into(),
            '\u{FEAD}' | '\u{FEAE}' => "ر".into(),
            '\u{FEAF}' | '\u{FEB0}' => "ز".into(),
            '\u{FEB1}' | '\u{FEB2}' | '\u{FEB3}' | '\u{FEB4}' => "س".into(),
            '\u{FEB5}' | '\u{FEB6}' | '\u{FEB7}' | '\u{FEB8}' => "ش".into(),
            '\u{FEB9}' | '\u{FEBA}' | '\u{FEBB}' | '\u{FEBC}' => "ص".into(),
            '\u{FEBD}' | '\u{FEBE}' | '\u{FEBF}' | '\u{FEC0}' => "ض".into(),
            '\u{FEC1}' | '\u{FEC2}' | '\u{FEC3}' | '\u{FEC4}' => "ط".into(),
            '\u{FEC5}' | '\u{FEC6}' | '\u{FEC7}' | '\u{FEC8}' => "ظ".into(),
            '\u{FEC9}' | '\u{FECA}' | '\u{FECB}' | '\u{FECC}' => "ع".into(),
            '\u{FECD}' | '\u{FECE}' | '\u{FECF}' | '\u{FED0}' => "غ".into(),
            '\u{FED1}' | '\u{FED2}' | '\u{FED3}' | '\u{FED4}' => "ف".into(),
            '\u{FED5}' | '\u{FED6}' | '\u{FED7}' | '\u{FED8}' => "ق".into(),
            '\u{FED9}' | '\u{FEDA}' | '\u{FEDB}' | '\u{FEDC}' => "ك".into(),
            '\u{FEDD}' | '\u{FEDE}' | '\u{FEDF}' | '\u{FEE0}' => "ل".into(),
            '\u{FEE1}' | '\u{FEE2}' | '\u{FEE3}' | '\u{FEE4}' => "م".into(),
            '\u{FEE5}' | '\u{FEE6}' | '\u{FEE7}' | '\u{FEE8}' => "ن".into(),
            '\u{FEE9}' | '\u{FEEA}' | '\u{FEEB}' | '\u{FEEC}' => "ه".into(),
            '\u{FEED}' | '\u{FEEE}' => "و".into(),
            '\u{FEEF}' | '\u{FEF0}' => "ى".into(),
            '\u{FEF1}' | '\u{FEF2}' | '\u{FEF3}' | '\u{FEF4}' => "ي".into(),
            other => other.to_string(),
        };
        out.push_str(&mapped);
    }
    out
}

/// Parentheses/brackets are mirrored when a string is laid out right-to-left.
fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        other => other,
    }
}

/// Reverses a character sequence for visual (left-to-right) layout: consecutive digits keep
/// their order, brackets are mirrored.
fn reverse_visual(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = cs.len();
    while i > 0 {
        let c = cs[i - 1];
        if is_digit(c) {
            let mut j = i - 1;
            while j > 0 && is_digit(cs[j - 1]) {
                j -= 1;
            }
            for &d in &cs[j..i] {
                out.push(d);
            }
            i = j;
        } else {
            out.push(mirror(c));
            i -= 1;
        }
    }
    out
}

/// Transforms the Arabic runs of `text`: `make_visual` receives the trimmed run and returns
/// the visual-order replacement.
fn transform_runs<F: Fn(&str) -> String>(text: &str, present: fn(char) -> bool, make_visual: F) -> String {
    let cs: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 8);
    let mut i = 0;
    while i < cs.len() {
        if is_run_char(cs[i]) {
            let mut j = i;
            while j < cs.len() && is_run_char(cs[j]) {
                j += 1;
            }
            // emit trimmed leading edge unchanged
            let mut a = i;
            while a < j && is_trimmed_at_edge(cs[a]) {
                out.push(cs[a]);
                a += 1;
            }
            let mut b = j;
            while b > a && is_trimmed_at_edge(cs[b - 1]) {
                b -= 1;
            }
            let seg: String = cs[a..b].iter().collect();
            if cs[a..b].iter().any(|&c| present(c)) {
                out.push_str(&make_visual(&seg));
            } else {
                out.push_str(&seg);
            }
            for k in b..j {
                out.push(cs[k]);
            }
            i = j;
        } else {
            out.push(cs[i]);
            i += 1;
        }
    }
    out
}

/// Logical Arabic -> reversed Arabic Presentation Forms for sending to TF2 (no-op when the
/// text has no Arabic letters).
pub fn fix_for_tf2(text: &str) -> String {
    if !contains_arabic(text) {
        return text.to_string();
    }
    transform_runs(text, is_arabic_letter, |seg| reverse_visual(&shape(seg)))
}

/// Inverse of [`fix_for_tf2`]: converts presentation-form text (from another player's app)
/// back to logical Arabic. Text without presentation forms is returned unchanged.
pub fn unfix_from_tf2(text: &str) -> String {
    if !contains_presentation_forms(text) {
        return text.to_string();
    }
    // Unfix: reverse the visual order first (the presentation glyphs are single units; the
    // lam-alef ligature expands to two letters only afterwards), then map back to letters.
    transform_runs(text, is_presentation_form, |seg| unshape(&reverse_visual(seg)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_and_reverses_basic_words() {
        // مر ح ب ا -> initial meem, final reh, initial hah, medial beh, final alef (reversed)
        assert_eq!(
            fix_for_tf2("مرحبا"),
            "\u{FE8E}\u{FE92}\u{FEA3}\u{FEAE}\u{FEE3}"
        );
        // سلام: seen-initial + lam-alef final ligature + meem isolated
        assert_eq!(fix_for_tf2("سلام"), "\u{FEE1}\u{FEFC}\u{FEB3}");
        // lam-alef alone falls back to the isolated ligature
        assert_eq!(fix_for_tf2("لا"), "\u{FEFB}");
    }

    #[test]
    fn keeps_digit_runs_and_brackets() {
        // digits stay in reading order and end up left of the Arabic run
        assert_eq!(
            fix_for_tf2("سلام 123"),
            format!("123 {}", "\u{FEE1}\u{FEFC}\u{FEB3}")
        );
        assert_eq!(
            fix_for_tf2("(سلام)"),
            format!("({})", "\u{FEE1}\u{FEFC}\u{FEB3}")
        );
    }

    #[test]
    fn leaves_non_arabic_text_alone() {
        assert_eq!(fix_for_tf2("hello world"), "hello world");
        assert_eq!(fix_for_tf2("Привет"), "Привет");
        assert_eq!(fix_for_tf2("[RU] Игрок"), "[RU] Игрок");
        // mixed: Latin prefix stays, the Arabic run after "Name: " is converted
        let fixed = fix_for_tf2("Name: سلام");
        assert!(fixed.starts_with("Name: "), "{fixed:?}");
        assert!(fixed.contains('\u{FEFC}'));
    }

    #[test]
    fn unfix_roundtrips() {
        for s in ["مرحبا", "سلام", "سلام 123", "(سلام)", "Name: سلام", "كيف حالك؟", "لا إله إلا الله"] {
            let fixed = fix_for_tf2(s);
            assert_ne!(fixed, s, "expected a change for {s:?}");
            assert_eq!(unfix_from_tf2(&fixed), s, "roundtrip failed for {s:?}");
        }
        // unfix is a no-op on logical Arabic and on plain English
        assert_eq!(unfix_from_tf2("مرحبا"), "مرحبا");
        assert_eq!(unfix_from_tf2("hello"), "hello");
    }

    #[test]
    fn detects_presentation_forms() {
        assert!(contains_presentation_forms(&fix_for_tf2("سلام")));
        assert!(!contains_presentation_forms("سلام"));
        assert!(contains_arabic("salim سلام"));
        assert!(!contains_arabic("hello"));
    }
}
