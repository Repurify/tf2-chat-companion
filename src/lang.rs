//! Language registry and offline language detection (whatlang + stopword hints for short text).

use std::collections::HashSet;
use std::sync::OnceLock;
use whatlang::{Lang, Script};

#[derive(Debug, Clone, Copy)]
pub struct Language {
    pub code: &'static str,
    pub name: &'static str,
    pub native: &'static str,
}

/// Languages offered in the UI, language commands and provider pickers.
pub static LANGUAGES: &[Language] = &[
    Language { code: "en", name: "English", native: "English" },
    Language { code: "ru", name: "Russian", native: "Русский" },
    Language { code: "fr", name: "French", native: "Français" },
    Language { code: "de", name: "German", native: "Deutsch" },
    Language { code: "es", name: "Spanish", native: "Español" },
    Language { code: "it", name: "Italian", native: "Italiano" },
    Language { code: "pt", name: "Portuguese", native: "Português" },
    Language { code: "pl", name: "Polish", native: "Polski" },
    Language { code: "tr", name: "Turkish", native: "Türkçe" },
    Language { code: "ja", name: "Japanese", native: "日本語" },
    Language { code: "ko", name: "Korean", native: "한국어" },
    Language { code: "zh", name: "Chinese", native: "中文" },
    Language { code: "ar", name: "Arabic", native: "العربية" },
    Language { code: "nl", name: "Dutch", native: "Nederlands" },
    Language { code: "sv", name: "Swedish", native: "Svenska" },
    Language { code: "uk", name: "Ukrainian", native: "Українська" },
    Language { code: "cs", name: "Czech", native: "Čeština" },
    Language { code: "da", name: "Danish", native: "Dansk" },
    Language { code: "fi", name: "Finnish", native: "Suomi" },
    Language { code: "el", name: "Greek", native: "Ελληνικά" },
    Language { code: "he", name: "Hebrew", native: "עברית" },
    Language { code: "hi", name: "Hindi", native: "हिन्दी" },
    Language { code: "hu", name: "Hungarian", native: "Magyar" },
    Language { code: "id", name: "Indonesian", native: "Bahasa Indonesia" },
    Language { code: "no", name: "Norwegian", native: "Norsk" },
    Language { code: "ro", name: "Romanian", native: "Română" },
    Language { code: "sk", name: "Slovak", native: "Slovenčina" },
    Language { code: "bg", name: "Bulgarian", native: "Български" },
    Language { code: "hr", name: "Croatian", native: "Hrvatski" },
    Language { code: "sr", name: "Serbian", native: "Српски" },
    Language { code: "lt", name: "Lithuanian", native: "Lietuvių" },
    Language { code: "lv", name: "Latvian", native: "Latviešu" },
    Language { code: "et", name: "Estonian", native: "Eesti" },
    Language { code: "fa", name: "Persian", native: "فارسی" },
    Language { code: "vi", name: "Vietnamese", native: "Tiếng Việt" },
    Language { code: "th", name: "Thai", native: "ภาษาไทย" },
    Language { code: "ca", name: "Catalan", native: "Català" },
    Language { code: "ms", name: "Malay", native: "Bahasa Melayu" },
    Language { code: "tl", name: "Tagalog", native: "Tagalog" },
    Language { code: "bn", name: "Bengali", native: "বাংলা" },
];

pub fn lookup(code: &str) -> Option<&'static Language> {
    let norm = normalize_code(code);
    LANGUAGES.iter().find(|l| l.code == norm)
}

pub fn language_name(code: &str) -> String {
    lookup(code)
        .map(|l| l.name.to_string())
        .unwrap_or_else(|| normalize_code(code).to_uppercase())
}

pub fn normalize_code(code: &str) -> String {
    let c = code.trim().to_ascii_lowercase();
    let c = c.split(['-', '_']).next().unwrap_or(&c).to_string();
    match c.as_str() {
        "iw" => "he".to_string(),
        "in" => "id".to_string(),
        "nb" | "nn" => "no".to_string(),
        "cmn" => "zh".to_string(),
        other => other.to_string(),
    }
}

/// Upper-case two-letter tag used in relay prefixes, e.g. `[RU]`.
pub fn tag(code: &str) -> String {
    normalize_code(code).to_uppercase()
}

