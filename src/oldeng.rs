//! `/oldeng` - offline medieval / Early Modern English rewriter.
//!
//! Turns ordinary chat into mock-archaic "thou / art / doth / prithee / gramercy" English with
//! no AI and no network: pronoun conversion (you -> thou/thee, your -> thy/thine), verb
//! conjugation for thou/he/she/it (-est/-eth), contraction expansion and a flavour vocabulary
//! table, applied over 1-3 word phrases first. Deterministic: same input -> same output.

/// Phrases keyed by lowercased words (1-3 words), longest match first.
const PHRASES: &[(&str, &str)] = &[
    ("see you later", "fare thee well anon"),
    ("what are you doing", "what dost thou"),
    ("how are you", "how farest thou"),
    ("what are you", "what art thou"),
    ("who are you", "who art thou"),
    ("where are you", "where art thou"),
    ("why are you", "why art thou"),
    ("what do you", "what dost thou"),
    ("good morning", "good morrow"),
    ("good afternoon", "good morrow"),
    ("good evening", "good even"),
    ("good day", "good morrow"),
    ("see you", "fare thee well"),
    ("of course", "forsooth"),
    ("i want to", "I would fain"),
    ("i will", "I shall"),
    ("thank you", "gramercy"),
    ("thank thee", "gramercy"),
    ("you are", "thou art"),
    ("you were", "thou wert"),
    ("you have", "thou hast"),
    ("you had", "thou hadst"),
    ("you will", "thou shalt"),
    ("you would", "thou wouldst"),
    ("you can", "thou canst"),
    ("you could", "thou couldst"),
    ("you should", "thou shouldst"),
    ("you must", "thou must"),
    ("you do", "thou dost"),
    ("you did", "thou didst"),
    ("you know", "thou knowest"),
    ("you think", "thou thinkest"),
    ("you see", "thou seest"),
    ("you say", "thou sayest"),
    ("you go", "thou goest"),
    ("you come", "thou comest"),
    ("you love", "thou lovest"),
    ("you want", "thou desirest"),
    ("are you", "art thou"),
    ("do you", "dost thou"),
    ("have you", "hast thou"),
    ("will you", "wilt thou"),
    ("can you", "canst thou"),
    ("did you", "didst thou"),
    ("could you", "couldst thou"),
    ("would you", "wouldst thou"),
    ("should you", "shouldst thou"),
    ("do not", "do not"),
];

/// Base verbs conjugated with -est (thou) / -eth (he, she, it).
const VERBS: &[&str] = &[
    "know", "think", "say", "go", "come", "see", "make", "take", "give", "want", "love", "need",
    "help", "play", "try", "use", "find", "get", "tell", "ask", "speak", "call", "work", "keep",
    "leave", "feel", "hear", "look", "seem", "live", "die", "run", "move", "turn", "show",
    "bring", "buy", "wait", "watch", "drink", "eat", "sleep", "fight", "shoot", "hit", "mean",
    "believe", "hope", "wish", "pray", "swear", "dare", "fear", "serve", "follow", "trust",
    "promise", "remember", "forget", "understand",
];

