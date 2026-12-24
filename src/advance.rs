//! `/advance` - offline "absurdly advanced wording" rewriter.
//!
//! Turns ordinary chat into mock-academic, pseudo-intellectual word salad with no AI and no
//! network: a deterministic phrase/word substitution table (plain words -> pompous Latinate
//! equivalents), wrapped in one of several grand framing clauses chosen from a hash of the
//! input. Same input always produces the same output.

/// Multi-word phrases (lowercase) checked before single words.
const PHRASES: &[(&str, &str)] = &[
    ("thank you", "sincere gratitude"),
    ("thank u", "sincere gratitude"),
    ("want to", "harbor an inclination to"),
    ("going to", "on the precipice of"),
    ("gonna", "on the precipice of"),
    ("a lot", "a plethora"),
    ("kind of", "a quasi-paradigmatic form of"),
    ("sort of", "a quasi-paradigmatic form of"),
    ("how are you", "what is the current disposition of your existential state"),
    ("what are you doing", "what manner of ludic endeavor currently occupies your perceptual apparatus"),
    ("see you later", "I anticipate our subsequent spatiotemporal convergence"),
    ("good night", "a temporally nocturnal valediction"),
    ("good luck", "auspicious stochastic convergence"),
    ("no problem", "the absolute absence of any epistemological impediment"),
    ("by the way", "as a tangential discursive addendum"),
    ("at the moment", "at this precise temporal juncture"),
    ("right now", "at this precise temporal juncture"),
    ("what the hell", "what inexplicable causal aberration"),
    ("shut up", "cease your vocal emissions immediately"),
    ("let me", "permit this humble interlocutor to"),
    ("i think", "this humble interlocutor postulates"),
    ("i am", "this humble interlocutor exists in the state of being"),
    ("i'm", "this humble interlocutor exists in the state of being"),
];

