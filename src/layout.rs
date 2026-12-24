//! Wrong-keyboard-layout fixes.
//!
//! Two very common chat mistakes:
//!   * English typed while the Russian (ЙЦУКЕН) layout is active -> Cyrillic gibberish
//!     ("MY STEAM CRUSHED" -> "ЬМ ЕЕУФЬ КСРГЫРУВ"). A translator cannot translate that,
//!     it returns the input unchanged; mapping the letters back to the QWERTY keys they
//!     sit on recovers the English text.
//!   * Russian typed while the English layout is active -> Latin gibberish
//!     ("ghbdtn vbh" -> "привет мир"). The offline detector cannot identify Latin
//!     gibberish at all; mapping the keys the other way recovers Russian, which can then
//!     be translated normally.

const EN_ROWS: [&str; 3] = ["qwertyuiop[]", "asdfghjkl;'", "zxcvbnm,./"];
const RU_ROWS: [&str; 3] = ["йцукенгшщзхъ", "фывапролджэ", "ячсмитьбю."];

pub fn has_cyrillic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))
}

pub fn has_ascii_letters(s: &str) -> bool {
    s.chars().any(|c| c.is_ascii_alphabetic())
}

/// Maps every Cyrillic letter to the Latin key at the same position on a US QWERTY keyboard
/// (ЙЦУКЕН -> QWERTY). Other characters pass through unchanged; case is mirrored.
pub fn ru_to_en(text: &str) -> String {
    text.chars()
        .map(|c| {
            let lc = c.to_lowercase().next().unwrap_or(c);
            for row in 0..3 {
                if let Some(i) = RU_ROWS[row].chars().position(|x| x == lc) {
                    if let Some(target) = EN_ROWS[row].chars().nth(i) {
                        return if c.is_uppercase() { target.to_ascii_uppercase() } else { target };
                    }
                }
            }
            c
        })
        .collect()
}

/// Maps every Latin letter to the Cyrillic letter at the same position on a Russian ЙЦУКЕН
/// keyboard (QWERTY -> ЙЦУКЕН). Other characters pass through unchanged; case is mirrored.
pub fn en_to_ru(text: &str) -> String {
    text.chars()
        .map(|c| {
            let lc = c.to_ascii_lowercase();
            for row in 0..3 {
                if let Some(i) = EN_ROWS[row].chars().position(|x| x == lc) {
                    if let Some(target) = RU_ROWS[row].chars().nth(i) {
                        return if c.is_ascii_uppercase() {
                            target.to_uppercase().next().unwrap_or(target)
                        } else {
                            target
                        };
                    }
                }
            }
            c
        })
        .collect()
}

/// True when `text` reads like real (typed) English: Latin only and most words contain a
/// vowel. Latin gibberish produced by Cyrillic keys ("ghbdtn", "vbh", "kjl") has no vowels
/// at all, which separates the two directions cleanly.
pub fn looks_like_english(text: &str) -> bool {
    if has_cyrillic(text) || !has_ascii_letters(text) {
        return false;
    }
    let mut words = 0usize;
    let mut vowel_words = 0usize;
    for w in text.split(|c: char| !c.is_ascii_alphabetic()) {
        if w.len() < 2 {
            continue;
        }
        words += 1;
        if w.chars().any(|c| matches!(c.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u' | 'y')) {
            vowel_words += 1;
        }
    }
    words > 0 && vowel_words * 2 >= words
}


/// True when the Cyrillic words of `text` look like English typed with the Russian layout:
/// every Cyrillic word maps back to a Latin word, most mapped words carry a vowel, and at
/// least one is a common English word ("ЬН ЕЕУФЬ КСРГЫРУВ" -> "MY TTEAM RCHUSHED"). Real
/// Russian chat maps to vowel-less gibberish ("привет" -> "ghbdtn") and never matches.
pub fn cyrillic_words_look_like_en_layout(text: &str) -> bool {
    let mut cyr_words = 0usize;
    let mut mapped_ok = 0usize;
    let mut vowel_words = 0usize;
    let mut dict_hits = 0usize;
    for w in text.split(|c: char| !c.is_alphanumeric()) {
        if w.is_empty() || !w.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c)) {
            continue;
        }
        cyr_words += 1;
        let mapped = ru_to_en(w);
        if mapped.len() >= 2 && mapped.chars().all(|c| c.is_ascii_alphabetic()) {
            mapped_ok += 1;
            if mapped.chars().any(|c| matches!(c.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u' | 'y')) {
                vowel_words += 1;
            }
            if crate::lang::english_word(&mapped) {
                dict_hits += 1;
            }
        }
    }
    cyr_words >= 3
        && mapped_ok == cyr_words
        && vowel_words * 10 >= mapped_ok * 7
        && dict_hits >= 1
}


