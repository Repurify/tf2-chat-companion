//! Application configuration and Windows secret storage.
//!
//! Everything lives in `%APPDATA%\TF2ChatCompanion\config.json`. The RCON password and API
//! keys are DPAPI-encrypted for the current Windows user; they are never written in clear
//! text and never logged.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::segment::SegmentConfig;

pub const APP_DIR_NAME: &str = "TF2ChatCompanion";
/// Folder used by the app under its previous name ("TF2 Chat Translator"); migrated once.
pub const LEGACY_APP_DIR_NAME: &str = "TF2ChatTranslator";
pub const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1500);

fn default_host() -> String {
    // Matches the usual `ip 0.0.0.0` listen-server config; Connection::connect_host() maps the
    // wildcard to 127.0.0.1 for the socket because 0.0.0.0 is not connectable on Windows.
    "0.0.0.0".to_string()
}
fn default_port() -> u16 {
    27015
}
fn default_true() -> bool {
    true
}
fn default_target() -> String {
    "en".to_string()
}
fn default_provider() -> String {
    "google".to_string()
}
fn default_relay_channel() -> String {
    "party".to_string()
}
fn default_out_channel() -> String {
    "public".to_string()
}
fn default_trash_channel() -> String {
    "public".to_string()
}

fn default_libretranslate() -> String {
    "http://127.0.0.1:5000".to_string()
}
fn default_max_chars() -> usize {
    127
}
fn default_max_bytes() -> usize {
    127
}
fn default_margin() -> usize {
    4
}
fn default_min_interval() -> u64 {
    1200
}
fn default_burst_max() -> u32 {
    2
}
fn default_burst_window() -> u64 {
    10_000
}
fn default_queue_max() -> usize {
    40
}
fn default_queue_expiry() -> u64 {
    120
}
fn default_dedupe() -> u64 {
    1500
}
fn default_echo_window() -> u64 {
    15000
}
fn default_history_max() -> usize {
    2000
}

/// One saved Auto-Message entry: a fixed message sent repeatedly on a channel.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AutoMessage {
    /// Stable id used by the engine's timer map (UI assigns max+1 for new rows).
    #[serde(default)]
    pub id: u64,
    /// Whether this entry is currently sending.
    #[serde(default)]
    pub enabled: bool,
    /// Message text; sent as typed (trimmed). Empty entries are skipped.
    #[serde(default)]
    pub text: String,
    /// Repeat interval in seconds (clamped to >= 1).
    #[serde(default = "default_auto_msg_interval")]
    pub interval_secs: u64,
    /// "public" | "team" | "party".
    #[serde(default = "default_trash_channel")]
    pub channel: String,
}

