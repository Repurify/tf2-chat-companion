//! Translation providers, input-limit handling and a persistent translation cache.
//!
//! Providers (the configured one is tried first, the free Google endpoint is the fallback):
//!   * `google`         - Google Translate free web endpoint (no API key)
//!   * `deepl`          - DeepL API (API key; the free host is picked from the ":fx" key suffix)
//!   * `libretranslate` - LibreTranslate HTTP API (optional API key; local server by default)
//!
//! A provider's input limit is handled here by sentence-aware input segmentation: the text is
//! split to fit the provider, every part is translated, and the parts are joined again into
//! the complete translation before the caller segments it for TF2.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::AppConfig;
use crate::lang;
use crate::segment;

pub const UA: &str = "TF2ChatTranslator/1.0 (Windows; TF2 companion utility)";
pub const PROVIDERS: &[&str] = &["google", "deepl", "libretranslate"];

#[derive(Debug, Clone, PartialEq)]
pub struct TranslateRequest {
    pub text: String,
    /// Source code or "auto".
    pub src: String,
    pub tgt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TranslateResult {
    pub text: String,
    pub provider: String,
    pub detected_src: Option<String>,
}

/// Maximum input size per request for each provider (UTF-8 bytes).
pub fn input_limit_bytes(provider: &str) -> usize {
    match provider {
        "libretranslate" => 1800,
        "google" => 4500,
        "deepl" => 40000,
        _ => 2000,
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .user_agent(UA)
        .build()
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn short_err(e: &str) -> String {
    let mut s: String = e.chars().take(180).collect();
    if e.chars().count() > 180 {
        s.push('…');
    }
    s
}

fn json_error_message(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.as_str().map(|s| s.to_string()).or_else(|| e.get("message").and_then(|m| m.as_str()).map(|s| s.to_string())))
                .or_else(|| v.get("message").and_then(|m| m.as_str()).map(|s| s.to_string()))
        })
        .unwrap_or_else(|| body.chars().take(160).collect())
}

fn map_ureq_err(provider: &str, e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let msg = json_error_message(&body);
            if msg.trim().is_empty() {
                format!("{provider} returned HTTP {code}")
            } else {
                format!("{provider} returned HTTP {code}: {}", short_err(msg.trim()))
            }
        }
        ureq::Error::Transport(t) => format!("{provider} network error: {t}"),
    }
}

