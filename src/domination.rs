//! Domination / revenge reconstructed from the TF2 killfeed.
//!
//! TF2 does not print its `player_domination` event (or the `m_bPlayerDominated` /
//! `m_iDominations` netprops) to the console, and every command that would dump game events
//! or entities is cheat-locked on Casual (`sv_cheats 0`). The client's killfeed, however,
//! logs **every** kill on the server (`Killer killed Victim with weapon. (crit)`), and the
//! rule the game applies is public in the server source:
//!
//! * `CTFGameRules::CalcDominationAndRevenge` (tf_gamerules.cpp): a kill counts
//!   `iKillsUnanswered = statsVictim->iNumKilledByUnanswered[attacker] + 1`; when that reaches
//!   `TF_KILLS_DOMINATION` (4) the attacker starts dominating the victim
//!   (`SetPlayerDominated`, `player_domination` event). If the dead player was dominating the
//!   killer, the killer earns **revenge** and the domination is removed.
//! * `CTFGameStats::TrackKillStats` (tf_gamestats.cpp): on killer -> victim, the victim's
//!   unanswered counter for the killer increments and the killer's counter for the victim is
//!   reset to 0 (the killer just answered). `RemoveNemesisRelationships` clears relations on
//!   team change / disconnect / score reset.
//!
//! `DomTracker` mirrors exactly that state machine, keyed by player names as they appear in
//! the killfeed.

use std::collections::{HashMap, HashSet};

/// Domination / revenge events produced by the killfeed tracker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomEvent {
    Domination { dominator: String, victim: String, total: u32 },
    Revenge { avenger: String, former_dominator: String },
}

#[derive(Debug, Default)]
pub struct DomTracker {
    /// (killer, victim) -> unanswered kills by killer on victim since the victim last killed
    /// the killer. Capped to keep it small.
    counts: HashMap<(String, String), u8>,
    /// (dominator, victim) pairs currently dominating.
    dominated: HashSet<(String, String)>,
}

impl DomTracker {
    /// True when `dominator` is currently dominating `victim` (used for the live killfeed's
    /// provisional DOMINATION badge; the demo's death_flags are the authoritative source).
    pub fn is_dominating(&self, dominator: &str, victim: &str) -> bool {
        self.dominated.contains(&(dominator.trim().to_string(), victim.trim().to_string()))
    }

    /// One assist on `victim`. TF2 counts assists exactly like kills in `TrackKillStats`
    /// (`CTFGameStats::Event_AssistKill` calls `TrackKillStats(pAssister, pVictim)`): the
    /// assister's unanswered counter on the victim goes up by 1 and the victim's counter on the
    /// assister resets to 0. At 4 the assister starts dominating the victim (ASSIST DOM).
    pub fn on_assist(&mut self, assister: &str, victim: &str) -> Option<DomEvent> {
        let (a, v) = (assister.trim(), victim.trim());
        if a.is_empty() || v.is_empty() || a.eq_ignore_ascii_case(v) {
            return None;
        }
        let key = (a.to_string(), v.to_string());
        let rev = (v.to_string(), a.to_string());
        let n = self.counts.get(&key).copied().unwrap_or(0).saturating_add(1);
        let event = if n == 4 && !self.dominated.contains(&key) {
            self.dominated.insert(key.clone());
            let total = self.dominated.iter().filter(|(d, _)| d == a).count() as u32;
            Some(DomEvent::Domination { dominator: a.to_string(), victim: v.to_string(), total })
        } else if self.dominated.contains(&rev) {
            // Assisting a kill on the player who was dominating the assister -> assist revenge.
            self.dominated.remove(&rev);
            Some(DomEvent::Revenge { avenger: a.to_string(), former_dominator: v.to_string() })
        } else {
            None
        };
        self.counts.insert(key, n.min(12));
        self.counts.insert(rev, 0);
        event
    }