fn default_auto_msg_interval() -> u64 {
    60
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppConfig {
    // ---- TF2 integration ----
    #[serde(default)]
    pub tf2_dir: String,
    #[serde(default)]
    pub console_log: String,
    #[serde(default = "default_host")]
    pub rcon_host: String,
    #[serde(default = "default_port")]
    pub rcon_port: u16,
    /// DPAPI-protected RCON password (hex). Never plain text.
    #[serde(default)]
    pub rcon_password_dpapi: Option<String>,

    // ---- Translation providers ----
    #[serde(default = "default_provider")]
    pub provider_primary: String,
    /// Fall back to the free Google endpoint when the selected provider fails. No UI switch;
    /// on by default (advanced users can turn it off in config.json).
    #[serde(default = "default_true")]
    pub provider_fallback: bool,
    #[serde(default = "default_libretranslate")]
    pub libretranslate_url: String,
    #[serde(default)]
    pub libretranslate_key_dpapi: Option<String>,
    #[serde(default)]
    pub deepl_key_dpapi: Option<String>,

    // ---- Languages ----
    #[serde(default = "default_target")]
    pub target_lang: String,
    /// Empty = all languages are translated.
    #[serde(default)]
    pub enabled_languages: Vec<String>,
    #[serde(default)]
    pub ignored_languages: Vec<String>,

    // ---- Automatic translation / relay ----
    #[serde(default = "default_true")]
    pub auto_translate: bool,
    #[serde(default = "default_true")]
    pub translate_public: bool,
    #[serde(default = "default_true")]
    pub translate_team: bool,
    #[serde(default = "default_true")]
    pub translate_party: bool,
    #[serde(default = "default_true")]
    pub relay_enabled: bool,
    #[serde(default = "default_relay_channel")]
    pub relay_channel: String,
    /// Execute recognised `/commands` that the local player types into TF2 chat itself
    /// (visible in console.log as own-name chat lines); the result goes to the outgoing channel.
    #[serde(default = "default_true")]
    pub allow_chat_commands: bool,
    #[serde(default = "default_true")]
    pub morse_auto: bool,
    #[serde(default = "default_true")]
    pub morse_relay: bool,

    // ---- Auto trash talk (/trashtalk) ----
    /// Send a short trash-talk line when the killfeed shows the local player got a kill.
    #[serde(default)]
    pub trash_talk: bool,
    /// Face-only kill chat (/faces): kaomoji face + action word, mutually exclusive with trash_talk.
    #[serde(default)]
    pub faces: bool,
    /// Channel trash talk / faces lines go to: "public" (default), "team" or "party".
    #[serde(default = "default_trash_channel")]
    pub trash_talk_channel: String,
    /// Optional custom trash-talk lines, one per line. `{name}` = victim's name. When empty the
    /// built-in pools (generic + class-flavoured, picked from the kill weapon) are used.
    #[serde(default)]
    pub trash_talk_custom: String,

    // ---- Auto-Message tab: saved messages sent on a repeating timer ----
    #[serde(default)]
    pub auto_messages: Vec<AutoMessage>,

    // ---- Auto death excuses (/deathsay) ----
    /// Send a creative death excuse when the killfeed shows the local player died.
    #[serde(default)]
    pub death_say: bool,
    /// Face-only death chat (/deathsay-faces): kaomoji face + word instead of an excuse line.
    #[serde(default)]
    pub death_say_faces: bool,
    /// Channel death excuses go to: "public" (default), "team" or "party".
    #[serde(default = "default_trash_channel")]
    pub death_say_channel: String,
    /// Optional custom death-excuse lines, one per line. `{name}` = killer, `{weapon}` = weapon.
    #[serde(default)]
    pub death_say_custom: String,

    // ---- Shared-key chat encryption (/encrypt, /decrypt) ----
    /// DPAPI-protected shared passphrase (hex). Never plain text.
    #[serde(default)]
    pub encryption_key_dpapi: Option<String>,
    /// Relay successfully decrypted incoming ENC1 messages to the relay channel.
    #[serde(default = "default_true")]
    pub encrypt_relay: bool,
    /// "Arabic for Photoshop/TF2" transform: outgoing Arabic is rewritten into reversed
    /// Arabic Presentation Forms so TF2's shaping-less left-to-right chat font shows it
    /// connected and in the right order. Incoming presentation-form text is converted back
    /// to logical Arabic either way.
    #[serde(default = "default_true")]
    pub arabic_fix: bool,

    // ---- Output formatting ----
    #[serde(default = "default_true")]
    pub numbering: bool,
    #[serde(default = "default_true")]
    pub use_quotes: bool,
    #[serde(default = "default_out_channel")]
    pub out_channel: String,
    #[serde(default = "default_max_chars")]
    pub max_chars: usize,
    #[serde(default = "default_max_bytes")]
    pub max_bytes: usize,
    #[serde(default = "default_margin")]
    pub safety_margin: usize,

    // ---- Queue / rate limit ----
    #[serde(default = "default_min_interval")]
    pub min_interval_ms: u64,
    #[serde(default = "default_burst_max")]
    pub burst_max: u32,
    #[serde(default = "default_burst_window")]
    pub burst_window_ms: u64,
    #[serde(default = "default_queue_max")]
    pub queue_max: usize,
    #[serde(default = "default_queue_expiry")]
    pub queue_expiry_s: u64,

    // ---- Input ----
    #[serde(default)]
    pub own_name: String,

    // ---- Misc ----
    /// Send `con_logfile <name>` over the client RCON connection when the console log stops
    /// updating (map loads reset the cvar) or right after connecting. Session-only cvar set;
    /// launch options and cfg files are never touched.
    #[serde(default = "default_true")]
    pub ensure_console_logging: bool,
    /// Show the Killfeed tab (live console killfeed + demo-derived assists/flags).
    #[serde(default)]
    pub killfeed_tab: bool,
    /// Show the Players tab and activate the player ignore list below.
    #[serde(default)]
    pub ignore_tab: bool,
    /// Players to ignore in auto trash talk / death excuses: names or SteamIDs, one per line.
    #[serde(default)]
    pub ignore_list: String,
    /// User-assigned aliases for the Players scoreboard: SteamID3 ("U:1:...") → custom label.
    #[serde(default)]
    pub player_aliases: BTreeMap<String, String>,
    /// Party-chat notice when a player with a custom alias joins (custom aliases only, never history).
    #[serde(default = "default_true")]
    pub alias_join_announce: bool,
    #[serde(default = "default_dedupe")]
    pub dedupe_window_ms: u64,
    #[serde(default = "default_echo_window")]
    pub echo_suppress_window_ms: u64,
    #[serde(default = "default_history_max")]
    pub history_max: usize,
    #[serde(default)]
    pub debug_log: bool,
    #[serde(default)]
    pub window_w: Option<f32>,
    #[serde(default)]
    pub window_h: Option<f32>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            tf2_dir: String::new(),
            console_log: String::new(),
            rcon_host: default_host(),
            rcon_port: default_port(),
            rcon_password_dpapi: None,
            provider_primary: default_provider(),
            provider_fallback: true,
            libretranslate_url: default_libretranslate(),
            libretranslate_key_dpapi: None,
            deepl_key_dpapi: None,
            target_lang: default_target(),
            enabled_languages: Vec::new(),
            ignored_languages: Vec::new(),
            auto_translate: true,
            translate_public: true,
            translate_team: true,
            translate_party: true,
            relay_enabled: true,
            relay_channel: default_relay_channel(),
            allow_chat_commands: true,
            morse_auto: true,
            morse_relay: true,
            trash_talk: false,
            faces: false,
            trash_talk_channel: default_trash_channel(),
            trash_talk_custom: String::new(),
            auto_messages: Vec::new(),
            death_say: false,
            death_say_faces: false,
            death_say_channel: default_trash_channel(),
            death_say_custom: String::new(),
            encryption_key_dpapi: None,
            encrypt_relay: true,
            arabic_fix: true,
            numbering: true,
            use_quotes: true,
            out_channel: default_out_channel(),
            max_chars: default_max_chars(),
            max_bytes: default_max_bytes(),
            safety_margin: default_margin(),
            min_interval_ms: default_min_interval(),
            burst_max: default_burst_max(),
            burst_window_ms: default_burst_window(),
            queue_max: default_queue_max(),
            queue_expiry_s: default_queue_expiry(),
            own_name: String::new(),
            ensure_console_logging: true,
            killfeed_tab: false,
            ignore_tab: false,
            ignore_list: String::new(),
            player_aliases: BTreeMap::new(),
            alias_join_announce: true,
            dedupe_window_ms: default_dedupe(),
            echo_suppress_window_ms: default_echo_window(),
            history_max: default_history_max(),
            debug_log: false,
            window_w: None,
            window_h: None,
        }
    }
}