fn google_target(tgt: &str) -> String {
    match tgt {
        "zh" => "zh-CN".to_string(),
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------------------------
// Provider implementations
// ---------------------------------------------------------------------------------------------

fn google_once(cfg: &AppConfig, req: &TranslateRequest) -> Result<TranslateResult, String> {
    let _ = cfg;
    let sl = if req.src.is_empty() || req.src == "auto" { "auto".to_string() } else { lang::normalize_code(&req.src) };
    let tl = google_target(&lang::normalize_code(&req.tgt));
    let url = format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl={}&tl={}&dt=t&q={}",
        url_encode(&sl),
        url_encode(&tl),
        url_encode(&req.text)
    );
    let primary = agent()
        .get(&url)
        .call()
        .map_err(|e| map_ureq_err("Google", e))
        .and_then(|resp| resp.into_json::<Value>().map_err(|e| format!("Google returned an unreadable response: {e}")))
        .and_then(|v| parse_google(&v));
    if primary.is_ok() {
        return primary;
    }
    // translate.googleapis.com rate-limits / blocks the gtx client from time to time (an HTML
    // "Sorry…" page). The Chrome-extension dictionary host is a separate service that keeps
    // answering; use it as a fallback with the same source/target parameters.
    let url2 = format!(
        "https://clients5.google.com/translate_a/t?client=dict-chrome-ex&sl={}&tl={}&q={}",
        url_encode(&sl),
        url_encode(&tl),
        url_encode(&req.text)
    );
    let resp2 = agent().get(&url2).call().map_err(|_| primary.clone().err().unwrap_or_else(|| "Google request failed".to_string()))?;
    let v2: Value = resp2
        .into_json()
        .map_err(|_| primary.clone().err().unwrap_or_else(|| "Google returned an unreadable response".to_string()))?;
    parse_google_dict(&v2, if sl == "auto" { None } else { Some(sl.as_str()) }).map_err(|e2| {
        let e1 = primary.err().unwrap_or_default();
        format!("{e1}; fallback: {e2}")
    })
}

/// Parses the `clients5.google.com/translate_a/t?client=dict-chrome-ex` response.
/// Shapes seen: `[["oui","en"]]` (auto: [translated, detected]) and `["Yes"]` (explicit source),
/// or a list of either for multi-sentence text.
fn parse_google_dict(v: &Value, src: Option<&str>) -> Result<TranslateResult, String> {
    let arr = v.as_array().ok_or("Google dictionary endpoint returned an unexpected response")?;
    let mut parts: Vec<String> = Vec::new();
    let mut detected: Option<String> = None;
    for item in arr {
        if let Some(s) = item.as_str() {
            parts.push(s.to_string());
        } else if let Some(a) = item.as_array() {
            if let Some(s) = a.first().and_then(|x| x.as_str()) {
                parts.push(s.to_string());
            }
            if let Some(l) = a.get(1).and_then(|x| x.as_str()) {
                let norm = lang::normalize_code(l);
                if !norm.is_empty() {
                    detected = Some(norm);
                }
            }
        }
    }
    let text = parts.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err("Google dictionary endpoint returned an empty translation".to_string());
    }
    let detected = detected.or_else(|| src.map(|s| lang::normalize_code(s)));
    Ok(TranslateResult { text, provider: "google".into(), detected_src: detected })
}

fn parse_google(v: &Value) -> Result<TranslateResult, String> {
    let segs = v.get(0).and_then(|a| a.as_array()).ok_or("Google returned no translation segments")?;
    let mut out = String::new();
    for seg in segs {
        if let Some(s) = seg.get(0).and_then(|x| x.as_str()) {
            out.push_str(s);
        }
    }
    if out.trim().is_empty() {
        return Err("Google returned an empty translation".to_string());
    }
    let detected = v.get(2).and_then(|x| x.as_str()).map(lang::normalize_code);
    Ok(TranslateResult { text: out.trim().to_string(), provider: "google".into(), detected_src: detected })
}

fn libre_once(cfg: &AppConfig, req: &TranslateRequest) -> Result<TranslateResult, String> {
    let base = cfg.libretranslate_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("LibreTranslate URL is not configured".to_string());
    }
    let url = if base.ends_with("/translate") { base.to_string() } else { format!("{base}/translate") };
    let src = if req.src.is_empty() { "auto".to_string() } else { lang::normalize_code(&req.src) };
    let mut body = serde_json::json!({
        "q": req.text,
        "source": src,
        "target": lang::normalize_code(&req.tgt),
        "format": "text",
    });
    let key = cfg.libretranslate_key();
    if !key.is_empty() {
        body["api_key"] = Value::String(key);
    }
    let resp = agent()
        .post(&url)
        .set("Content-Type", "application/json")
        .send_json(body)
        .map_err(|e| map_ureq_err("LibreTranslate", e))?;
    let v: Value = resp.into_json().map_err(|e| format!("LibreTranslate returned an unreadable response: {e}"))?;
    parse_libre(&v, &src)
}

fn parse_libre(v: &Value, src: &str) -> Result<TranslateResult, String> {
    let text = v
        .get("translatedText")
        .and_then(|t| t.as_str())
        .ok_or("LibreTranslate returned no translatedText")?;
    if text.trim().is_empty() {
        return Err("LibreTranslate returned an empty translation".to_string());
    }
    let detected = v
        .get("detectedLanguage")
        .and_then(|d| d.get("language"))
        .and_then(|l| l.as_str())
        .map(lang::normalize_code)
        .or_else(|| if src != "auto" { Some(src.to_string()) } else { None });
    Ok(TranslateResult { text: text.trim().to_string(), provider: "libretranslate".into(), detected_src: detected })
}

