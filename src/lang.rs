//! Language registry and offline language detection (whatlang + stopword hints for short text).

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

    // Short Latin messages ("hola amigo", "danke") get very low whatlang confidence. A small
    // stopword hint list resolves the common European languages without a network call.
    if info.script() == Script::Latin && confidence < 0.6 {
        if let Some((hint_code, hint_conf)) = hint_language(trimmed) {
            if hint_conf > confidence {
                code = hint_code.to_string();
                confidence = hint_conf;
                reliable = true;
            }
        }
    }

    // Obvious English chat must never be translated: short slang lines ("so tuff", "bc when u
    // get a kill u hear a bell sound") get small-confidence foreign guesses from whatlang, and
    // a single shared word (Italian "so") wins the stopword hints. Enough English evidence
    // overrides any weak non-English result.
    if info.script() == Script::Latin && code != "en" {
        let words = words_of(trimmed);
        let en_hits = words.iter().filter(|w| EN_WORDS.contains(&w.as_str())).count();
        if en_hits >= 2 || (en_hits >= 1 && (confidence < 0.62 || words.len() == 1)) {
            code = "en".to_string();
            confidence = confidence.max((0.6 + 0.05 * en_hits.min(6) as f32).min(0.95));
            reliable = true;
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

    // Short Latin-script chat slang ("gg", "lol", "ok") has no language signal at all; whatlang
    // still returns an arbitrary guess with near-zero confidence. Treat that as undetermined so
    // casual chat is never pointlessly translated. Non-Latin scripts stay valid even when the
    // sentence is short, because the script itself identifies the language family.
    if info.script() == Script::Latin && confidence < 0.45 {
        return None;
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

/// Common English words + TF2 chat slang. Also used to override weak non-English guesses:
/// short English chat ("so tuff", "bc when u get a kill u hear a bell sound") gets misread as
/// Italian/Portuguese/etc. by whatlang and by single-word stopword collisions (Italian "so").
const EN_WORDS: &[&str] = &[
    "the", "and", "you", "what", "how", "why", "where", "when", "this", "that", "with", "have",
    "are", "hello", "thanks", "thank", "please", "pls", "plz", "want", "your", "from", "they",
    "will", "would", "could", "should", "about", "gonna", "wanna", "gotta", "anyone", "someone",
    "there", "here", "so", "is", "was", "were", "to", "of", "in", "it", "its", "it's", "on", "off",
    "at", "be", "or", "an", "as", "by", "my", "me", "we", "he", "she", "him", "her", "us", "them",
    "his", "not", "no", "yes", "do", "does", "did", "dont", "don't", "didnt", "didn't", "cant",
    "can't", "wont", "won't", "just", "like", "get", "got", "go", "going", "know", "think", "good",
    "bad", "nice", "thx", "ty", "hi", "hey", "sup", "bro", "bruh", "dude", "man", "guys", "lol",
    "lmao", "rofl", "idk", "idc", "ngl", "tbh", "fr", "rn", "bc", "cuz", "coz", "cause", "u", "ur",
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
    ("da", &["hej", "tak", "hvordan", "hvad", "ikke", "med", "og", "vil", "spille", "kommer", "også", "ogsaa", "meget", "nogen", "jeg", "du", "han", "hun", "vi", "de", "det", "en", "et", "er", "til", "på", "pa", "af", "som", "men", "eller", "hvem", "hvor", "hvornår", "hvornaar", "kan", "skal", "går", "gar", "spiller", "her", "der", "nu", "så", "sa", "lidt"]),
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

#[cfg(test)]
mod tests {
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
    fn obvious_english_slang_is_not_foreign() {
        for s in [
            "so tuff",
            "was that tuff to say ?",
            "bc when u get a kill u hear a bell sound",
            "ngl that was tuff",
            "u got a kill lol",
            "gg wp",
            "tuff",
        ] {
            let d = detect(s).expect("should detect");
            assert_eq!(d.code, "en", "{s:?} -> {d:?}");
        }
        // genuine short foreign lines still win
        assert_eq!(detect("hola amigo").unwrap().code, "es");
        assert_eq!(detect("danke schön").unwrap().code, "de");
        assert_eq!(detect("ciao come stai").unwrap().code, "it");
        assert_eq!(detect("bonjour à tous").unwrap().code, "fr");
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