/// Effective connection parameters, password decrypted in memory only.
#[derive(Debug, Clone)]
pub struct Connection {
    pub host: String,
    pub port: u16,
    pub password: String,
    pub password_saved: bool,
}

impl Connection {
    /// A listen address is not a connectable one: `0.0.0.0` / `::` / `*` / `localhost` all mean
    /// this machine, and connect() on the wildcard fails with WSAEADDRNOTAVAIL on Windows.
    pub fn connect_host(&self) -> &str {
        match self.host.trim() {
            "" | "0.0.0.0" | "*" | "::" | "[::]" | "localhost" => "127.0.0.1",
            other => other,
        }
    }

    pub fn addr(&self) -> String {
        format!("{}:{}", self.connect_host(), self.port)
    }

    pub fn has_password(&self) -> bool {
        !self.password.is_empty()
    }
}

pub fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join("AppData/Roaming"));
    let dir = base.join(APP_DIR_NAME);
    if !dir.exists() {
        // One-time migration from the previous app name: keep settings, the DPAPI-encrypted
        // RCON password / API keys / encryption key, the names cache and the history file.
        let old = base.join(LEGACY_APP_DIR_NAME);
        if old.is_dir() && std::fs::rename(&old, &dir).is_err() {
            let _ = copy_dir(&old, &dir);
        }
    }
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Recursively copies a directory tree (fallback for the rename migration when the old folder
/// is partly locked, e.g. an old app version is still running).
fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let dest = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &dest)?;
        } else {
            std::fs::copy(entry.path(), dest)?;
        }
    }
    Ok(())
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}
pub fn history_path() -> PathBuf {
    data_dir().join("history.jsonl")
}
pub fn cache_path() -> PathBuf {
    data_dir().join("cache.json")
}
pub fn log_path() -> PathBuf {
    data_dir().join("app.log")
}