    /// Corrects the tracked domination relations with the exact `player_death` death_flags
    /// learned from the demo: TF_DEATH_DOMINATION 0x1, ASSISTER_DOMINATION 0x2, REVENGE 0x4,
    /// ASSISTER_REVENGE 0x8.
    pub fn apply_exact_flags(
        &mut self,
        killer: &str,
        victim: &str,
        assister: Option<&str>,
        flags: u16,
    ) {
        let k = killer.trim();
        let v = victim.trim();
        if k.is_empty() || v.is_empty() || k.eq_ignore_ascii_case(v) {
            return;
        }
        let a = assister.map(str::trim).filter(|a| !a.is_empty());
        use crate::livefeed::{
            FLAG_ASSISTER_DOMINATION, FLAG_ASSISTER_REVENGE, FLAG_DOMINATION, FLAG_REVENGE,
        };
        if flags & FLAG_DOMINATION != 0 {
            self.dominated.insert((k.to_string(), v.to_string()));
        }
        if flags & FLAG_ASSISTER_DOMINATION != 0 {
            if let Some(a) = a {
                if !a.eq_ignore_ascii_case(v) {
                    self.dominated.insert((a.to_string(), v.to_string()));
                }
            }
        }
        if flags & FLAG_REVENGE != 0 {
            self.dominated.remove(&(v.to_string(), k.to_string()));
        }
        if flags & FLAG_ASSISTER_REVENGE != 0 {
            if let Some(a) = a {
                self.dominated.remove(&(v.to_string(), a.to_string()));
            }
        }
    }

    /// Records one killfeed kill (never call for team kills, suicides or "world" deaths).
    pub fn on_kill(&mut self, killer: &str, victim: &str) -> Option<DomEvent> {
        let (k, v) = (killer.trim(), victim.trim());
        if k.is_empty() || v.is_empty() || k.eq_ignore_ascii_case(v) {
            return None;
        }
        let key = (k.to_string(), v.to_string());
        let rev = (v.to_string(), k.to_string());
        let n = self.counts.get(&key).copied().unwrap_or(0).saturating_add(1);
        let event = if n == 4 && !self.dominated.contains(&key) {
            self.dominated.insert(key.clone());
            let total = self.dominated.iter().filter(|(d, _)| d == k).count() as u32;
            Some(DomEvent::Domination { dominator: k.to_string(), victim: v.to_string(), total })
        } else if self.dominated.contains(&rev) {
            // The killer was being dominated by the victim -> revenge, domination ends.
            self.dominated.remove(&rev);
            Some(DomEvent::Revenge { avenger: k.to_string(), former_dominator: v.to_string() })
        } else {
            None
        };
        self.counts.insert(key, n.min(12));
        self.counts.insert(rev, 0);
        event
    }

    /// A player left / changed team: TF2's RemoveNemesisRelationships clears every relation
    /// between that player and everyone else.
    pub fn on_leave(&mut self, player: &str) {
        let p = player.trim();
        self.counts.retain(|(a, b), _| a != p && b != p);
        self.dominated.retain(|(a, b)| a != p && b != p);
    }

    /// Everyone this player currently dominates.
    pub fn dominates(&self, dominator: &str) -> Vec<String> {
        let d = dominator.trim();
        let mut out: Vec<String> = self.dominated.iter().filter(|(a, _)| a == d).map(|(_, b)| b.clone()).collect();
        out.sort();
        out
    }

    /// Everyone currently dominating this player.
    pub fn dominated_by(&self, victim: &str) -> Vec<String> {
        let v = victim.trim();
        let mut out: Vec<String> = self.dominated.iter().filter(|(_, b)| b == v).map(|(a, _)| a.clone()).collect();
        out.sort();
        out
    }

    pub fn total_dominations(&self, dominator: &str) -> u32 {
        let d = dominator.trim();
        self.dominated.iter().filter(|(a, _)| a == d).count() as u32
    }