/// Single words (lowercase) -> advanced replacement.
const WORDS: &[(&str, &str)] = &[
    // Greetings / interjections
    ("hi", "salutations"),
    ("hello", "salutations"),
    ("hey", "salutations"),
    ("yo", "salutations"),
    ("greetings", "salutations"),
    ("bye", "farewell"),
    ("goodbye", "valediction"),
    ("cya", "anticipatory valediction"),
    ("thanks", "gratitude"),
    ("thank", "gratitude"),
    ("thx", "gratitude"),
    ("ty", "gratitude"),
    ("please", "with all requisite deference"),
    ("pls", "with all requisite deference"),
    ("plz", "with all requisite deference"),
    ("sorry", "profound contrition"),
    ("yes", "affirmative"),
    ("yeah", "affirmative"),
    ("yep", "affirmative"),
    ("yea", "affirmative"),
    ("no", "negative"),
    ("nope", "negative"),
    ("ok", "acquiescent affirmation"),
    ("okay", "acquiescent affirmation"),
    ("k", "acquiescent affirmation"),
    ("lol", "exceedingly risible"),
    ("lmao", "convulsively risible"),
    ("rofl", "convulsively risible"),
    ("gg", "a consummate manifestation of sportsmanlike conduct"),
    ("ez", "an effortless demonstration of asymmetric capability"),
    ("wp", "commendable athletic execution"),
    ("glhf", "auspicious stochastic convergence and protracted enjoyment"),
    ("omg", "an expression of profound ontological astonishment"),
    ("wtf", "a query into the causal mechanics of the observed aberration"),
    ("btw", "as a tangential discursive addendum"),
    ("tbh", "in the spirit of unvarnished veracity"),
    ("imo", "according to this humble interlocutor's estimation"),
    ("ngl", "without recourse to dissimulation"),
    ("idk", "this humble interlocutor lacks epistemic certainty"),
    ("afk", "absent from the local apparatus"),
    ("rn", "at this precise temporal juncture"),
    ("tho", "notwithstanding that"),
    ("sus", "epistemically suspect"),
    // Pronouns / determiners
    ("i", "this humble interlocutor"),
    ("me", "this humble interlocutor"),
    ("my", "this humble interlocutor's"),
    ("you", "your perceptual apparatus"),
    ("your", "your perceptual apparatus's"),
    ("we", "our collective cohort"),
    ("they", "the aforementioned entities"),
    ("he", "the masculine specimen"),
    ("she", "the feminine archetype"),
    ("it", "the phenomenon in question"),
    // Question words
    ("what", "the precise nature of that which"),
    ("who", "which particular entity"),
    ("where", "within which spatial coordinate"),
    ("when", "at which temporal juncture"),
    ("why", "by which causal mechanism"),
    ("how", "through which methodological apparatus"),
    // Verbs
    ("think", "postulate"),
    ("thinks", "postulates"),
    ("thought", "cognitive apprehension"),
    ("know", "possess epistemic certainty regarding"),
    ("knew", "possessed epistemic certainty regarding"),
    ("knows", "possesses epistemic certainty regarding"),
    ("understand", "comprehend the ontodynamics of"),
    ("say", "articulate"),
    ("says", "articulates"),
    ("said", "articulated"),
    ("telling", "communicating unto"),
    ("tell", "communicate unto"),
    ("told", "communicated unto"),
    ("talk", "discourse"),
    ("speak", "vocalize"),
    ("ask", "solicit elucidation from"),
    ("asked", "solicited elucidation from"),
    ("asking", "soliciting elucidation from"),
    ("want", "harbor a desideratum for"),
    ("wants", "harbors a desideratum for"),
    ("wanted", "harbored a desideratum for"),
    ("need", "experience an indispensable exigency for"),
    ("needs", "experiences an indispensable exigency for"),
    ("get", "procure"),
    ("gets", "procures"),
    ("got", "procured"),
    ("getting", "procuring"),
    ("give", "bestow"),
    ("gives", "bestows"),
    ("gave", "bestowed"),
    ("make", "fabricate"),
    ("makes", "fabricates"),
    ("made", "fabricated"),
    ("making", "fabricating"),
    ("do", "effectuate"),
    ("does", "effectuates"),
    ("did", "effectuated"),
    ("doing", "effectuating"),
    ("go", "peregrinate"),
    ("goes", "peregrinates"),
    ("went", "peregrinated"),
    ("going", "peregrinating"),
    ("see", "perceive"),
    ("sees", "perceives"),
    ("saw", "perceived"),
    ("seeing", "perceiving"),
    ("look", "direct one's visual apparatus"),
    ("looking", "directing one's visual apparatus"),
    ("find", "ascertain"),
    ("finds", "ascertains"),
    ("found", "ascertained"),
    ("use", "utilize"),
    ("uses", "utilizes"),
    ("used", "utilized"),
    ("using", "utilizing"),
    ("try", "endeavor"),
    ("trying", "endeavoring"),
    ("tried", "endeavored"),
    ("play", "engage in ludic activity"),
    ("plays", "engages in ludic activity"),
    ("playin", "engaging in ludic activity"),
    ("playing", "engaging in ludic activity"),
    ("played", "engaged in ludic activity"),
    ("kill", "effectuate the termination of"),
    ("kills", "effectuates the termination of"),
    ("killed", "effectuated the termination of"),
    ("killing", "effectuating the termination of"),
    ("die", "succumb to mortality"),
    ("dies", "succumbs to mortality"),
    ("died", "succumbed to mortality"),
    ("dying", "succumbing to mortality"),
    ("win", "achieve hegemonic triumph"),
    ("wins", "achieves hegemonic triumph"),
    ("won", "achieved hegemonic triumph"),
    ("winning", "achieving hegemonic triumph"),
    ("lose", "incur categorical defeat"),
    ("loses", "incurs categorical defeat"),
    ("lost", "incurred categorical defeat"),
    ("losing", "incurring categorical defeat"),
    ("help", "facilitate"),
    ("helps", "facilitates"),
    ("helped", "facilitated"),
    ("work", "function"),
    ("works", "functions"),
    ("working", "functioning"),
    ("stop", "cease"),
    ("stops", "ceases"),
    ("stopped", "ceased"),
    ("wait", "temporally defer"),
    ("waiting", "temporally deferring"),
    ("come", "converge"),
    ("comes", "converges"),
    ("coming", "converging"),
    ("move", "relocate"),
    ("moving", "relocating"),
    ("hit", "impact"),
    ("hits", "impacts"),
    ("hitting", "impacting"),
    ("shoot", "discharge projectiles"),
    ("shooting", "discharging projectiles"),
    ("run", "traverse expeditiously"),
    ("running", "traversing expeditiously"),
    ("eat", "ingest"),
    ("eating", "ingesting"),
    ("sleep", "enter the somnolent state"),
    ("sleeping", "occupying the somnolent state"),
    ("buy", "acquire via monetary exchange"),
    ("buying", "acquiring via monetary exchange"),
    ("sell", "alienate in exchange for capital"),
    ("selling", "alienating in exchange for capital"),
    ("open", "inaugurate"),
    ("close", "terminate"),
    ("start", "initiate"),
    ("starting", "initiating"),
    ("finish", "bring to teleological completion"),
    ("like", "harbor predilection for"),
    ("likes", "harbors predilection for"),
    ("love", "experience profound affective resonance toward"),
    ("hate", "harbor profound antipathy toward"),
    // Nouns
    ("thing", "phenomenon"),
    ("things", "phenomena"),
    ("person", "entity"),
    ("people", "constituent entities"),
    ("guy", "specimen"),
    ("guys", "specimens"),
    ("dude", "esteemed interlocutor"),
    ("bro", "kin-adjacent associate"),
    ("man", "masculine specimen"),
    ("woman", "feminine archetype"),
    ("friend", "esteemed collaborator"),
    ("friends", "esteemed collaborators"),
    ("team", "collective cognitive cohort"),
    ("game", "paradigmatic ludic construct"),
    ("games", "paradigmatic ludic constructs"),
    ("player", "participant entity"),
    ("players", "participant entities"),
    ("noob", "nascent neophyte"),
    ("noobs", "nascent neophytes"),
    ("bot", "autonomous algorithmic agent"),
    ("bots", "autonomous algorithmic agents"),
    ("enemy", "antagonistic entity"),
    ("enemies", "antagonistic entities"),
    ("gun", "ballistic apparatus"),
    ("guns", "ballistic apparatuses"),
    ("weapon", "ordnance apparatus"),
    ("map", "topographical arena"),
    ("server", "distributed computational substrate"),
    ("match", "synchronized competitive episode"),
    ("round", "discrete temporal cycle"),
    ("time", "temporal dimension"),
    ("money", "monetary capital"),
    ("life", "existential trajectory"),
    ("world", "cosmological substrate"),
    ("question", "epistemic inquiry"),
    ("answer", "definitive elucidation"),
    ("problem", "conundrum"),
    ("idea", "conceptual heuristic"),
    ("reason", "causal imperative"),
    ("stuff", "assorted phenomena"),
    ("something", "a certain phenomenon"),
    ("anything", "any given phenomenon"),
    ("everything", "the totality of phenomena"),
    ("nothing", "the absolute absence of phenomena"),
    ("everyone", "the entirety of sentient entities"),
    ("somebody", "an unidentified entity"),
    ("nobody", "no sentient entity"),
    ("word", "lexical unit"),
    ("words", "lexical units"),
    ("shot", "ballistic disbursement"),
    ("shots", "ballistic disbursements"),
    ("kill", "termination event"),
    ("fight", "kinetic confrontation"),
    ("fighting", "kinetic confrontation"),
    ("chat", "discursive exchange"),
    ("message", "transmitted missive"),
    ("messages", "transmitted missives"),
    // Adjectives
    ("good", "exemplary"),
    ("bad", "deleterious"),
    ("great", "magnificent"),
    ("nice", "laudable"),
    ("cool", "quintessentially commendable"),
    ("awesome", "sublimely magnificent"),
    ("terrible", "calamitous"),
    ("awful", "abysmally deleterious"),
    ("big", "substantial"),
    ("small", "diminutive"),
    ("huge", "monumentally substantial"),
    ("tiny", "microscopic"),
    ("fast", "expeditious"),
    ("quick", "expeditious"),
    ("slow", "temporally dilatory"),
    ("smart", "cerebrally endowed"),
    ("stupid", "cognitively impoverished"),
    ("dumb", "intellectually vacuous"),
    ("idiot", "individual of limited cognitive bandwidth"),
    ("easy", "trivially tractable"),
    ("hard", "resistant to facile resolution"),
    ("difficult", "resistant to facile resolution"),
    ("new", "nascent"),
    ("old", "antediluvian"),
    ("funny", "risibly comedic"),
    ("boring", "monotonously soporific"),
    ("high", "elevated"),
    ("low", "subterranean"),
    ("hot", "thermally elevated"),
    ("cold", "thermally depressed"),
    ("true", "veridically established"),
    ("false", "veridically bankrupt"),
    ("real", "ontologically genuine"),
    ("fake", "ontologically fraudulent"),
    // Adverbs / connectives
    ("very", "exceedingly"),
    ("really", "veritably"),
    ("extremely", "inordinately"),
    ("too", "excessively"),
    ("just", "merely"),
    ("always", "perpetually"),
    ("never", "under no circumstances"),
    ("often", "with considerable frequency"),
    ("sometimes", "on sporadic occasions"),
    ("now", "at this precise juncture"),
    ("today", "on this diurnal cycle"),
    ("tonight", "this nocturnal interval"),
    ("tomorrow", "the subsequent diurnal cycle"),
    ("soon", "imminently"),
    ("later", "subsequently"),
    ("here", "within this spatial locus"),
    ("there", "within that spatial locus"),
    ("maybe", "perchance"),
    ("probably", "with high probabilistic likelihood"),
    ("definitely", "with absolute epistemic certainty"),
    ("because", "by virtue of the fact that"),
    ("but", "notwithstanding which"),
    ("while", "contemporaneously with"),
    ("before", "antecedently to"),
    ("after", "subsequently to"),
    ("until", "up to the temporal threshold at which"),
    ("if", "in the conditional eventuality that"),
    ("also", "furthermore"),
    ("and", "in conjunction with"),
    ("or", "alternatively"),
];