/// Single-word substitutions (lowercase).
const WORDS: &[(&str, &str)] = &[
    // Contractions -> full archaic forms
    ("you're", "thou art"),
    ("you've", "thou hast"),
    ("you'll", "thou shalt"),
    ("you'd", "thou wouldst"),
    ("i'm", "I am"),
    ("i'll", "I shall"),
    ("i've", "I have"),
    ("i'd", "I would"),
    ("can't", "cannot"),
    ("won't", "will not"),
    ("don't", "do not"),
    ("doesn't", "doth not"),
    ("didn't", "did not"),
    ("isn't", "is not"),
    ("aren't", "art not"),
    ("wasn't", "was not"),
    ("weren't", "were not"),
    ("haven't", "have not"),
    ("hasn't", "hath not"),
    ("couldn't", "could not"),
    ("wouldn't", "would not"),
    ("shouldn't", "should not"),
    ("it's", "it is"),
    ("that's", "that is"),
    ("what's", "what is"),
    ("there's", "there is"),
    ("let's", "let us"),
    ("he's", "he is"),
    ("she's", "she is"),
    ("we're", "we be"),
    ("they're", "they be"),
    ("ain't", "am not"),
    // Pronouns
    ("yourself", "thyself"),
    ("yourselves", "yourselves"),
    ("yours", "thine"),
    ("your", "thy"),
    ("you", "thou"),
    ("i", "I"),
    // Greetings / interjections
    ("hello", "good morrow"),
    ("hi", "good morrow"),
    ("hey", "good morrow"),
    ("greetings", "good morrow"),
    ("bye", "farewell"),
    ("goodbye", "fare thee well"),
    ("thx", "gramercy"),
    ("thanks", "gramercy"),
    ("please", "prithee"),
    ("pls", "prithee"),
    ("plz", "prithee"),
    ("sorry", "I do repent"),
    ("yes", "aye"),
    ("yeah", "aye"),
    ("yep", "aye"),
    ("yea", "aye"),
    ("no", "nay"),
    ("nope", "nay"),
    ("ok", "very well"),
    ("okay", "very well"),
    ("lol", "ha, ha!"),
    ("lmao", "ha, ha!"),
    ("rofl", "ha, ha!"),
    ("gg", "well fought"),
    ("ez", "child's play"),
    ("wp", "well played"),
    ("omg", "good heavens"),
    ("wtf", "what devilry"),
    ("btw", "by the by"),
    ("tbh", "in sooth"),
    ("ngl", "in sooth"),
    ("imo", "methinks"),
    ("idk", "I know not"),
    ("afk", "absent"),
    // Nouns / adjectives / adverbs
    ("friend", "good fellow"),
    ("friends", "good fellows"),
    ("guy", "fellow"),
    ("guys", "fellows"),
    ("dude", "sirrah"),
    ("bro", "brother"),
    ("people", "folk"),
    ("everyone", "all"),
    ("everybody", "all"),
    ("something", "somewhat"),
    ("anything", "aught"),
    ("nothing", "naught"),
    ("everything", "all things"),
    ("enemy", "foe"),
    ("enemies", "foes"),
    ("team", "company"),
    ("game", "sport"),
    ("money", "coin"),
    ("now", "presently"),
    ("soon", "anon"),
    ("later", "hereafter"),
    ("today", "this day"),
    ("tomorrow", "the morrow"),
    ("tonight", "this night"),
    ("maybe", "perchance"),
    ("perhaps", "perchance"),
    ("because", "for"),
    ("before", "ere"),
    ("while", "whilst"),
    ("always", "ever"),
    ("never", "ne'er"),
    ("often", "oft"),
    ("very", "most"),
    ("really", "verily"),
    ("indeed", "forsooth"),
    ("quickly", "apace"),
    ("good", "goodly"),
    ("bad", "ill"),
    ("big", "great"),
    ("small", "little"),
    ("smart", "wise"),
    ("stupid", "foolish"),
    ("crazy", "mad"),
    ("cool", "wondrous"),
    ("awesome", "marvellous"),
    ("kill", "slay"),
    ("kills", "slays"),
    ("killed", "slew"),
    ("killing", "slaying"),
    // Verb forms not covered by conjugation
    ("has", "hath"),
    ("does", "doth"),
    ("is", "is"),
    ("am", "am"),
];

fn split_token(tok: &str) -> (&str, &str, &str) {
    let mut start = 0usize;
    let mut end = tok.len();
    for (i, c) in tok.char_indices() {
        if c.is_alphabetic() || c == '\'' {
            start = i;
            break;
        }
        start = i + c.len_utf8();
    }
    for (i, c) in tok.char_indices().rev() {
        if c.is_alphabetic() || c == '\'' {
            end = i + c.len_utf8();
            break;
        }
    }
    if start >= end {
        return (tok, "", "");
    }
    (&tok[..start], &tok[start..end], &tok[end..])
}

fn apply_case(src: &str, repl: &str) -> String {
    let src_parts: Vec<&str> = repl.split(' ').collect();
    let src_letters: Vec<char> = src.chars().filter(|c| c.is_alphabetic()).collect();
    let all_upper = src_letters.len() > 1 && src_letters.iter().all(|c| c.is_uppercase());
    if all_upper {
        return repl.to_uppercase();
    }
    let first_upper = src.chars().find(|c| c.is_alphabetic()).map(|c| c.is_uppercase()).unwrap_or(false);
    if first_upper && !src_parts.is_empty() {
        let mut ch = src_parts[0].chars();
        let out = match ch.next() {
            Some(f) => f.to_uppercase().collect::<String>() + ch.as_str(),
            None => String::new(),
        };
        return format!("{}{}", out, if src_parts.len() > 1 { format!(" {}", src_parts[1..].join(" ")) } else { String::new() });
    }
    repl.to_string()
}