/// Maps whatlang's ISO 639-3 languages onto the two-letter codes used by the translation providers.
pub fn code_from_whatlang(lang: Lang) -> Option<&'static str> {
    Some(match lang {
        Lang::Epo => "eo",
        Lang::Eng => "en",
        Lang::Rus => "ru",
        Lang::Cmn => "zh",
        Lang::Spa => "es",
        Lang::Por => "pt",
        Lang::Ita => "it",
        Lang::Ben => "bn",
        Lang::Fra => "fr",
        Lang::Deu => "de",
        Lang::Ukr => "uk",
        Lang::Kat => "ka",
        Lang::Ara => "ar",
        Lang::Hin => "hi",
        Lang::Jpn => "ja",
        Lang::Heb => "he",
        Lang::Yid => "yi",
        Lang::Pol => "pl",
        Lang::Amh => "am",
        Lang::Jav => "jv",
        Lang::Kor => "ko",
        Lang::Nob => "no",
        Lang::Dan => "da",
        Lang::Swe => "sv",
        Lang::Fin => "fi",
        Lang::Tur => "tr",
        Lang::Nld => "nl",
        Lang::Hun => "hu",
        Lang::Ces => "cs",
        Lang::Ell => "el",
        Lang::Bul => "bg",
        Lang::Bel => "be",
        Lang::Mar => "mr",
        Lang::Kan => "kn",
        Lang::Ron => "ro",
        Lang::Slv => "sl",
        Lang::Hrv => "hr",
        Lang::Srp => "sr",
        Lang::Mkd => "mk",
        Lang::Lit => "lt",
        Lang::Lav => "lv",
        Lang::Est => "et",
        Lang::Tam => "ta",
        Lang::Vie => "vi",
        Lang::Urd => "ur",
        Lang::Tha => "th",
        Lang::Guj => "gu",
        Lang::Uzb => "uz",
        Lang::Pan => "pa",
        Lang::Aze => "az",
        Lang::Ind => "id",
        Lang::Tel => "te",
        Lang::Pes => "fa",
        Lang::Mal => "ml",
        Lang::Ori => "or",
        Lang::Mya => "my",
        Lang::Nep => "ne",
        Lang::Sin => "si",
        Lang::Khm => "km",
        Lang::Tuk => "tk",
        Lang::Aka => "ak",
        Lang::Zul => "zu",
        Lang::Sna => "sn",
        Lang::Afr => "af",
        Lang::Lat => "la",
        Lang::Slk => "sk",
        Lang::Cat => "ca",
        Lang::Tgl => "tl",
        Lang::Hye => "hy",
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Detection {
    pub code: String,
    pub name: String,
    /// 0.0 - 1.0
    pub confidence: f32,
    pub reliable: bool,
    pub script: String,
}

/// Offline language detection. Returns `None` when the text has no letters at all.
pub fn detect(text: &str) -> Option<Detection> {
    let trimmed = text.trim();
    if !trimmed.chars().any(|c| c.is_alphabetic()) {
        return None;
    }
    let Some(info) = whatlang::detect(trimmed) else {
        // whatlang bails out entirely on mixed / short Latin chat ("phlog est un sale idiot");
        // the stopword hints still identify the language in that case.
        let (hint_code, hint_conf) = hint_language(trimmed)?;
        return Some(Detection {
            name: language_name(hint_code),
            code: hint_code.to_string(),
            confidence: hint_conf,
            reliable: hint_conf >= 0.7,
            script: "Latin".to_string(),
        });
    };
    let mut code = code_from_whatlang(info.lang())?.to_string();
    let mut confidence = info.confidence() as f32;
    let mut reliable = info.is_reliable();

    // Latin-script chat: whatlang is unreliable on short chat and swings between English and
    // random European languages. Decide with word evidence instead: common English words +
    // English TF2 chat slang vs foreign stopword hints, with English as the tie-breaker.
    if info.script() == Script::Latin {
        match latin_refine(trimmed, &code, confidence) {
            Some(Some((c, cf))) => {
                code = c.to_string();
                confidence = cf.max(confidence);
                reliable = cf >= 0.7;
            }
            Some(None) => return None, // undetermined: never translate short chat blind
            None => {}
        }
    }

    // Short Cyrillic chat lines ("Тележку", "синие", "я украинец") make whatlang guess between
    // Russian, Ukrainian and Bulgarian with low confidence. Refine with distinctive letters,
    // common words, and the base rate that most Cyrillic TF2 chat is Russian.
    if info.script() == Script::Cyrillic && confidence < 0.6 {
        if let Some((refined, refined_conf)) = cyrillic_refine(trimmed, &code) {
            code = refined.to_string();
            confidence = refined_conf.max(confidence);
            reliable = refined_conf >= 0.7;
        }
    }

    // Arabic-script chat ("مرحبا", "كيف حالك؟", "سلام") makes whatlang guess between Arabic,
    // Persian and Urdu with near-zero confidence (short lines often come out as fa/ur).
    if info.script() == Script::Arabic {
        if let Some((refined, refined_conf)) = arabic_refine(trimmed, &code) {
            code = refined.to_string();
            confidence = refined_conf.max(confidence);
            reliable = confidence >= 0.7;
        }
    }

    Some(Detection {
        name: language_name(&code),
        code,
        confidence,
        reliable,
        script: format!("{:?}", info.script()),
    })
}

/// Arabic-script refinement: whatlang often labels short Arabic chat as Persian or Urdu.
/// Persian/Urdu-distinctive letters win; otherwise common Arabic words / Arabic-only letters
/// (ي ك ة ى and hamza forms) identify Arabic, with Arabic as the default for the script.
fn arabic_refine(text: &str, current: &str) -> Option<(&'static str, f32)> {
    if text.chars().any(|c| matches!(c, 'ٹ' | 'ڈ' | 'ڑ' | 'ں' | 'ھ' | 'ے' | 'ہ')) {
        return Some(("ur", 0.8));
    }
    if text.chars().any(|c| matches!(c, 'پ' | 'چ' | 'ژ' | 'گ' | 'ک' | 'ی')) {
        return Some((if current == "ur" { "ur" } else { "fa" }, 0.8));
    }
    const WORDS: &[&str] = &[
        "في", "من", "على", "الى", "إلى", "كيف", "ماذا", "لماذا", "هل", "هذا", "هذه", "هيا", "يلا",
        "شكرا", "الله", "عليكم", "السلام", "سلام", "مرحبا", "اهلا", "أهلا", "كلام", "لغة", "عربي",
        "العربية", "ما", "لا", "نعم", "انا", "أنا", "انت", "أنت", "هو", "هي", "احنا", "إحنا", "وين",
        "ليش", "كذا", "تمام", "طيب", "بس", "خلاص", "روح", "تعال", "وينك", "شلون", "يا", "حبيبي",
        "والله", "بسرعة", "لما", "بعد", "قبل", "اليوم", "بكرة", "صباح", "الخير", "مساء", "النور",
    ];
    let tokens: Vec<&str> = text
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .collect();
    let hits = tokens.iter().filter(|w| WORDS.contains(w)).count();
    let has_arabic_only = text
        .chars()
        .any(|c| matches!(c, 'ي' | 'ك' | 'ة' | 'ى' | 'أ' | 'إ' | 'آ' | 'ؤ' | 'ئ' | 'ء'));
    if hits > 0 {
        return Some(("ar", 0.85));
    }
    if has_arabic_only || current != "ar" {
        return Some(("ar", if has_arabic_only { 0.7 } else { 0.55 }));
    }
    None
}

fn words_of(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 2)
        .map(|w| w.to_lowercase())
        .collect()
}

/// English chat slang + TF2 vocabulary, on top of the common word list in `en_words.rs`.
/// Counted as English evidence by [`latin_refine`] (e.g. "tuff", "u", "ngl", "killbind").
const EN_WORDS: &[&str] = &[
    "the", "and", "you", "what", "how", "why", "where", "when", "this", "that", "with", "have",
    "are", "hello", "thanks", "thank", "please", "pls", "plz", "want", "your", "from", "they",
    "will", "would", "could", "should", "about", "gonna", "wanna", "gotta", "anyone", "someone",
    "there", "here", "so", "is", "was", "were", "to", "of", "in", "it", "its", "it's", "on", "off",
    "at", "be", "or", "an", "as", "by", "my", "me", "we", "he", "she", "him", "her", "us", "them",
    "his", "not", "no", "yes", "do", "does", "did", "dont", "don't", "didnt", "didn't", "cant",
    "can't", "wont", "won't", "just", "like", "get", "got", "go", "going", "know", "think", "good",
    "bad", "nice", "thx", "ty", "hi", "hey", "sup", "bro", "bruh", "dude", "man", "guys", "lol",
    "lmao", "rofl", "idk", "idc", "ngl", "tbh", "fr", "rn", "bc", "cuz", "coz", "cause", "af", "u", "ur",
    "youre", "you're", "im", "i'm", "ive", "i've", "thats", "that's", "whats", "what's", "hows",
    "how's", "tuff", "tough", "dip", "killa", "killer", "kill", "kills", "killed", "game", "play",
    "playing", "pub", "match", "team", "enemy", "heavy", "medic", "scout", "demo", "sniper", "spy",
    "pyro", "soldier", "engineer", "sentry", "crit", "lag", "ping", "afk", "gg", "wp", "ez", "noob",
    "bot", "hack", "hacker", "cheat", "report", "kick", "vote", "ok", "okay", "sure", "fine", "wow",
    "oh", "haha", "hear", "bell", "sound", "because", "yea", "yeah", "yep", "yup", "nah", "yo",
    "sus", "cap", "bet", "mid", "cringe", "clutch", "spawn", "respawn", "push", "hold", "flag",
    "intel", "point", "teleporter", "feed", "feeding", "whiff", "omg", "wtf", "damn", "sorry", "np",
    "gl", "hf", "gz", "gj", "pog", "goated", "rizz", "bop", "fam", "aye", "brb", "omw", "cya",
    "bye", "later", "morning", "night", "today", "tomorrow", "soon", "now", "again", "still",
    "already", "only", "also", "even", "back", "one", "two", "three", "all", "some", "any", "more",
    "most", "much", "many", "very", "really", "hes", "she's", "shes", "lets", "let's", "wait",
    "look", "see", "say", "said", "tell", "talk", "talking", "help", "lmk", "hmu", "call", "use",
    "using", "used", "need", "needs", "kinda", "sorta", "yall", "which", "who", "whose", "though",
    "tho", "while", "before", "after", "until", "since", "without", "between", "took", "take",
    "come", "came", "make", "made", "made", "went", "saw", "boy", "girl", "kids", "kid",
];

/// Very common function words of each foreign language, used only as detection evidence for
/// Latin-script chat (complements the topical hint lists in `HINTS`). Space separated.
const FOREIGN_EXTRA: &[(&str, &str)] = &[
    ("es", "que para con por mas más si sí tan pasa esta está estas están estoy tiene tienes tenemos voy vas van vamos ahora luego aqui allí cuando cuándo donde dónde quien quién quienes cuanto como cómo pero porque también tambien nada algo alguien nadie todos todo muy mal malo bueno gran grande nuevo mismo otro otra otros juego jugar jugando equipo partida mapa arma armas dispara matar vida muerte ayuda gracias hola adios adiós buenas buenos días dias noches tarde espera mira oye venga vaya dale jaja jeje es soy eres somos son estan hay tengo ser estar ir ver hacer hace hacen decir dice puedo puedes puede pueden quiero quieres quiere sabes sabe saben habla hablas hablan hablo entiendes entiendo español espanol ingles inglés fuera tio tío tia tía joder vale guay"),
    ("pt", "que para com sem por mas mais sim nao não eu tu ele ela nos vós eles elas meu minha teu tua seu sua nosso ser estar ter ir vir fazer dizer poder querer dar ver ja já ainda tambem também muito pouco bem mal aqui ali onde quando como quem qual isso isto esse essa este esta aquele aquela vai vou vamos vao vão ta tá to tô esta está estou voce você vocês voces cara mano tlgd")
        ,
    ("it", "che non per con tra fra gli uno una di da in su il lo la i le e o ma anche come dove chi cui sei sono siamo siete ho hai ha abbiamo avete hanno sia era essere avere mio tuo suo nostro vostro loro questo questa quello questa sì si no più piu molto poco bene male qui qua adesso ora dopo prima sempre mai niente tutto tutti dove quando perché perche cosa chi"),
    ("fr", "le la les un une des du de et ou mais que qui quoi dont où quand comment pourquoi je tu il elle on nous vous ils elles me te se lui leur y en ce cet cette ces mon ma mes ton ta tes son sa ses notre nos votre vos est sont es suis sommes êtes etes était etaient être etre avoir ai as a avons avez ont fait faire va vais vas allons allez vont aller peux peut peuvent veux veut veulent sais sait savent pas ne plus moins très tres trop bien mal oui non si ici la là maintenant après apres avant avec sans sur sous dans pour par chez vers entre aussi encore déjà deja jamais toujours rien tout tous toute toutes quelque plusieurs chaque autre autres même meme beaucoup vraiment jamais personne quelqu chose temps fois jour jours soir matin"),
    ("de", "der die das den dem des ein eine einen einem einer eines und oder aber denn weil dass wenn als wie wo wer was warum wann ich du er sie es wir ihr mein dein sein unser euer mich dich sich uns euch mir dir ihm ihnen ist bin bist sind seid war waren hatte hatten habe hast hat haben habt wird werden wurde wurden gewesen kann kannst können konnen muss musst müssen mussen will willst wollen soll sollst sollen darf darfst dürfen nicht kein keine keinen keinem keiner mit nach bei seit von vom zu zum zur aus auf für fur über uber unter vor hinter neben zwischen durch gegen ohne um bis am im an"),
    ("nl", "de het een van en in is dat op te zijn met voor niet aan er om ook als bij maar uit die over dan nog naar heeft worden kan wordt wat ik je jij hij zij wij jullie ze zich wel geen hoe wie waar waarom wanneer moet moeten mag maggen wil willen kom komt komen ga gaat gaan was waren ben bent"),
    ("sv", "och att det som en ett på pa är ar av för for med till den har de inte om men var jag sig från fran vi så sa kan man när nar år ar säger sager hon hans honom mot skulle sin finns bland vad vill spela kommer också ocksa mycket någon nagon du han vi ni en ett för till"),
    ("da", "og i at det en den til er som på pa de med han for ikke der var mig sig men et har om vi min havde ham hun nu over da fra du ud sin dem os op man hans hvor eller hvad skal selv her alle vil blev kunne ind når naar være vaere dog noget ville jo deres efter ned skulle denne end dette mit også ogsa under have dig anden hende mine alt meget sit sine vor mod disse hvis din nogle hos blive mange ad bliver hendes været vaeret jer"),
    ("pl", "nie jest się sie jak co tak to ten ta tego tej tym ale już juz tylko jeszcze może moze mam masz mamy chcesz chce chcę chcemy grac grać gramy gdzie kiedy ktoś ktos nic wszystko bardzo dobrze źle zle dlaczego bo czy lub albo oraz ale przez dla bez pod nad przy"),
    ("tr", "bir ve bu da de ne ama çok cok daha sonra şimdi simdi gibi için icin var yok evet hayır hayir değil degil ben sen biz siz onlar mi mı mu mü nasıl nasil neden nerede kim kimse hepsi hiç hic"),
];

/// Word evidence for Latin-script text. Returns `None` to keep whatlang's result,
/// `Some(Some((code, confidence)))` to override it, `Some(None)` for undetermined text that
/// must not be translated at all.
fn latin_refine(text: &str, code: &str, confidence: f32) -> Option<Option<(&'static str, f32)>> {
    let words = chat_words(text);
    if words.is_empty() {
        return None;
    }
    let (fcode, fhits) = best_foreign_hints(&words);
    // English evidence counts only unambiguous English words: a token that is also common in
    // another language ("so" Italian, "est"/"un"/"des" French, "was"/"du"/"mit" German, "come"
    // Italian) proves nothing, so shared stopwords never push a foreign line to English.
    let en_hits = words.iter().filter(|w| en_word(w) && !is_foreign_word(w)).count();
    // A low-confidence "en" guess from whatlang is no evidence at all ("non*" -> en 0.09,
    // "no hablo ingles" -> en 0.05): refine those too.
    if code != "en" || confidence < 0.5 {
        // English wins when its unambiguous evidence is at least as strong as the best foreign
        // hint list: English is the common language of TF2 chat and whatlang's guesses on
        // short Latin lines are mostly noise.
        if en_hits >= 2 || (en_hits >= 1 && en_hits >= fhits) {
            let conf = (0.6 + 0.05 * en_hits.min(6) as f32).min(0.95);
            return Some(Some(("en", conf)));
        }
        // A foreign hint list overrides whatlang when it has real evidence (2+ words) or when
        // whatlang already guessed that same language on one hit.
        if fhits > 0
            && (fhits >= 2
                || code == fcode
                || (code == "en" && confidence < 0.5 && (fhits >= 2 || words.len() <= 2)))
            && fhits >= en_hits
        {
            let conf = (0.55 + 0.08 * fhits as f32).min(0.95);
            return Some(Some((fcode, conf)));
        }
        // No English words, no real foreign signal, whatlang not confident: short Latin chat
        // noise / unclear lines -> undetermined, never translated blindly.
        if fhits <= 1 && en_hits == 0 && confidence < 0.8 {
            return Some(None);
        }
    }
    None
}

/// True when the (lowercase) word is a stopword of some other language in our hint lists.
fn is_foreign_word(word: &str) -> bool {
    for (c, list) in HINTS {
        if *c != "en" && list.contains(&word) {
            return true;
        }
    }
    for (_, extra) in FOREIGN_EXTRA {
        if extra.split_whitespace().any(|w| w == word) {
            return true;
        }
    }
    false
}

fn chat_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect()
}