const PREFIXES: &[&str] = &[
    "Permit me to elucidate: ",
    "Circumventing the pedestrian vernacular: ",
    "By way of an ontologically loaded preamble: ",
    "In light of recent meta-temporal oscillations: ",
    "Notwithstanding the ambient epistemic fog: ",
    "With due deference to the teleological imperative: ",
];

const SUFFIXES: &[&str] = &[
    ", thereby instantiating a paradigmatic manifestation of the aforementioned phenomenon.",
    ", ceteris paribus, vis-à-vis the noumenal substrate.",
    ", ipso facto, within the dialectical framework of the discourse.",
    ", thus effectuating a quintessential epistemic recalibration.",
    ", thereby precipitating a hyper-aberrant semantic manifestation.",
];

fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Splits a whitespace token into (leading punctuation, core, trailing punctuation).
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
    let src_letters: Vec<char> = src.chars().filter(|c| c.is_alphabetic()).collect();
    let all_upper = src_letters.len() > 1 && src_letters.iter().all(|c| c.is_uppercase());
    if all_upper {
        return repl.to_uppercase();
    }
    let first_upper = src.chars().find(|c| c.is_alphabetic()).map(|c| c.is_uppercase()).unwrap_or(false);
    if first_upper {
        let mut ch = repl.chars();
        return match ch.next() {
            Some(f) => f.to_uppercase().collect::<String>() + ch.as_str(),
            None => String::new(),
        };
    }
    repl.to_string()
}