impl AppConfig {
    /// Loads the configuration. On first launch it auto-detects the TF2 installation and the
    /// console.log path; the RCON address/port/password are entered in Connection Settings.
    pub fn load() -> Self {
        let existing = std::fs::read_to_string(config_path()).ok();
        let mut cfg: AppConfig = match existing {
            Some(text) => serde_json::from_str(&text).unwrap_or_default(),
            None => {
                let mut fresh = AppConfig::default();
                if let Some(dir) = detect_tf2_dir() {
                    fresh.tf2_dir = dir.to_string_lossy().to_string();
                }
                if fresh.console_log.is_empty() && !fresh.tf2_dir.is_empty() {
                    fresh.console_log = PathBuf::from(&fresh.tf2_dir)
                        .join("tf")
                        .join("console.log")
                        .to_string_lossy()
                        .to_string();
                }
                fresh
            }
        };
        if cfg.console_log.trim().is_empty() && !cfg.tf2_dir.trim().is_empty() {
            cfg.console_log = PathBuf::from(cfg.tf2_dir.trim())
                .join("tf")
                .join("console.log")
                .to_string_lossy()
                .to_string();
        }
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(config_path(), json).map_err(|e| format!("Could not write config: {e}"))
    }

    pub fn set_rcon_password(&mut self, password: &str) -> Result<(), String> {
        self.rcon_password_dpapi = if password.is_empty() {
            None
        } else {
            Some(dpapi::encrypt_hex(password)?)
        };
        Ok(())
    }

    pub fn set_deepl_key(&mut self, key: &str) -> Result<(), String> {
        self.deepl_key_dpapi = if key.is_empty() { None } else { Some(dpapi::encrypt_hex(key)?) };
        Ok(())
    }

    pub fn set_libretranslate_key(&mut self, key: &str) -> Result<(), String> {
        self.libretranslate_key_dpapi =
            if key.is_empty() { None } else { Some(dpapi::encrypt_hex(key)?) };
        Ok(())
    }

    pub fn set_encryption_key(&mut self, key: &str) -> Result<(), String> {
        let k = key.trim();
        self.encryption_key_dpapi = if k.is_empty() { None } else { Some(dpapi::encrypt_hex(k)?) };
        Ok(())
    }

    /// Decrypted shared encryption key (empty when none is set).
    pub fn encryption_key(&self) -> String {
        self.encryption_key_dpapi
            .as_deref()
            .and_then(|h| dpapi::decrypt_hex(h).ok())
            .unwrap_or_default()
    }

    pub fn connection(&self) -> Connection {
        let mut password = String::new();
        let mut saved = false;
        if let Some(enc) = self.rcon_password_dpapi.as_deref().filter(|s| !s.is_empty()) {
            if let Ok(p) = dpapi::decrypt_hex(enc) {
                saved = !p.is_empty();
                password = p;
            }
        }
        Connection {
            host: if self.rcon_host.trim().is_empty() { default_host() } else { self.rcon_host.clone() },
            port: if self.rcon_port == 0 { default_port() } else { self.rcon_port },
            password,
            password_saved: saved,
        }
    }

    pub fn deepl_key(&self) -> String {
        self.deepl_key_dpapi
            .as_deref()
            .and_then(|h| dpapi::decrypt_hex(h).ok())
            .unwrap_or_default()
    }

    pub fn libretranslate_key(&self) -> String {
        self.libretranslate_key_dpapi
            .as_deref()
            .and_then(|h| dpapi::decrypt_hex(h).ok())
            .unwrap_or_default()
    }

    pub fn console_log_path(&self) -> PathBuf {
        if !self.console_log.trim().is_empty() {
            PathBuf::from(self.console_log.trim())
        } else {
            PathBuf::from(self.tf2_dir.trim()).join("tf").join("console.log")
        }
    }

    /// Character and byte budgets after the user's safety margin.
    pub fn segment_config(&self) -> SegmentConfig {
        let margin = self.safety_margin.min(32);
        SegmentConfig {
            max_chars: self.max_chars.saturating_sub(margin).max(16),
            max_bytes: self.max_bytes.saturating_sub(margin).max(16),
            numbering: self.numbering,
            arabic_fix: self.arabic_fix,
        }
    }

