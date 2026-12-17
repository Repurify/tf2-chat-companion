//! Message history: append-only JSONL on disk, folded by id in memory.
//!
//! Every entry keeps the complete original message, the complete translation, the segments
//! that were queued/sent, the detected language, provider and delivery status, so the
//! History page can show everything together even for multi-part deliveries.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HistoryEntry {
    pub id: u64,
    /// Local time, RFC 3339 (`2026-12-17T12:40:01+00:00`).
    pub ts: String,
    /// "in" (incoming chat) or "out" (typed command).
    pub direction: String,
    pub player: String,
    /// public / team / party (source channel for incoming, destination for outgoing).
    pub channel: String,
    pub original: String,
    pub translated: Option<String>,
    pub src_lang: Option<String>,
    pub tgt_lang: String,
    /// translating | translated | english | skipped | ignored | queued | sending | sent |
    /// failed | morse | decoded | expired
    pub status: String,
    pub provider: Option<String>,
    pub segments: Vec<String>,
    pub relay_channel: Option<String>,
    pub detail: Option<String>,
    pub confidence: Option<f32>,
}

impl HistoryEntry {
    pub fn is_pending(&self) -> bool {
        matches!(self.status.as_str(), "translating" | "queued" | "sending")
    }

    pub fn is_failed(&self) -> bool {
        self.status == "failed" || self.status == "expired"
    }

    /// Full text of every segment after the last marker, used by tests/debug views.
    pub fn segments_count(&self) -> usize {
        self.segments.len()
    }
}

pub struct HistoryStore {
    path: PathBuf,
    entries: Vec<HistoryEntry>,
    index: HashMap<u64, usize>,
    max_entries: usize,
}

impl HistoryStore {
    pub fn load(path: &Path, max_entries: usize) -> Self {
        let mut store = Self {
            path: path.to_path_buf(),
            entries: Vec::new(),
            index: HashMap::new(),
            max_entries: max_entries.max(50),
        };
        if let Ok(text) = std::fs::read_to_string(path) {
            for line in text.lines() {
                if line.trim().is_empty() {
                    continue;
                }
                if let Ok(entry) = serde_json::from_str::<HistoryEntry>(line) {
                    store.index_only(entry);
                }
            }
        }
        // Keep the newest `max_entries` records.
        if store.entries.len() > store.max_entries {
            let start = store.entries.len() - store.max_entries;
            store.entries.drain(0..start);
            store.reindex();
        }
        store
    }

    fn index_only(&mut self, entry: HistoryEntry) {
        if let Some(&pos) = self.index.get(&entry.id) {
            self.entries[pos] = entry;
        } else {
            self.index.insert(entry.id, self.entries.len());
            self.entries.push(entry);
        }
    }

    fn reindex(&mut self) {
        self.index.clear();
        for (i, e) in self.entries.iter().enumerate() {
            self.index.insert(e.id, i);
        }
    }

    /// Inserts or updates an entry and appends the full record to the JSONL file.
    pub fn upsert(&mut self, entry: HistoryEntry) {
        self.index_only(entry.clone());
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&self.path) {
            use std::io::Write;
            if let Ok(line) = serde_json::to_string(&entry) {
                let _ = writeln!(file, "{line}");
            }
        }
    }

    /// Removes every entry from memory and truncates the JSONL file on disk.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.index.clear();
        let _ = std::fs::write(&self.path, "");
    }

    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    pub fn get(&self, id: u64) -> Option<&HistoryEntry> {
        self.index.get(&id).and_then(|&i| self.entries.get(i))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Rewrites the file with only the retained entries (compaction after trimming).
    pub fn compact(&mut self) {
        let start = self.entries.len().saturating_sub(self.max_entries);
        if start == 0 {
            return;
        }
        self.entries.drain(0..start);
        self.reindex();
        let mut out = String::new();
        for e in &self.entries {
            if let Ok(line) = serde_json::to_string(e) {
                out.push_str(&line);
                out.push('\n');
            }
        }
        let _ = std::fs::write(&self.path, out);
    }
}

pub fn now_ts() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

pub fn short_time(ts: &str) -> String {
    // "2026-12-17T12:40:01+00:00" -> "12:40:01"
    ts.get(11..19).unwrap_or(ts).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u64, status: &str) -> HistoryEntry {
        HistoryEntry {
            id,
            ts: now_ts(),
            direction: "in".into(),
            player: "Player".into(),
            channel: "public".into(),
            original: "Привет".into(),
            translated: Some("Hi".into()),
            src_lang: Some("ru".into()),
            tgt_lang: "en".into(),
            status: status.into(),
            provider: Some("google".into()),
            segments: vec![],
            relay_channel: None,
            detail: None,
            confidence: None,
        }
    }

    #[test]
    fn upsert_updates_in_place_and_persists() {
        let dir = std::env::temp_dir().join("tf2ct-history-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path: PathBuf = dir.join("history.jsonl");
        let mut store = HistoryStore::load(&path, 100);
        assert!(store.is_empty());
        store.upsert(entry(1, "translating"));
        store.upsert(entry(2, "translating"));
        store.upsert(entry(1, "sent"));
        assert_eq!(store.len(), 2);
        assert_eq!(store.get(1).unwrap().status, "sent");
        // reload keeps the final state
        let again = HistoryStore::load(&path, 100);
        assert_eq!(again.len(), 2);
        assert_eq!(again.get(1).unwrap().status, "sent");
        assert_eq!(again.get(2).unwrap().status, "translating");
    }

    #[test]
    fn trims_to_max_entries() {
        let dir = std::env::temp_dir().join("tf2ct-history-trim");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("history.jsonl");
        let mut store = HistoryStore::load(&path, 50);
        for i in 1..=80 {
            store.upsert(entry(i, "sent"));
        }
        assert_eq!(store.len(), 80);
        store.compact();
        assert_eq!(store.len(), 50);
        assert!(store.get(1).is_none());
        assert!(store.get(30).is_none());
        assert!(store.get(31).is_some());
        assert!(store.get(80).is_some());
    }

    #[test]
    fn clear_empty_and_truncates_file() {
        let dir = std::env::temp_dir().join(format!("tf2ct-hist-clear-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("history.jsonl");
        let mut store = HistoryStore::load(&path, 100);
        store.upsert(HistoryEntry {
            id: 1,
            ts: now_ts(),
            direction: "in".into(),
            player: "A".into(),
            channel: "public".into(),
            original: "hi".into(),
            translated: None,
            src_lang: None,
            tgt_lang: "en".into(),
            status: "translating".into(),
            provider: None,
            segments: vec![],
            relay_channel: None,
            detail: None,
            confidence: None,
        });
        assert_eq!(store.len(), 1);
        store.clear();
        assert!(store.is_empty());
        let reloaded = HistoryStore::load(&path, 100);
        assert!(reloaded.is_empty());
    }
}