fn best_foreign_hints(words: &[String]) -> (&'static str, usize) {
    let mut best: (&'static str, usize) = ("", 0);
    for (code, list) in HINTS {
        if *code == "en" {
            continue;
        }
        let extra = FOREIGN_EXTRA
            .iter()
            .find(|(c, _)| c == code)
            .map(|(_, l)| *l)
            .unwrap_or("");
        let extra_words: Vec<&str> = extra.split_whitespace().collect();
        let hits = words
            .iter()
            .filter(|w| list.contains(&w.as_str()) || extra_words.contains(&w.as_str()))
            .count();
        if hits > best.1 {
            best = (code, hits);
        }
    }
    best
}

fn en_set() -> &'static HashSet<&'static str> {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| {
        let mut set: HashSet<&'static str> = crate::en_words::EN_COMMON.split_whitespace().collect();
        set.extend(EN_WORDS.iter().copied());
        set
    })
}

/// True when `word` (lowercase) is a common English word or chat slang, allowing simple
/// inflections (s/es/ed/d/ing/ly/er/ers/est) and a doubled final consonant.
/// Public check: is `word` a common English word (frequency list + chat slang)?
pub fn english_word(word: &str) -> bool {
    en_word(&word.to_ascii_lowercase())
}

fn en_word(word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let set = en_set();
    if set.contains(word) {
        // One/two-letter entries of the frequency list ("ka", "ga", ...) are noise unless
        // they are real chat slang ("u", "ok", "gg", "no", "so", ...).
        if word.chars().count() <= 2 && !EN_WORDS.contains(&word) {
            return false;
        }
        return true;
    }
    if word.len() <= 2 {
        return false;
    }
    for suf in ["ing", "est", "ers", "er", "ed", "es", "ly", "s", "d"] {
        if let Some(stem) = word.strip_suffix(suf) {
            if stem.len() >= 2 && set.contains(stem) {
                return true;
            }
            let b = stem.as_bytes();
            if b.len() >= 3 && b[b.len() - 1] == b[b.len() - 2] && set.contains(&stem[..stem.len() - 1]) {
                return true;
            }
        }
    }
    false
}