/// True when `text` could be Russian typed with the English layout: it is Latin only and has
/// almost no vowels, because Russian vowels sit on the QWERTY keys f/t/b/j/e/s/'/./z (only
/// "у" -> "e" lands on a vowel). Real English words and English typos ("sereous", "edgbeu")
/// are full of vowels and are never treated as layout-typed Russian.
pub fn looks_like_layout_typed_ru(text: &str) -> bool {
    // Non-ASCII Latin letters (ä, ö, ü, å, ñ, ...) mark a real European language
    // ("sämst" = Swedish "worst"), not Russian typed on QWERTY.
    if !text.is_ascii() {
        return false;
    }
    let mut letters = 0usize;
    let mut vowels = 0usize;
    for c in text.chars() {
        if !c.is_ascii_alphabetic() {
            continue;
        }
        letters += 1;
        if matches!(c.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u' | 'y') {
            vowels += 1;
        }
    }
    letters >= 4 && vowels * 5 <= letters
}


fn ru_common_set() -> &'static std::collections::HashSet<&'static str> {
    static SET: std::sync::OnceLock<std::collections::HashSet<&'static str>> = std::sync::OnceLock::new();
    SET.get_or_init(|| crate::ru_words::RU_COMMON.split_whitespace().collect())
}

/// Like `looks_like_russian_text`, but also requires at least one word to be a common Russian
/// word. "ghbdtn vbh" -> "привет мир" passes; a hashtag-like Latin word mapped to letter soup
/// ("trackstands" -> "екфсл...") does not.
pub fn looks_like_russian_words(text: &str) -> bool {
    if !looks_like_russian_text(text) {
        return false;
    }
    let set = ru_common_set();
    text.split(|c: char| !c.is_alphabetic())
        .map(|w| w.to_lowercase())
        .any(|w| !w.is_empty() && set.contains(w.as_str()))
}