fn deepl_target(tgt: &str) -> String {
    match lang::normalize_code(tgt).as_str() {
        "en" => "EN-US".to_string(),
        "pt" => "PT-PT".to_string(),
        "zh" => "ZH-HANS".to_string(),
        other => other.to_ascii_uppercase(),
    }
}

fn deepl_once(cfg: &AppConfig, req: &TranslateRequest) -> Result<TranslateResult, String> {
    let key = cfg.deepl_key();
    if key.is_empty() {
        return Err("DeepL API key is not configured".to_string());
    }
    // DeepL free-plan keys end with ":fx" and must use the api-free host; Pro keys use api.
    let host = if key.trim_end().ends_with(":fx") { "https://api-free.deepl.com" } else { "https://api.deepl.com" };
    let url = format!("{host}/v2/translate");
    let mut form = format!("text={}&target_lang={}", url_encode(&req.text), url_encode(&deepl_target(&req.tgt)));
    if !req.src.is_empty() && req.src != "auto" {
        form.push_str(&format!("&source_lang={}", url_encode(&lang::normalize_code(&req.src).to_ascii_uppercase())));
    }
    let resp = agent()
        .post(&url)
        .set("Authorization", &format!("DeepL-Auth-Key {key}"))
        .set("Content-Type", "application/x-www-form-urlencoded")
        .send_string(&form)
        .map_err(|e| map_ureq_err("DeepL", e))?;
    let v: Value = resp.into_json().map_err(|e| format!("DeepL returned an unreadable response: {e}"))?;
    parse_deepl(&v)
}

fn parse_deepl(v: &Value) -> Result<TranslateResult, String> {
    let t = v
        .get("translations")
        .and_then(|t| t.get(0))
        .ok_or("DeepL returned no translations")?;
    let text = t.get("text").and_then(|x| x.as_str()).ok_or("DeepL returned no text")?;
    let detected = t.get("detected_source_language").and_then(|x| x.as_str()).map(lang::normalize_code);
    Ok(TranslateResult { text: text.trim().to_string(), provider: "deepl".into(), detected_src: detected })
}

fn translate_once(provider: &str, cfg: &AppConfig, req: &TranslateRequest) -> Result<TranslateResult, String> {
    match provider {
        "google" => google_once(cfg, req),
        "libretranslate" => libre_once(cfg, req),
        "deepl" => deepl_once(cfg, req),
        other => Err(format!("Unknown translation provider '{other}'")),
    }
}

