//! SteamID → known names book for `/aliases`.
//!
//! Names are observed from RCON `status` replies, Steam profile lookups and the live demo's
//! `userinfo` string table (the demo parser exposes the SteamID of every player slot). The
//! book is persisted to `aliases.json` in the app data directory so a player who renamed
//! between matches is still recognised as an alias.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::config;
use crate::livefeed::clean_name;

const STEAM64_BASE: u64 = 76_561_197_960_265_728;
const MAX_NAMES_PER_ID: usize = 8;

/// Canonical SteamID3 (`U:1:<accountid>`) from `U:1:…`, SteamID64 (`7656119…`) or
/// `STEAM_0:Y:Z` / `STEAM_1:Y:Z`. Returns `None` for anything else (plain player names etc.).
pub fn canonical_steam_id(raw: &str) -> Option<String> {
    let s = raw.trim().trim_start_matches('[').trim_end_matches(']').trim();
    if s.is_empty() {
        return None;
    }
    let low = s.to_ascii_lowercase();
    if let Some(rest) = low.strip_prefix("u:1:") {
        if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let acct: u64 = rest.parse().ok()?;
        return Some(format!("U:1:{acct}"));
    }
    for prefix in ["steam_0:", "steam_1:"] {
        if let Some(rest) = low.strip_prefix(prefix) {
            let (y, z) = rest.split_once(':')?;
            if y.len() != 1 || !y.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            if z.is_empty() || !z.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let y: u64 = y.parse().ok()?;
            let z: u64 = z.parse().ok()?;
            if y > 1 {
                return None;
            }
            let acct = z.checked_mul(2)?.checked_add(y)?;
            return Some(format!("U:1:{acct}"));
        }
    }
    if s.len() == 17 && s.chars().all(|c| c.is_ascii_digit()) {
        let id: u64 = s.parse().ok()?;
        let acct = id.checked_sub(STEAM64_BASE)?;
        return Some(format!("U:1:{acct}"));
    }
    None
}

/// Names the demo's malformed-UTF-8 placeholders or obvious junk; never shown or stored.
pub(crate) fn usable_alias_name(name: &str) -> bool {
    let n = clean_name(name);
    let t = n.trim();
    if t.is_empty() || t.contains('\u{FFFD}') {
        return false;
    }
    let low = t.to_ascii_lowercase();
    if low.contains("malformed utf8") || low.starts_with("--") {
        return false;
    }
    !matches!(low.as_str(), "unnamed" | "player" | "unknown" | "disconnected" | "(null)")
}