    pub fn reset(&mut self) {
        self.counts.clear();
        self.dominated.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domination_after_four_unanswered_kills_and_revenge_resets() {
        let mut d = DomTracker::default();
        assert!(d.on_kill("A", "B").is_none());
        assert!(d.on_kill("A", "B").is_none());
        assert!(d.on_kill("A", "B").is_none());
        let ev = d.on_kill("A", "B");
        assert_eq!(
            ev,
            Some(DomEvent::Domination { dominator: "A".into(), victim: "B".into(), total: 1 })
        );
        assert_eq!(d.dominates("A"), vec!["B".to_string()]);
        assert_eq!(d.dominated_by("B"), vec!["A".to_string()]);
        // Further kills on someone already dominated change nothing.
        assert!(d.on_kill("A", "B").is_none());
        // Revenge: the dominated player kills the dominator.
        assert_eq!(
            d.on_kill("B", "A"),
            Some(DomEvent::Revenge { avenger: "B".into(), former_dominator: "A".into() })
        );
        assert!(d.dominates("A").is_empty());
        // After revenge the old dominator needs 4 new unanswered kills again.
        assert!(d.on_kill("A", "B").is_none());
        assert!(d.on_kill("A", "B").is_none());
        assert!(d.on_kill("A", "B").is_none());
        assert!(matches!(d.on_kill("A", "B"), Some(DomEvent::Domination { .. })));
    }

    #[test]
    fn killer_dying_to_others_does_not_reset_the_count() {
        let mut d = DomTracker::default();
        for _ in 0..3 {
            assert!(d.on_kill("A", "B").is_none());
        }
        // C kills A: unrelated pair B->A resets, but A's count on B stays.
        assert!(d.on_kill("C", "A").is_none());
        assert!(matches!(d.on_kill("A", "B"), Some(DomEvent::Domination { .. })));
        // B killing someone else also does not answer A's kills on B.
        let mut d2 = DomTracker::default();
        for _ in 0..3 {
            assert!(d2.on_kill("A", "B").is_none());
        }
        assert!(d2.on_kill("B", "C").is_none());
        assert!(matches!(d2.on_kill("A", "B"), Some(DomEvent::Domination { .. })));
    }

    #[test]
    fn domination_totals_and_leave() {
        let mut d = DomTracker::default();
        for _ in 0..4 {
            d.on_kill("A", "B");
            d.on_kill("A", "C");
        }
        assert_eq!(d.total_dominations("A"), 2);
        assert_eq!(d.dominates("A"), vec!["B".to_string(), "C".to_string()]);
        d.on_leave("B");
        assert_eq!(d.dominates("A"), vec!["C".to_string()]);
        assert_eq!(d.total_dominations("A"), 1);
        d.on_leave("A");
        assert!(d.dominated_by("C").is_empty());
        d.reset();
        assert!(d.dominates("A").is_empty());
    }

    #[test]
    fn assists_count_toward_domination_and_death_resets_progress() {
        let mut d = DomTracker::default();
        // Two assists on B + two kills in the 4th event at 4 -> domination (2 assist + 2 kills).
        assert!(d.on_assist("A", "B").is_none());
        assert!(d.on_assist("A", "B").is_none());
        assert!(d.on_kill("A", "B").is_none());
        let ev = d.on_kill("A", "B");
        assert!(matches!(ev, Some(DomEvent::Domination { .. })));
        assert!(d.is_dominating("A", "B"));

        // B killing A resets A's assist/kill progress on B to 0.
        let mut d2 = DomTracker::default();
        assert!(d2.on_assist("A", "B").is_none());
        assert!(d2.on_assist("A", "B").is_none());
        assert!(d2.on_kill("B", "A").is_none()); // B answers -> A's counter on B resets
        for _ in 0..3 {
            assert!(d2.on_kill("A", "B").is_none());
        }
        assert!(matches!(d2.on_kill("A", "B"), Some(DomEvent::Domination { .. })));
    }

    #[test]
    fn assist_revenge_and_exact_flags() {
        let mut d = DomTracker::default();
        for _ in 0..4 {
            d.on_kill("B", "A");
        }
        assert!(d.is_dominating("B", "A"));
        // A assists the kill on B -> assist revenge, domination ends.
        assert_eq!(
            d.on_assist("A", "B"),
            Some(DomEvent::Revenge { avenger: "A".into(), former_dominator: "B".into() })
        );
        assert!(!d.is_dominating("B", "A"));

        // Exact flags from the demo set/clear relations directly.
        d.apply_exact_flags("A", "B", None, 0x1);
        assert!(d.is_dominating("A", "B"));
        d.apply_exact_flags("A", "B", Some("C"), 0x2);
        assert!(d.is_dominating("C", "B"));
        d.apply_exact_flags("B", "A", None, 0x4);
        assert!(!d.is_dominating("A", "B"));
    }

    #[test]
    fn teamkill_like_pairs_are_ignored_by_caller_but_self_kill_never_counts() {
        let mut d = DomTracker::default();
        for _ in 0..5 {
            assert!(d.on_kill("A", "A").is_none());
        }
        assert!(d.dominates("A").is_empty());
    }
}