const HINTS: &[(&str, &[&str])] = &[
    ("en", EN_WORDS),
    ("es", &["hola", "como", "cómo", "gracias", "buenos", "buenas", "quiero", "jugar", "está", "estoy", "pero", "también", "tambien", "dónde", "donde", "cuándo", "cuando", "porque", "muy", "bien", "porfa", "amigo", "amigos", "ustedes", "tenemos", "vamos", "contigo", "juegas", "alguien", "eres", "tiene", "tengo", "hacer", "hace", "mucho", "poco", "nada", "todo", "todos", "aquí", "aqui", "alli", "allí", "ahí", "ahi", "soy", "es", "son", "están", "estan", "vaya", "siempre", "nunca", "vale", "guay", "jugando", "partida", "equipo", "hablo", "habla", "hablan", "hablas", "inglés", "ingles", "español", "espanol", "puedo", "puedes", "sabes", "sabe"]),
    ("fr", &["bonjour", "salut", "merci", "comment", "ça", "va", "bien", "quoi", "avec", "pour", "mais", "oui", "suis", "êtes", "etes", "voulez", "jouer", "nous", "vous", "aussi", "pourquoi", "très", "tres", "ami", "amis", "quelqu", "joues", "est", "une", "les", "pas", "non", "moi", "toi", "lui", "elle", "ils", "elles", "fait", "fais", "peux", "veux", "sais", "ici", "tout", "rien", "trop", "jamais", "toujours", "encore", "alors", "donc", "dans", "sur", "sous", "chez", "sans", "je", "tu", "il", "ne", "ce", "cette", "vais", "vas", "allez", "viens", "venir", "parle", "parler", "parles", "français", "francais", "anglais", "personne", "déjà", "deja"]),
    ("de", &["hallo", "danke", "wie", "geht", "hast", "haben", "nicht", "eine", "einen", "mit", "und", "ist", "sind", "ich", "wir", "ihr", "warum", "bitte", "spieler", "spielen", "kommen", "kommst", "auch", "aber", "oder", "guten", "morgen", "tschüss", "tschuss", "sehr", "gut", "jemand", "der", "die", "das", "den", "dem", "noch", "schon", "mehr", "kann", "kannst", "will", "musst", "muss", "bist", "bin", "war", "wird", "werden", "hat", "habe", "mal", "doch", "nein", "hier", "dort", "was", "wer", "wo", "wann", "alle", "alles", "nichts", "leute", "spielt", "jetzt", "gleich", "gerade", "heute"]),
    ("pt", &["olá", "ola", "obrigado", "obrigada", "você", "voce", "não", "nao", "tudo", "bem", "estou", "quero", "jogar", "vamos", "comigo", "também", "tambem", "muito", "amigo", "amigos", "alguém", "alguem", "está", "esta", "são", "sao", "sou", "ser", "estar", "fazer", "faz", "vai", "onde", "quem", "pouco", "nada", "aqui", "ali", "gosto", "quer", "pode", "posso", "cara", "mano", "tô", "brasil", "português", "portugues"]),
    ("it", &["ciao", "grazie", "come", "stai", "bene", "sono", "vuoi", "giocare", "perché", "perche", "molto", "anche", "dove", "quando", "cosa", "questo", "questa", "quello", "buongiorno", "buonasera", "nessuno", "sei", "sai", "so", "sta", "stare", "fare", "fai", "voglio", "posso", "puoi", "devo", "deve", "ancora", "poco", "niente", "tutto", "tutti", "qui", "qua", "male", "bella", "bello", "ragazzi", "adesso", "ora", "però", "pero", "cioè", "cioe", "dai"]),
    ("nl", &["hoi", "hallo", "dank", "bedankt", "gaat", "niet", "van", "met", "jij", "wij", "jullie", "waarom", "waar", "wat", "wil", "spelen", "komen", "maar", "goed", "morgen", "iemand", "ik", "hij", "zij", "het", "de", "een", "wel", "geen", "welke", "hoe", "wie", "wanneer", "kan", "kunt", "willen", "kom", "komt", "spel", "slecht", "niemand", "hier", "daar", "ook", "nog", "nu", "al"]),
    ("pl", &["cześć", "czesc", "dzień", "dzien", "dobry", "dziękuję", "dziekuje", "jak", "się", "sie", "nie", "jest", "jestem", "chcesz", "grać", "grac", "gramy", "bardzo", "dobrze", "dlaczego", "gdzie", "czy", "ale", "też", "tez", "witam", "siema", "ktoś", "ktos", "to", "ten", "ta", "tego", "tak", "co", "kto", "kiedy", "są", "sa", "być", "byc", "mam", "masz", "mamy", "chcę", "chce", "możesz", "mozesz", "źle", "zle", "już", "juz", "tylko", "jeszcze", "lub", "albo", "gracz", "gracze", "kurde"]),
    ("tr", &["merhaba", "selam", "teşekkürler", "tesekkurler", "nasıl", "nasil", "naber", "için", "icin", "bir", "var", "yok", "evet", "neden", "nerede", "oynamak", "gelmek", "kimse", "ve", "ama", "çok", "cok", "az", "ben", "sen", "biz", "siz", "onlar", "bu", "şu", "su", "ne", "hayır", "hayir", "değil", "degil", "mi", "mı", "mu", "mü", "gibi", "daha", "sonra", "şimdi", "simdi", "gel", "gelin", "takım", "takim", "arkadaş", "arkadas", "abi", "kanka"]),
    ("sv", &["hej", "tack", "hur", "mår", "mar", "jag", "är", "inte", "med", "och", "vad", "vill", "spela", "kommer", "också", "ocksa", "mycket", "någon", "nagon", "du", "han", "hon", "vi", "ni", "det", "den", "ett", "en", "för", "till", "på", "av", "som", "men", "eller", "vem", "var", "när", "nar", "kan", "ska", "går", "gar", "kom", "spelar", "här", "har", "där", "dar", "nu", "då", "da", "lite", "ingen"]),
    ("da", &["hej", "tak", "hvordan", "hvad", "ikke", "med", "og", "vil", "spille", "kommer", "også", "ogsaa", "meget", "nogen", "jeg", "du", "han", "hun", "vi", "de", "det", "en", "et", "er", "til", "på", "pa", "som", "men", "eller", "hvem", "hvor", "hvornår", "hvornaar", "kan", "skal", "går", "gar", "spiller", "her", "der", "nu", "så", "sa", "lidt"]),
    ("id", &["halo", "terima", "kasih", "apa", "kabar", "bagaimana", "tidak", "saya", "kamu", "mau", "main", "ikut", "nggak", "gak", "seseorang"]),
    ("cs", &["ahoj", "děkuji", "dekuji", "jak", "máš", "mas", "nej", "ano", "prosím", "prosim", "hrát", "hrat", "jdeme", "moc", "dobrý", "dobry", "někdo", "nekdo", "to", "je", "jsem", "jsi", "jsou", "neni", "není", "se", "si", "na", "do", "ve", "ze", "za", "pro", "ale", "nebo", "co", "kdo", "kde", "kdy", "proc", "proč", "ne", "mám", "mam", "chci", "chceš", "chces", "hrajeme", "hraj", "velmi", "tady", "tam"]),
    ("ro", &["salut", "mulțumesc", "multumesc", "faci", "cum", "ești", "esti", "nu", "vrei", "juca", "bine", "foarte", "cineva", "este", "sunt", "mai", "da", "cu", "în", "in", "pe", "la", "ce", "unde", "când", "cand", "mult", "putin", "aici", "acolo", "acum", "vreau", "poate", "joc", "jucam"]),
    ("hu", &["szia", "köszönöm", "koszonom", "hogy", "vagy", "nem", "igen", "akar", "játszani", "jatszani", "nagyon", "jó", "valaki", "az", "egy", "és", "es", "van", "nincs", "vagyok", "mit", "ki", "hol", "mikor", "miért", "miert", "mert", "de", "is", "még", "meg", "már", "mar", "most", "itt", "ott", "jól", "tudok", "tudsz", "megyek", "jossz", "gyere"]),
    ("fi", &["moi", "kiitos", "mitä", "mita", "kuuluu", "minä", "mina", "haluat", "pelata", "tulee", "hyvä", "hyva", "paljon", "joku", "olen", "olet", "on", "ovat", "ja", "sinä", "sina", "hän", "han", "me", "te", "he", "se", "ei", "en", "kyllä", "kylla", "joo", "missä", "missa", "milloin", "miksi", "koska", "mutta", "tai", "myös", "myos", "vähän", "vahan", "tässä", "tassa", "siellä", "siella", "nyt", "sitten", "voin", "voit", "haluan", "pelaan", "pelaat", "peli"]),
    ("uk", &["привіт", "дякую", "як", "що", "це", "хтось", "грати", "будемо"]),
];