fn starts_vowel(tok: &str) -> bool {
    let (_, core, _) = split_token(tok);
    core.chars()
        .next()
        .map(|c| matches!(c.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u'))
        .unwrap_or(false)
}

fn lookup_phrase(words: &[String]) -> Option<&'static str> {
    PHRASES
        .iter()
        .find(|(k, _)| {
            let ks: Vec<&str> = k.split(' ').collect();
            ks.len() == words.len() && ks.iter().zip(words.iter()).all(|(a, b)| a == b)
        })
        .map(|(_, v)| *v)
}

fn conjugate(base: &str, est: bool) -> String {
    if est {
        if base.ends_with('e') {
            format!("{}st", base)
        } else {
            format!("{}est", base)
        }
    } else if base.ends_with('e') {
        format!("{}th", base)
    } else {
        format!("{}eth", base)
    }
}

fn is_object_trigger(w: &str) -> bool {
    matches!(
        w,
        "to" | "for" | "with" | "at" | "of" | "from" | "by" | "on" | "about" | "near" | "thank"
            | "see" | "tell" | "ask" | "give" | "call" | "help" | "love" | "hate" | "kill"
            | "join" | "need" | "want" | "miss" | "trust" | "follow" | "serve" | "find"
            | "meet" | "greet" | "pray" | "beseech" | "forgive" | "remember" | "between"
            | "against" | "without" | "into" | "unto" | "upon" | "like" | "than"
    )
}

/// Rewrites `input` into mock-medieval English (`thou`, `art`, `doth`, `prithee`, `gramercy`).
/// Deterministic, offline; text without letters is returned trimmed unchanged.
pub fn rewrite(input: &str) -> String {
    let tokens: Vec<&str> = input.split_whitespace().collect();
    if tokens.is_empty() || !input.chars().any(|c| c.is_alphabetic()) {
        return input.trim().to_string();
    }
    let mut out: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        let (pre, core, post) = split_token(tokens[i]);
        let lower = core.to_lowercase();
        let mut prev: Option<String> = None; // lowercase core of the last emitted normal token
        let mut pushed = false;
        if !lower.is_empty() {
            // 3-word, then 2-word phrases.
            for n in [3usize, 2] {
                if i + n <= tokens.len() {
                    let mut key: Vec<String> = Vec::with_capacity(n);
                    let mut ok = true;
                    for k in 0..n {
                        let (_, c, _) = split_token(tokens[i + k]);
                        if c.is_empty() {
                            ok = false;
                            break;
                        }
                        key.push(c.to_lowercase());
                    }
                    if ok {
                        if let Some(repl) = lookup_phrase(&key) {
                            let (_, _, post_last) = split_token(tokens[i + n - 1]);
                            out.push(format!("{pre}{}{post_last}", apply_case(core, repl)));
                            // remember the last word of the replacement for context
                            let lw = repl.split(' ').last().unwrap_or("").to_lowercase();
                            prev = Some(lw);
                            i += n;
                            pushed = true;
                            break;
                        }
                    }
                }
            }
        }
        if pushed {
            continue;
        }
        let prev_was = prev.clone();
        if core.is_empty() {
            out.push(tokens[i].to_string());
        } else {
            // Context-sensitive rules first.
            let eff_prev = if out.is_empty() {
                None
            } else {
                // last emitted token's lowercase core
                let lt = out.iter().rev().find(|t| t.chars().any(|c| c.is_alphabetic()));
                lt.and_then(|t| {
                    let (_, c, _) = split_token(t.split(' ').last().unwrap_or(t));
                    Some(c.to_lowercase())
                })
                .filter(|s| !s.is_empty())
            };
            let p = prev_was.clone().or(eff_prev).unwrap_or_default();
            let out_word: Option<String> = if lower == "you" {
                if is_object_trigger(&p) {
                    Some("thee".to_string())
                } else {
                    Some("thou".to_string())
                }
            } else if lower == "your" {
                let next_vowel = i + 1 < tokens.len() && starts_vowel(tokens[i + 1]);
                Some(if next_vowel { "thine" } else { "thy" }.to_string())
            } else if lower == "my" {
                let next_vowel = i + 1 < tokens.len() && starts_vowel(tokens[i + 1]);
                Some(if next_vowel { "mine" } else { "my" }.to_string())
            } else if lower == "are" {
                Some(if p == "thou" { "art" } else { "be" }.to_string())
            } else if lower == "have" {
                Some(match p.as_str() {
                    "thou" => "hast",
                    "he" | "she" | "it" => "hath",
                    _ => "have",
                }.to_string())
            } else if lower == "do" {
                Some(match p.as_str() {
                    "thou" => "dost",
                    "he" | "she" | "it" => "doth",
                    _ => "do",
                }.to_string())
            } else if lower == "did" && p == "thou" {
                Some("didst".to_string())
            } else if lower == "was" && p == "thou" {
                Some("wert".to_string())
            } else if matches!(p.as_str(), "thou" | "he" | "she" | "it") {
                // After an auxiliary ("dost thou", "wilt thou", ...) the verb stays in base form.
                let joined_so_far = out.join(" ").to_lowercase();
                let after_aux_thou = p == "thou"
                    && ["dost thou", "wilt thou", "shalt thou", "canst thou", "couldst thou", "wouldst thou", "shouldst thou", "didst thou", "hast thou"]
                        .iter()
                        .any(|a| joined_so_far.ends_with(a));
                if VERBS.contains(&lower.as_str()) {
                    if after_aux_thou {
                        Some(lower.clone())
                    } else {
                        Some(conjugate(&lower, p == "thou"))
                    }
                } else if p != "thou" && lower == "goes" {
                    Some("goeth".to_string())
                } else if p != "thou" && lower.ends_with('s') && VERBS.contains(&&lower[..lower.len() - 1]) {
                    Some(conjugate(&lower[..lower.len() - 1], false))
                } else {
                    WORDS.iter().find(|(k, _)| *k == lower).map(|(_, v)| v.to_string())
                }
            } else if let Some((_, repl)) = WORDS.iter().find(|(k, _)| *k == lower) {
                Some(repl.to_string())
            } else {
                None
            };
            match out_word {
                Some(w) => {
                    let cased = apply_case(core, &w);
                    out.push(format!("{pre}{cased}{post}"));
                }
                None => out.push(tokens[i].to_string()),
            }
        }
        let _ = prev;
        i += 1;
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pronouns_and_conjugation() {
        let out = rewrite("you are very good at this game");
        let low = out.to_lowercase();
        assert!(low.contains("thou art"), "{out}");
        assert!(low.contains("most goodly") || out.contains("goodly"), "{out}");
        let k = rewrite("you know I love you");
        let kl = k.to_lowercase();
        assert!(kl.contains("thou knowest"), "{k}");
        assert!(kl.contains("love thee"), "{k}");
        assert!(k.contains("I "), "{k}");
    }

    #[test]
    fn greetings_and_politeness() {
        assert!(rewrite("hello friend thank you").to_lowercase().contains("good morrow"));
        assert!(rewrite("hello friend thank you").to_lowercase().contains("gramercy"));
        assert!(rewrite("please help me").to_lowercase().contains("prithee"));
        assert!(rewrite("good night").to_lowercase().contains("good"));
        assert!(rewrite("yes").to_lowercase().contains("aye"));
        assert!(rewrite("ok").to_lowercase().contains("very well"));
    }

    #[test]
    fn possessive_thy_thine() {
        assert!(rewrite("your friend").to_lowercase().starts_with("thy "));
        let an = rewrite("your apple");
        assert!(an.to_lowercase().starts_with("thine "), "{an}");
        let my = rewrite("my apple");
        assert!(my.to_lowercase().starts_with("mine "), "{my}");
        assert!(rewrite("my friend").to_lowercase().starts_with("my "));
    }

    #[test]
    fn questions_three_word_phrases() {
        let q = rewrite("what are you doing");
        assert!(q.to_lowercase().contains("art thou"), "{q}");
        let q2 = rewrite("what do you want");
        assert!(q2.to_lowercase().contains("dost thou"), "{q2}");
        assert!(q2.to_lowercase().contains("dost thou want"), "{q2}");
        assert!(!q2.to_lowercase().contains("wantest"), "{q2}");
        let w = rewrite("who are you");
        assert!(w.to_lowercase().contains("who art thou"), "{w}");
        let h = rewrite("how are you");
        assert!(h.to_lowercase().contains("how farest thou"), "{h}");
    }

    #[test]
    fn object_and_subject_thee_thou() {
        let out = rewrite("i will help you");
        assert!(out.to_lowercase().contains("help thee"), "{out}");
        let out2 = rewrite("you will help me");
        assert!(out2.to_lowercase().contains("thou shalt"), "{out2}");
    }

    #[test]
    fn zero_third_person_eth() {
        let out = rewrite("he goes to the shop and he knows it");
        let low = out.to_lowercase();
        assert!(low.contains("he knoweth") || low.contains("knoweth"), "{out}");
    }

    #[test]
    fn determinism_and_caps() {
        assert_eq!(rewrite("Hello friend"), rewrite("Hello friend"));
        let out = rewrite("Hello friend");
        assert!(out.starts_with("Good morrow"), "{out}");
        let shout = rewrite("GO");
        assert!(shout.to_uppercase().contains("GO") || shout == "GO");
    }

    #[test]
    fn empty_and_no_letters() {
        assert_eq!(rewrite(""), "");
        assert_eq!(rewrite("123 !?"), "123 !?");
    }

    #[test]
    fn medieval_vocab() {
        let out = rewrite("the enemy team wants to kill you");
        let low = out.to_lowercase();
        assert!(low.contains("foe") || low.contains("foes"), "{out}");
        assert!(low.contains("company"), "{out}");
        assert!(low.contains("slay"), "{out}");
    }
}