    pub fn relay_channel(&self) -> Option<crate::chat::Channel> {
        crate::chat::Channel::from_str(&self.relay_channel)
    }

    pub fn out_channel(&self) -> crate::chat::Channel {
        crate::chat::Channel::from_str(&self.out_channel).unwrap_or(crate::chat::Channel::Public)
    }

    /// True when a detected language should be translated.
    pub fn language_allowed(&self, code: &str) -> bool {
        let c = crate::lang::normalize_code(code);
        if self.ignored_languages.iter().any(|x| crate::lang::normalize_code(x) == c) {
            return false;
        }
        if self.enabled_languages.is_empty() {
            return true;
        }
        self.enabled_languages.iter().any(|x| crate::lang::normalize_code(x) == c)
    }

    /// Provider ids in the order they will be tried: the selected provider first, then the
    /// free Google endpoint as a fallback.
    pub fn provider_chain(&self) -> Vec<String> {
        let primary = self.provider_primary.trim().to_ascii_lowercase();
        let primary = if PROVIDER_IDS.contains(&primary.as_str()) { primary } else { "google".to_string() };
        let mut chain = vec![primary.clone()];
        if self.provider_fallback && primary != "google" {
            chain.push("google".to_string());
        }
        chain
    }
}

/// The providers offered in the UI dropdown.
pub const PROVIDER_IDS: &[&str] = &["google", "deepl", "libretranslate"];

pub fn provider_label(id: &str) -> &'static str {
    match id {
        "google" => "Google Translate (free)",
        "libretranslate" => "LibreTranslate",
        "deepl" => "DeepL",
        _ => "Google Translate (free)",
    }
}

/// Looks for the Team Fortress 2 installation in the usual Steam locations without touching
/// the registry or launching anything.
pub fn detect_tf2_dir() -> Option<PathBuf> {
    let rel = Path::new("steamapps").join("common").join("Team Fortress 2");
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        candidates.push(PathBuf::from(&pf86).join("Steam").join(&rel));
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        candidates.push(PathBuf::from(&pf).join("Steam").join(&rel));
    }
    for letter in b'A'..=b'Z' {
        let drive = format!("{}:\\", letter as char);
        candidates.push(PathBuf::from(&drive).join("Steam").join(&rel));
        candidates.push(PathBuf::from(&drive).join("SteamLibrary").join(&rel));
        candidates.push(PathBuf::from(&drive).join("Program Files (x86)").join("Steam").join(&rel));
        candidates.push(PathBuf::from(&drive).join("Games").join("Steam").join(&rel));
    }
    for dir in candidates {
        if dir.join("tf_win64.exe").exists() || dir.join("hl2.exe").exists() {
            return Some(dir);
        }
    }
    None
}