fn lookup_word(lower: &str) -> Option<&'static str> {
    // Linear scan is fine: only the handful of words in a chat message are looked up and the
    // table is a compile-time constant in cache.
    WORDS.iter().find(|(k, _)| *k == lower).map(|(_, v)| *v)
}

fn lookup_phrase(a: &str, b: &str) -> Option<&'static str> {
    PHRASES
        .iter()
        .find(|(k, _)| {
            let mut it = k.split(' ');
            it.next() == Some(a) && it.next() == Some(b) && it.next().is_none()
        })
        .map(|(_, v)| *v)
}

/// Rewrites `input` into mock-academic, almost-nonsensical "advanced" wording. Deterministic,
/// offline. Returns the input unchanged (trimmed) when it contains no letters.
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
        // Phrase (two tokens) first.
        if i + 1 < tokens.len() && !lower.is_empty() {
            let (_pre2, core2, post2) = split_token(tokens[i + 1]);
            let lower2 = core2.to_lowercase();
            if !lower2.is_empty() {
                if let Some(repl) = lookup_phrase(&lower, &lower2) {
                    let cased = apply_case(core, repl);
                    out.push(format!("{pre}{cased}{post}{post2}"));
                    i += 2;
                    continue;
                }
            }
        }
        if core.is_empty() {
            out.push(tokens[i].to_string());
        } else if let Some(repl) = lookup_word(&lower) {
            out.push(format!("{pre}{}{post}", apply_case(core, repl)));
        } else if let Some(stripped) = lower.strip_suffix("'s") {
            // Possessive of a known word: map the stem and keep 's.
            if let Some(repl) = lookup_word(stripped) {
                out.push(format!("{pre}{}{post}", apply_case(core, &format!("{repl}'s"))));
            } else {
                out.push(tokens[i].to_string());
            }
        } else {
            out.push(tokens[i].to_string());
        }
        i += 1;
    }
    let core = out.join(" ");
    let h = fnv1a(input.trim());
    let core_len = core.chars().count();
    // Short inputs get the full framing (prefix + suffix); longer ones only a prefix so the
    // result does not explode into too many chat lines.
    let prefix = if core_len <= 140 { PREFIXES[(h as usize) % PREFIXES.len()] } else { "" };
    let suffix = if core_len <= 70 { SUFFIXES[((h >> 32) as usize) % SUFFIXES.len()] } else { "" };
    format!("{prefix}{core}{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_common_words_and_phrases() {
        let out = rewrite("thank you friend");
        let low = out.to_lowercase();
        assert!(low.contains("sincere gratitude"), "{out}");
        assert!(low.contains("esteemed collaborator"), "{out}");
    }

    #[test]
    fn word_soup_examples() {
        let out = rewrite("you are very good at this game");
        let low = out.to_lowercase();
        assert!(low.contains("perceptual apparatus"), "{out}");
        assert!(low.contains("exceedingly"), "{out}");
        assert!(low.contains("exemplary"), "{out}");
        assert!(low.contains("ludic construct"), "{out}");
    }

    #[test]
    fn deterministic_and_changes_text() {
        let a = rewrite("hello everyone gg");
        let b = rewrite("hello everyone gg");
        assert_eq!(a, b);
        assert!(a.to_lowercase().contains("salutations"));
        assert!(a.to_lowercase().contains("sportsmanlike"));
        assert_ne!(a, "hello everyone gg");
    }

    #[test]
    fn preserves_capitalisation_and_punctuation() {
        let out = rewrite("Hello friend!");
        assert!(out.contains("Salutations"), "{out}");
        assert!(out.contains("collaborator!"), "{out}");
        let shout = rewrite("GG");
        assert!(shout.to_uppercase().contains("CONSUMMATE MANIFESTATION"), "{shout}");
    }

    #[test]
    fn empty_and_symbol_only_input() {
        assert_eq!(rewrite(""), "");
        assert_eq!(rewrite("123 ???"), "123 ???");
    }

    #[test]
    fn long_input_skips_the_trailing_clause() {
        let long = "i think we should use this thing because it is very good and it always helps the team win the game today";
        let out = rewrite(long);
        assert!(!out.ends_with("phenomenon."), "{out}");
        assert!(out.to_lowercase().contains("postulate") || out.to_lowercase().contains("humble interlocutor"), "{out}");
    }
}