fn hint_language(text: &str) -> Option<(&'static str, f32)> {
    let words = words_of(text);
    if words.is_empty() {
        return None;
    }
    let mut best: Option<(&'static str, usize)> = None;
    for (code, list) in HINTS {
        let hits = words.iter().filter(|w| list.contains(&w.as_str())).count();
        if hits == 0 {
            continue;
        }
        match best {
            Some((_, b)) if b >= hits => {}
            _ => best = Some((code, hits)),
        }
    }
    best.map(|(code, hits)| (code, (0.55 + 0.08 * hits as f32).min(0.95)))
}

/// The tag used for relay prefixes: the detected language code in upper case, e.g. `RU`.
pub fn relay_tag(code: &str) -> String {
    tag(code)
}

fn cyrillic_refine(text: &str, whatlang_code: &str) -> Option<(&'static str, f32)> {
    let lower = text.to_lowercase();
    let has_any = |letters: &[char]| letters.iter().any(|c| lower.contains(*c));
    // Letters that only one Cyrillic language uses.
    if has_any(&['і', 'ї', 'є', 'ґ']) {
        return Some(("uk", 0.85));
    }
    if has_any(&['ђ', 'ћ', 'љ', 'њ', 'џ']) {
        return Some(("sr", 0.85));
    }
    if has_any(&['ў']) {
        return Some(("be", 0.85));
    }
    if has_any(&['ы', 'э', 'ё']) {
        return Some(("ru", 0.85));
    }
    let words = words_of(text);
    let count = |list: &[&str]| words.iter().filter(|w| list.contains(&w.as_str())).count();
    let ru = count(&["привет", "спасибо", "что", "это", "как", "нет", "уже", "ещё", "еще", "всё", "меня", "тебя", "его", "нам", "вам", "тут", "там", "когда", "где", "почему", "зачем", "можно", "нужно", "хочешь", "будет", "были", "пожалуйста", "давай", "играть", "сервер", "дела", "хорошо", "почему"]);
    let uk = count(&["привіт", "дякую", "що", "це", "як", "хтось", "грати", "будемо", "треба", "добре", "дуже", "ласка", "чому", "коли", "вони", "вона", "між", "тут", "там", "мене", "тебе"]);
    let bg = count(&["здравей", "благодаря", "какво", "къде", "защо", "моля", "съм", "има", "няма", "добре", "много", "може", "сега", "играем", "заповядай"]);
    if uk > ru && uk >= bg && uk > 0 {
        return Some(("uk", 0.8));
    }
    if ru > 0 && ru >= bg {
        return Some(("ru", 0.8));
    }
    if bg > 0 {
        return Some(("bg", 0.75));
    }
    // No evidence: Cyrillic TF2 chat is overwhelmingly Russian, and whatlang's low-confidence
    // guesses between Bulgarian/Ukrainian on 1-2 word lines are not trustworthy.
    if matches!(whatlang_code, "bg" | "uk" | "be" | "mk" | "sr") {
        return Some(("ru", 0.5));
    }
    None
}


/// A message that mixes the target language with another script ("hello my friend как дела")
/// is detected as the majority language (English) and would be dropped as "already your
/// language". Returns the likely code of the foreign-script part (None when there is none) so
/// the caller can still translate the whole line and tag it with the foreign language.
pub fn mixed_foreign(text: &str, target: &str) -> Option<String> {
    // Only Latin-script targets are handled: the foreign part must be in another script.
    let latin_target = matches!(
        target,
        "en" | "fr" | "de" | "es" | "it" | "pt" | "nl" | "sv" | "da" | "no" | "pl" | "tr" | "cs"
            | "ro" | "hu" | "fi" | "id" | "ms" | "vi" | "ca" | "hr" | "sk" | "lt" | "lv" | "et"
            | "tl"
    );
    if !latin_target {
        return None;
    }
    // Relay lines ("[RU] Vlad: good morning") are already translations; the Cyrillic name
    // inside the tag/prefix must not make them look like mixed-language chat again.
    let scan = if text.trim_start().starts_with('[') {
        text.find(':').map(|i| &text[i + 1..]).unwrap_or(text)
    } else {
        text
    };
    let mut cyr = 0usize;
    let mut arab = 0usize;
    let mut thai = 0usize;
    let mut cjk = 0usize;
    let mut hangul = 0usize;
    let mut kana = 0usize;
    let mut greek = 0usize;
    let mut hebrew = 0usize;
    let mut devan = 0usize;
    for c in scan.chars() {
        if !c.is_alphabetic() || c.is_ascii_alphabetic() {
            continue;
        }
        let cp = c as u32;
        if (0x0400..=0x04FF).contains(&cp) {
            cyr += 1;
        } else if (0x0600..=0x06FF).contains(&cp) || (0x0750..=0x077F).contains(&cp) {
            arab += 1;
        } else if (0x0E00..=0x0E7F).contains(&cp) {
            thai += 1;
        } else if (0x4E00..=0x9FFF).contains(&cp) {
            cjk += 1;
        } else if (0xAC00..=0xD7AF).contains(&cp) {
            hangul += 1;
        } else if (0x3040..=0x30FF).contains(&cp) {
            kana += 1;
        } else if (0x0370..=0x03FF).contains(&cp) {
            greek += 1;
        } else if (0x0590..=0x05FF).contains(&cp) {
            hebrew += 1;
        } else if (0x0900..=0x097F).contains(&cp) {
            devan += 1;
        }
    }
    let cands: [(&str, usize); 9] = [
        ("ru", cyr),
        ("ar", arab),
        ("th", thai),
        ("zh", cjk),
        ("ko", hangul),
        ("ja", kana),
        ("el", greek),
        ("he", hebrew),
        ("hi", devan),
    ];
    let mut best: Option<(&str, usize)> = None;
    for (code, n) in cands {
        if n >= 2 && best.map_or(true, |(_, bn)| n > bn) {
            best = Some((code, n));
        }
    }
    best.map(|(code, _)| code.to_string())
}

#[cfg(test)]
mod tests {

    #[test]
    fn english_slang_af_is_not_danish() {
        for t in ["he's skeetless af", "skeetless af", "af", "cool af"] {
            let d = detect(t);
            assert!(d.is_none() || d.as_ref().unwrap().code == "en", "{t} -> {:?}", d.map(|d| (d.code, d.confidence)));
        }
        // real Danish still detected (other words remain in the hint list)
        let d = detect("jeg kan ikke lide det").unwrap();
        assert_eq!(d.code, "da");
    }

    #[test]
    fn mixed_foreign_finds_foreign_script_part() {
        assert_eq!(mixed_foreign("hello my friend как дела", "en").as_deref(), Some("ru"));
        assert_eq!(mixed_foreign("привет how are you", "en").as_deref(), Some("ru"));
        assert_eq!(mixed_foreign("hello my friend", "en"), None);
        assert_eq!(mixed_foreign("hello my friend привет", "ru"), None);
        assert_eq!(mixed_foreign("ok こんにちは friend", "en").as_deref(), Some("ja"));
        assert_eq!(mixed_foreign("[RU] Влад: good morning", "en"), None);
    }
    use super::*;

    #[test]
    fn registry_contains_required_commands() {
        for code in ["ru", "fr", "de", "es", "it", "pt", "pl", "tr", "ja", "ko", "zh", "ar", "nl", "sv", "uk", "en"] {
            let lang = lookup(code).unwrap_or_else(|| panic!("missing {code}"));
            assert!(!lang.name.is_empty());
        }
    }

    #[test]
    fn normalizes_variants() {
        assert_eq!(normalize_code("zh-CN"), "zh");
        assert_eq!(normalize_code("pt_BR"), "pt");
        assert_eq!(normalize_code("iw"), "he");
        assert_eq!(normalize_code("NB"), "no");
    }

    #[test]
    fn detects_clear_sentences() {
        let d = detect("Привет, как дела?").unwrap();
        assert_eq!(d.code, "ru", "{d:?}");
        assert_eq!(d.script, "Cyrillic");
        let d = detect("Tu veux jouer avec nous?").unwrap();
        assert_eq!(d.code, "fr", "{d:?}");
        let d = detect("Kommst du mit uns spielen?").unwrap();
        assert_eq!(d.code, "de", "{d:?}");
        let d = detect("今日はいい天気ですね").unwrap();
        assert_eq!(d.code, "ja", "{d:?}");
        let d = detect("你好，你今天过得怎么样？").unwrap();
        assert_eq!(d.code, "zh", "{d:?}");
        let d = detect("안녕하세요 반갑습니다").unwrap();
        assert_eq!(d.code, "ko", "{d:?}");
    }

    #[test]
    fn obvious_english_chat_is_not_foreign() {
        for t in [
            "so tuff",
            "no but",
            "we?",
            "hey what",
            "yes yes",
            "yeah, what",
            "what the hell",
            "who the hell",
            "what does that mean",
            "what does that mean *uses fake laugh*",
            "they just break teleporters",
            "whys they kicking u",
            "can't heal me rn",
            "all good he didn't hate me",
            "well thats mid honestly",
            "2 cheaters on the enemy team",
            "gg wp",
            "tuff",
        ] {
            let d = detect(t).expect("should detect");
            assert_eq!(d.code, "en", "{t:?} -> {d:?}");
        }
        // genuine short foreign lines still win
        assert_eq!(detect("hola amigo").unwrap().code, "es");
        assert_eq!(detect("danke schön").unwrap().code, "de");
        assert_eq!(detect("ciao come stai").unwrap().code, "it");
        assert_eq!(detect("bonjour à tous").unwrap().code, "fr");
        assert_eq!(detect("no hablo ingles").unwrap().code, "es");
    }

    #[test]
    fn english_inflections_are_english() {
        assert!(en_word("kicking"));
        assert!(en_word("stopped"));
        assert!(en_word("teleporters"));
        assert!(en_word("cheaters"));
        assert!(!en_word("kickkaantunu"));
    }

    #[test]
    fn detects_short_arabic_chat_lines() {
        for s in ["مرحبا", "كيف حالك؟", "سلام", "السلام عليكم", "يا شباب"] {
            let d = detect(s).unwrap();
            assert_eq!(d.code, "ar", "{s:?} -> {d:?}");
        }
    }

    #[test]
    fn detects_short_foreign_messages_with_hints() {
        assert_eq!(detect("hola amigo").unwrap().code, "es");
        assert_eq!(detect("danke schön").unwrap().code, "de");
        assert_eq!(detect("merci beaucoup").unwrap().code, "fr");
    }

    #[test]
    fn english_is_detected_as_english() {
        let d = detect("Hello, how are you doing today?").unwrap();
        assert_eq!(d.code, "en", "{d:?}");
        let d = detect("are you coming to the next round with us");
        assert!(d.is_none() || d.unwrap().code == "en", "short English may be undetermined");
        // Chat slang is English: detected as "en" so it is never translated (undetermined
        // would also skip, but "en" is the accurate label and takes the already-English path).
        assert_eq!(detect("gg").unwrap().code, "en");
        assert_eq!(detect("ok").unwrap().code, "en");
        assert_eq!(detect("lol").unwrap().code, "en");
    }

    #[test]
    fn punctuation_only_is_not_detected() {
        assert!(detect("...").is_none());
        assert!(detect("?!?!").is_none());
        assert!(detect("12345").is_none());
    }

    #[test]
    fn short_cyrillic_lines_resolve_to_russian_when_ambiguous() {
        assert_eq!(detect("Тележку").unwrap().code, "ru");
        assert_eq!(detect("синие").unwrap().code, "ru");
        assert_eq!(detect("я украинец").unwrap().code, "ru");
        // Distinctively Ukrainian text stays Ukrainian.
        assert_eq!(detect("Привіт, як справи?").unwrap().code, "uk");
        assert_eq!(detect("дякую, що це таке").unwrap().code, "uk");
    }

    #[test]
    fn whatlang_mapping_is_stable() {
        assert_eq!(code_from_whatlang(Lang::Rus), Some("ru"));
        assert_eq!(code_from_whatlang(Lang::Cmn), Some("zh"));
        assert_eq!(code_from_whatlang(Lang::Eng), Some("en"));
    }

    #[test]
    fn detects_short_french_and_rejects_ambiguous_english() {
        assert_eq!(detect("phlog est un sale idiot").map(|d| d.code), Some("fr".to_string()));
        assert_eq!(detect("non*").map(|d| d.code), Some("fr".to_string()));
        assert_eq!(detect("no hablo ingles").map(|d| d.code), Some("es".to_string()));
        // short English that whatlang mis-guesses (Romanian 0.32) resolves to English
        assert_eq!(detect("nice cliff").unwrap().code, "en");
        // no English signal at all and whatlang is unsure -> undetermined
        assert!(detect("kumo des ga nani ka?").is_none());
    }
}