fn same_alias_name(a: &str, b: &str) -> bool {
    let na: String = clean_name(a).chars().filter(|c| !c.is_whitespace()).flat_map(|c| c.to_lowercase()).collect();
    let nb: String = clean_name(b).chars().filter(|c| !c.is_whitespace()).flat_map(|c| c.to_lowercase()).collect();
    !na.is_empty() && na == nb
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AliasBook {
    /// SteamID3 → names in observation order; the last entry is the current name.
    #[serde(default)]
    map: HashMap<String, Vec<String>>,
}

impl AliasBook {
    fn path() -> std::path::PathBuf {
        config::data_dir().join("aliases.json")
    }

    /// Loads the persisted book and seeds it with the current `names.json` cache (migration
    /// for installs that predate the alias history). Does not write until the caller saves.
    pub fn load(seed: &HashMap<String, String>) -> Self {
        let map: HashMap<String, Vec<String>> = std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let mut book = AliasBook { map };
        for (sid, name) in seed {
            book.observe(sid, name);
        }
        // Drop names saved by older builds (malformed UTF-8 placeholders etc.) and entries
        // that end up empty after filtering.
        for list in book.map.values_mut() {
            list.retain(|n| usable_alias_name(n));
        }
        book.map.retain(|_, list| !list.is_empty());
        book
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_string(&self.map) {
            let _ = std::fs::write(Self::path(), json);
        }
    }

    /// Records a name for a SteamID. The newest observation becomes the current name; older
    /// distinct names stay as aliases. Returns true when the book changed.
    pub fn observe(&mut self, id: &str, name: &str) -> bool {
        let Some(key) = canonical_steam_id(id) else {
            return false;
        };
        let name = clean_name(name);
        let name = name.trim();
        if !usable_alias_name(name) {
            return false;
        }
        let list = self.map.entry(key).or_default();
        if let Some(pos) = list.iter().position(|n| same_alias_name(n, name)) {
            if pos + 1 == list.len() {
                return false;
            }
            let cur = list.remove(pos);
            list.push(cur);
            return true;
        }
        list.push(name.to_string());
        if list.len() > MAX_NAMES_PER_ID {
            let drop_n = list.len() - MAX_NAMES_PER_ID;
            list.drain(0..drop_n);
        }
        true
    }

    /// Every known name for the SteamID, oldest first (current name last).
    pub fn all_names(&self, id: &str) -> Vec<String> {
        let Some(key) = canonical_steam_id(id) else {
            return Vec::new();
        };
        self.map.get(&key).cloned().unwrap_or_default()
    }

    /// `(current_name, earlier_names)` when the SteamID has more than one known name.
    pub fn current_and_aliases(&self, id: &str) -> Option<(String, Vec<String>)> {
        let key = canonical_steam_id(id)?;
        let list = self.map.get(&key)?;
        if list.len() < 2 {
            return None;
        }
        let current = list.last()?.clone();
        let aliases = list[..list.len() - 1].to_vec();
        Some((current, aliases))
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.map.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalizes_steam_id_forms() {
        assert_eq!(canonical_steam_id("U:1:12345").as_deref(), Some("U:1:12345"));
        assert_eq!(canonical_steam_id("[U:1:12345]").as_deref(), Some("U:1:12345"));
        assert_eq!(canonical_steam_id("u:1:12345").as_deref(), Some("U:1:12345"));
        assert_eq!(
            canonical_steam_id("76561197960278073").as_deref(),
            Some("U:1:12345")
        );
        assert_eq!(canonical_steam_id("STEAM_0:1:6172").as_deref(), Some("U:1:12345"));
        assert_eq!(canonical_steam_id("STEAM_1:0:12345").as_deref(), Some("U:1:24690"));
        assert_eq!(canonical_steam_id("PlayerName"), None);
        assert_eq!(canonical_steam_id("7656119"), None);
        assert_eq!(canonical_steam_id("STEAM_0:2:123"), None);
    }

    #[test]
    fn tracks_renames_and_dedupes() {
        let mut b = AliasBook::default();
        assert!(b.observe("U:1:42", "OldName")); // first observation creates the entry
        assert!(!b.observe("U:1:42", "OldName")); // same current name = unchanged
        assert!(b.observe("U:1:42", "NewName"));
        assert_eq!(
            b.current_and_aliases("U:1:42"),
            Some(("NewName".to_string(), vec!["OldName".to_string()]))
        );
        // Renaming back moves the name to the end and keeps only two distinct names.
        assert!(b.observe("76561197960265770", "OldName")); // same account id 42
        assert_eq!(
            b.current_and_aliases("U:1:42"),
            Some(("OldName".to_string(), vec!["NewName".to_string()]))
        );
        assert_eq!(b.len(), 1);
    }

    #[test]
    fn single_name_has_no_alias_summary() {
        let mut b = AliasBook::default();
        b.observe("U:1:7", "Solo");
        assert_eq!(b.current_and_aliases("U:1:7"), None);
        assert_eq!(b.current_and_aliases("U:1:8"), None);
    }

    #[test]
    fn ignores_malformed_utf8_placeholders() {
        let mut b = AliasBook::default();
        assert!(!b.observe("U:1:5", "-- Malformed utf8 --"));
        assert!(!b.observe("U:1:5", ""));
        assert!(b.observe("U:1:5", "RealName"));
        assert_eq!(b.current_and_aliases("U:1:5"), None);
        assert_eq!(b.len(), 1);
    }

    #[test]
    fn caps_history_and_saves_recent_names() {
        let mut b = AliasBook::default();
        for i in 0..12 {
            b.observe("U:1:99", &format!("Name{i}"));
        }
        let (cur, aliases) = b.current_and_aliases("U:1:99").unwrap();
        assert_eq!(cur, "Name11");
        assert_eq!(aliases.len(), MAX_NAMES_PER_ID - 1);
        assert!(aliases.contains(&"Name4".to_string()));
        assert!(!aliases.contains(&"Name0".to_string()));
    }
}