/// Translates with a single provider. If the text exceeds the provider's input limit it is
/// split on sentence/word boundaries, each part is translated and the parts are joined.
pub fn translate_with(provider: &str, cfg: &AppConfig, req: &TranslateRequest) -> Result<TranslateResult, String> {
    let text = req.text.trim();
    if text.is_empty() {
        return Err("Nothing to translate".to_string());
    }
    let limit = input_limit_bytes(provider);
    if text.len() <= limit && text.chars().count() <= limit {
        return translate_once(provider, cfg, &TranslateRequest { text: text.to_string(), ..req.clone() });
    }
    let parts = segment::split_body(text, limit, limit);
    if parts.is_empty() {
        return Err("Nothing to translate".to_string());
    }
    let mut out = String::new();
    let mut detected: Option<String> = None;
    for (i, part) in parts.iter().enumerate() {
        let r = translate_once(provider, cfg, &TranslateRequest { text: part.clone(), ..req.clone() })?;
        if i == 0 {
            detected = r.detected_src.clone();
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(r.text.trim());
    }
    Ok(TranslateResult { text: out, provider: provider.to_string(), detected_src: detected })
}

// ---------------------------------------------------------------------------------------------
// Cached service with provider fallback
// ---------------------------------------------------------------------------------------------

pub struct TranslateService {
    cache: Mutex<HashMap<String, TranslateResult>>,
    path: PathBuf,
    inserts: AtomicU32,
}

impl TranslateService {
    pub fn new(path: PathBuf) -> Self {
        let cache: HashMap<String, TranslateResult> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self { cache: Mutex::new(cache), path, inserts: AtomicU32::new(0) }
    }

    pub fn cache_len(&self) -> usize {
        self.cache.lock().map(|c| c.len()).unwrap_or(0)
    }

    pub fn clear_cache(&self) {
        if let Ok(mut c) = self.cache.lock() {
            c.clear();
        }
        let _ = std::fs::write(&self.path, "{}");
    }

    fn save_cache(&self) {
        if let Ok(c) = self.cache.lock() {
            if let Ok(json) = serde_json::to_string(&*c) {
                let _ = std::fs::write(&self.path, json);
            }
        }
    }

    /// Translates using the configured provider chain, with cache and fallback.
    pub fn translate(&self, cfg: &AppConfig, text: &str, src: &str, tgt: &str) -> Result<TranslateResult, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("Nothing to translate".to_string());
        }
        let src_norm = if src.is_empty() { "auto".to_string() } else { lang::normalize_code(src) };
        let tgt_norm = lang::normalize_code(tgt);
        if src_norm != "auto" && src_norm == tgt_norm {
            return Ok(TranslateResult { text: text.to_string(), provider: "none".into(), detected_src: Some(src_norm) });
        }
        let chain = cfg.provider_chain();
        // Cache lookup: any provider in the chain that already translated this text.
        for p in &chain {
            let key = format!("{p}|{src_norm}|{tgt_norm}|{text}");
            if let Ok(c) = self.cache.lock() {
                if let Some(hit) = c.get(&key) {
                    return Ok(hit.clone());
                }
            }
        }
        let mut errors: Vec<String> = Vec::new();
        for p in &chain {
            let req = TranslateRequest { text: text.to_string(), src: src_norm.clone(), tgt: tgt_norm.clone() };
            match translate_with(p, cfg, &req) {
                Ok(mut res) => {
                    // A provider that auto-detected the source is recorded for the caller.
                    if res.detected_src.as_deref() == Some("") {
                        res.detected_src = None;
                    }
                    let key = format!("{p}|{src_norm}|{tgt_norm}|{text}");
                    if let Ok(mut c) = self.cache.lock() {
                        if c.len() >= 5000 {
                            c.clear();
                        }
                        c.insert(key, res.clone());
                    }
                    if self.inserts.fetch_add(1, Ordering::Relaxed) % 8 == 7 {
                        self.save_cache();
                    }
                    return Ok(res);
                }
                Err(e) => errors.push(format!("{p}: {}", short_err(&e))),
            }
        }
        Err(format!("All translation providers failed - {}", errors.join("; ")))
    }

    pub fn flush(&self) {
        self.save_cache();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_encode_escapes_unicode_and_reserved() {
        assert_eq!(url_encode("hello world"), "hello%20world");
        assert_eq!(url_encode("Привет"), "%D0%9F%D1%80%D0%B8%D0%B2%D0%B5%D1%82");
        assert_eq!(url_encode("a|b&c=d"), "a%7Cb%26c%3Dd");
    }

    #[test]
    fn parses_google_response() {
        let v: Value = serde_json::from_str(
            r#"[[["Hi, how are you?","Привет, как дела?",null,null,10]],null,"ru",null,null,null,null,[]]"#,
        )
        .unwrap();
        let r = parse_google(&v).unwrap();
        assert_eq!(r.text, "Hi, how are you?");
        assert_eq!(r.detected_src.as_deref(), Some("ru"));
        assert_eq!(r.provider, "google");
    }

    #[test]
    fn parses_google_multi_segment_response() {
        let v: Value = serde_json::from_str(
            r#"[[["Hello! ","Привет! ",null,null,10],["How are you?","Как дела?",null,null,10]],null,"ru"]"#,
        )
        .unwrap();
        assert_eq!(parse_google(&v).unwrap().text, "Hello! How are you?");
    }

    #[test]
    fn parses_libre_response() {
        let v: Value = serde_json::from_str(r#"{"translatedText":"Hello"}"#).unwrap();
        let r = parse_libre(&v, "auto").unwrap();
        assert_eq!(r.text, "Hello");
        assert_eq!(r.provider, "libretranslate");
        assert!(parse_libre(&serde_json::json!({"error":"Invalid target"}), "auto").is_err());
    }

    #[test]
    fn parses_deepl_response() {
        let v: Value = serde_json::from_str(
            r#"{"translations":[{"detected_source_language":"RU","text":"Hello"}]}"#,
        )
        .unwrap();
        let r = parse_deepl(&v).unwrap();
        assert_eq!(r.text, "Hello");
        assert_eq!(r.detected_src.as_deref(), Some("ru"));
        assert_eq!(r.provider, "deepl");
    }

    #[test]
    fn long_input_is_split_before_calling_provider() {
        // Verify the splitter respects the provider limit without touching the network.
        let provider = "libretranslate";
        let limit = input_limit_bytes(provider);
        let long = "This is a sentence. ".repeat(120);
        assert!(long.len() > limit);
        let parts = segment::split_body(&long, limit, limit);
        assert!(parts.len() > 1);
        for p in &parts {
            assert!(p.len() <= limit, "{} > {limit}", p.len());
        }
        let joined = parts.join(" ");
        assert_eq!(joined.len(), long.trim().len());
    }

    #[test]
    fn target_and_source_mappings() {
        assert_eq!(google_target("zh"), "zh-CN");
        assert_eq!(deepl_target("en"), "EN-US");
        assert_eq!(deepl_target("pt"), "PT-PT");
        assert_eq!(deepl_target("ru"), "RU");
    }

    #[test]
    fn cache_hits_without_network() {
        let dir = std::env::temp_dir().join("tf2ct-cache-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let svc = TranslateService::new(dir.join("cache.json"));
        let mut cache = svc.cache.lock().unwrap();
        cache.insert(
            "google|ru|en|Привет".to_string(),
            TranslateResult { text: "Hi".into(), provider: "google".into(), detected_src: Some("ru".into()) },
        );
        drop(cache);
        let cfg = AppConfig::default();
        let r = svc.translate(&cfg, "Привет", "ru", "en").unwrap();
        assert_eq!(r.text, "Hi");
        assert_eq!(svc.cache_len(), 1);
    }

    #[test]
    fn unknown_provider_is_reported() {
        let cfg = AppConfig::default();
        let req = TranslateRequest { text: "x".into(), src: "auto".into(), tgt: "en".into() };
        assert!(translate_with("bogus", &cfg, &req).unwrap_err().contains("Unknown"));
    }

    #[test]
    fn parses_google_dictionary_endpoint_shapes() {
        let v: Value = serde_json::from_str(r#"[["oui","en"]]"#).unwrap();
        let r = parse_google_dict(&v, None).unwrap();
        assert_eq!(r.text, "oui");
        assert_eq!(r.detected_src.as_deref(), Some("en"));
        let v: Value = serde_json::from_str(r#"["Yes"]"#).unwrap();
        let r = parse_google_dict(&v, Some("fr")).unwrap();
        assert_eq!(r.text, "Yes");
        assert_eq!(r.detected_src.as_deref(), Some("fr"));
        let v: Value = serde_json::from_str(r#"[["Hello world.","fr"],["How are you?","fr"]]"#).unwrap();
        let r = parse_google_dict(&v, None).unwrap();
        assert_eq!(r.text, "Hello world. How are you?");
    }
}