/// Plausibility check for Cyrillic recovered from wrong-layout Latin. Every word needs at
/// least one Russian vowel and no word may start with ы/ь/ъ (those essentially never start a
/// Russian word). Keyboard mash maps to consonant soup or "words" like "ысгте" ("scunt")
/// that fail this, while real Russian ("привет мир", "тут") passes.
pub fn looks_like_russian_text(text: &str) -> bool {
    let mut words = 0usize;
    for w in text.split(|c: char| !c.is_alphabetic()) {
        if w.is_empty() {
            continue;
        }
        words += 1;
        let lower = w.to_lowercase();
        // One-letter Russian prepositions/conjunctions have no vowel: а, в, и, к, о, с, у, я.
        if lower.chars().count() == 1 && matches!(lower.as_str(), "а" | "в" | "и" | "к" | "о" | "с" | "у" | "я") {
            continue;
        }
        let first = lower.chars().next().unwrap_or(' ');
        if matches!(first, 'ы' | 'ь' | 'ъ') {
            return false;
        }
        let has_vowel = lower.chars().any(|c| matches!(c, 'а' | 'е' | 'ё' | 'и' | 'о' | 'у' | 'ы' | 'э' | 'ю' | 'я'));
        if !has_vowel {
            return false;
        }
    }
    words > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ru_to_en_maps_the_keys_back() {
        assert_eq!(ru_to_en("ЬН ЕЕУФЬ КСРГЫРУВ"), "MY TTEAM RCHUSHED");
        assert_eq!(ru_to_en("руддщ"), "hello");
        assert_eq!(ru_to_en("Привет"), "Ghbdtn");
    }

    #[test]
    fn en_to_ru_maps_the_keys_back() {
        assert_eq!(en_to_ru("ghbdtn vbh"), "привет мир");
        assert_eq!(en_to_ru("hello"), "руддщ");
    }

    #[test]
    fn recovered_cyrillic_word_plausibility() {
        assert!(looks_like_russian_text("привет мир"));
        assert!(looks_like_russian_text("тут"));
        assert!(looks_like_russian_text("как дела"));
        assert!(!looks_like_russian_text("ысгте"));
        assert!(!looks_like_russian_text("ыукущгы"));
        assert!(!looks_like_russian_text("дьфщщ"));
        assert!(!looks_like_russian_text("гмзшгп"));
        assert!(!looks_like_russian_text("пп цз"));
        // one-letter prepositions are real Russian, not layout junk
        assert!(looks_like_russian_text("они злые к неграм"));
        assert!(looks_like_russian_text("к в с"));
        assert!(looks_like_russian_text("у меня есть"));
        // English typed with the Russian layout is not Russian text
        assert!(!looks_like_russian_text("ьн ееуфь ксргырув"));
        assert!(!looks_like_russian_text("рщц"));
    }

    #[test]
    fn recovered_cyrillic_needs_real_russian_words() {
        assert!(looks_like_russian_words("привет мир"));
        assert!(looks_like_russian_words("тут"));
        assert!(looks_like_russian_words("как дела"));
        assert!(looks_like_russian_words(&en_to_ru("ghbdtn vbh")));
        assert!(!looks_like_russian_words("екфтыкшпреы"));
        assert!(!looks_like_russian_words("ысгте"));
        assert!(!looks_like_russian_words(&en_to_ru("trackstands")));
        assert!(!looks_like_russian_words(&en_to_ru("scunt")));
    }

    #[test]
    fn layout_typed_russian_vs_english_typos() {
        assert!(looks_like_layout_typed_ru("ghbdtn vbh"));
        assert!(looks_like_layout_typed_ru("pfdbcm"));
        assert!(!looks_like_layout_typed_ru("sereous"));
        assert!(!looks_like_layout_typed_ru("edgbeu"));
        assert!(!looks_like_layout_typed_ru("lmaoo"));
        assert!(!looks_like_layout_typed_ru("uvpuigp"));
        assert!(!looks_like_layout_typed_ru("sämst"));
        assert!(!looks_like_layout_typed_ru("sämst!"));
        assert!(!looks_like_layout_typed_ru("blåbär"));
        assert!(!looks_like_layout_typed_ru("v"));
    }

    #[test]
    fn gibberish_words_detected_but_real_russian_not() {
        assert!(cyrillic_words_look_like_en_layout("ME STEAM CRUSHED ЬН ЕЕУФЬ КСРГЫРУВ"));
        assert!(cyrillic_words_look_like_en_layout("ЬН ЕЕУФЬ КСРГЫРУВ"));
        assert!(!cyrillic_words_look_like_en_layout("привет мир"));
        assert!(!cyrillic_words_look_like_en_layout("hello my friend как дела"));
        assert!(!cyrillic_words_look_like_en_layout("мне тут друг"));
        assert!(!cyrillic_words_look_like_en_layout("как дела бро"));
    }

    #[test]
    fn english_typing_vs_latin_gibberish() {
        assert!(looks_like_english("MY TTEAM RCHUSHED"));
        assert!(looks_like_english("ME STEAM CRUSHED"));
        assert!(!looks_like_english("ghbdtn vbh"));
        assert!(!looks_like_english("ЬН ЕЕУФЬ"));
        assert!(!looks_like_english("123"));
    }
}