/// Windows Data Protection API wrapper (no extra crate): secrets are encrypted for the
/// current Windows user, so a copied config file cannot reveal them.
pub mod dpapi {
    use std::ffi::c_void;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            data_in: *const DataBlob,
            description: *const u16,
            entropy: *const DataBlob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
        fn CryptUnprotectData(
            data_in: *const DataBlob,
            description: *mut *mut u16,
            entropy: *const DataBlob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(ptr: *mut c_void) -> *mut c_void;
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    fn to_hex(bytes: &[u8]) -> String {
        let mut s = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }

    fn from_hex(text: &str) -> Result<Vec<u8>, String> {
        if text.len() % 2 != 0 {
            return Err("odd hex length".to_string());
        }
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|e| e.to_string()))
            .collect()
    }

    pub fn encrypt_hex(plain: &str) -> Result<String, String> {
        let mut input = plain.as_bytes().to_vec();
        let blob_in = DataBlob { cb_data: input.len() as u32, pb_data: input.as_mut_ptr() };
        let mut blob_out = DataBlob { cb_data: 0, pb_data: std::ptr::null_mut() };
        let ok = unsafe {
            CryptProtectData(
                &blob_in,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut blob_out,
            )
        };
        if ok == 0 || blob_out.pb_data.is_null() {
            return Err("CryptProtectData failed".to_string());
        }
        let bytes = unsafe { std::slice::from_raw_parts(blob_out.pb_data, blob_out.cb_data as usize) };
        let hex = to_hex(bytes);
        unsafe {
            LocalFree(blob_out.pb_data as *mut c_void);
        }
        Ok(hex)
    }

    pub fn decrypt_hex(hex: &str) -> Result<String, String> {
        let mut data = from_hex(hex)?;
        let blob_in = DataBlob { cb_data: data.len() as u32, pb_data: data.as_mut_ptr() };
        let mut blob_out = DataBlob { cb_data: 0, pb_data: std::ptr::null_mut() };
        let ok = unsafe {
            CryptUnprotectData(
                &blob_in,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut blob_out,
            )
        };
        if ok == 0 || blob_out.pb_data.is_null() {
            return Err("CryptUnprotectData failed".to_string());
        }
        let bytes = unsafe { std::slice::from_raw_parts(blob_out.pb_data, blob_out.cb_data as usize) };
        let out = String::from_utf8_lossy(bytes).to_string();
        unsafe {
            LocalFree(blob_out.pb_data as *mut c_void);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip() {
        let secret = "very secret 123 !";
        let enc = dpapi::encrypt_hex(secret).expect("dpapi encrypt");
        assert_ne!(enc, secret);
        assert_eq!(dpapi::decrypt_hex(&enc).unwrap(), secret);
    }

    #[test]
    fn secrets_are_never_plaintext_in_config() {
        let mut cfg = AppConfig::default();
        cfg.set_rcon_password("hunter2").unwrap();
        cfg.set_deepl_key("deepl-key-xyz").unwrap();
        cfg.set_libretranslate_key("lt-key-abc").unwrap();
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(!json.contains("hunter2"), "rcon password leaked");
        assert!(!json.contains("deepl-key-xyz"), "deepl key leaked");
        assert!(!json.contains("lt-key-abc"), "libretranslate key leaked");
        assert_eq!(cfg.connection().password, "hunter2");
        assert_eq!(cfg.deepl_key(), "deepl-key-xyz");
        assert_eq!(cfg.libretranslate_key(), "lt-key-abc");
    }

    #[test]
    fn default_host_is_wildcard_and_connectable() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.rcon_host, "0.0.0.0");
        assert_eq!(cfg.connection().addr(), "127.0.0.1:27015");
    }

    #[test]
    fn wildcard_hosts_translate_to_loopback() {
        for host in ["0.0.0.0", "", "::", "localhost", "*"] {
            let mut cfg = AppConfig::default();
            cfg.rcon_host = host.to_string();
            assert_eq!(cfg.connection().addr(), "127.0.0.1:27015", "host {host:?}");
        }
        let mut cfg = AppConfig::default();
        cfg.rcon_host = "192.168.1.50".to_string();
        assert_eq!(cfg.connection().addr(), "192.168.1.50:27015");
    }

    #[test]
    fn provider_chain_follows_settings() {
        let mut cfg = AppConfig::default();
        cfg.provider_primary = "google".into();
        assert_eq!(cfg.provider_chain(), vec!["google".to_string()]);
        cfg.provider_primary = "deepl".into();
        assert_eq!(cfg.provider_chain(), vec!["deepl".to_string(), "google".to_string()]);
        cfg.provider_primary = "libretranslate".into();
        assert_eq!(cfg.provider_chain()[0], "libretranslate");
        assert_eq!(cfg.provider_chain()[1], "google");
        cfg.provider_fallback = false;
        assert_eq!(cfg.provider_chain(), vec!["libretranslate".to_string()]);
        cfg.provider_fallback = true;
        cfg.provider_primary = "bogus".into();
        assert_eq!(cfg.provider_chain(), vec!["google".to_string()]);
    }

    #[test]
    fn language_filters() {
        let mut cfg = AppConfig::default();
        assert!(cfg.language_allowed("ru"));
        cfg.ignored_languages = vec!["ru".into()];
        assert!(!cfg.language_allowed("ru"));
        assert!(cfg.language_allowed("fr"));
        cfg.enabled_languages = vec!["fr".into(), "de".into()];
        assert!(cfg.language_allowed("fr"));
        assert!(!cfg.language_allowed("es"));
    }

    #[test]
    fn segment_config_applies_margin() {
        let cfg = AppConfig::default();
        let sc = cfg.segment_config();
        assert_eq!(sc.max_chars, 123);
        assert_eq!(sc.max_bytes, 123);
        assert!(sc.numbering);
    }
}