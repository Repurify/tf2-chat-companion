//! `/faces` — face + action word chat lines (Hermes-CLI-style kaomoji), used instead of
//! trash-talk sentences after own kills / dominations / revenges / kill bursts.
//!
//! Every line is exactly `"<kaomoji face> <action word>"` — no victim name, no sentence.
//! Faces are plain UTF-8 kaomoji; the words are short past-tense action labels. The pools
//! are much larger than Hermes' 15 spinner faces so the chat doesn't repeat quickly.

use crate::trashtalk::KillStyle;

type FaceLine = (&'static str, &'static str);

/// Normal kills: face + kill action word.
const KILL_FACES: &[FaceLine] = &[
    ("(⌐■_■)", "clapped"),
    ("(¬‿¬)", "deleted"),
    ("(ಠ_ಠ)", "rekt"),
    ("( ͡° ͜ʖ ͡°)", "outplayed"),
    ("(°ロ°)", "destroyed"),
    ("(◔_◔)", "folded"),
    ("(¬_¬)", "cooked"),
    ("(•_•)", "shredded"),
    ("(o_o)", "erased"),
    ("(O_O)", "bodied"),
    ("(-_-)", "dropped"),
    ("(T_T)", "melted"),
    ("(>_<)", "shifted"),
    ("(^_^)", "sent"),
    ("(⌐■_■)", "owned"),
    ("(¬‿¬)", "clipped"),
    ("(◕‿◕)", "dumpstered"),
    ("(¬_¬)", "humiliated"),
    ("(°_°)", "deleted"),
    ("(._.)", "smacked"),
    ("(o_O)", "cracked"),
    ("(O_o)", "smoked"),
    ("(>_>)", "ended"),
    ("(<_<)", "swept"),
    ("(¬‿¬)", "leveled"),
    ("(⌐■_■)", "bent"),
    ("(ಠ‿ಠ)", "taken"),
    ("(•‿•)", "tossed"),
    ("(￣▽￣)", "clobbered"),
    ("(≧◡≦)", "finished"),
    ("(◕ᴗ◕)", "zeroed"),
    ("(´･_･`)", "stacked"),
    ("( ˘⌣˘)♡", "patted"),
    ("(★ω★)", "flattened"),
    ("(¬ω¬)", "pwned"),
    ("(°▽°)", "bonked"),
    ("(ಠ_ಠ)", "gutted"),
    ("( ͡° ͜ʖ ͡°)", "outclassed"),
    ("(⌐■_■)", "styled on"),
    ("(¬_¬)", "wiped"),
    ("(o_O)", "launched"),
    ("(O_o)", "blasted"),
    ("(-_-)", "silenced"),
    ("(>_<)", "squashed"),
    ("(^_^)", "rocked"),
    ("(._.)", "punted"),
    ("(¬‿¬)", "buried"),
    ("(⌐■_■)", "dogged"),
    ("(ಠ_ಠ)", "denied"),
    ("(°ロ°)", "vaporized"),
    ("(◔_◔)", "underwhelmed"),
    ("(•_•)", "punted"),
    ("(o_o)", "yeeted"),
    ("(O_O)", "farmed"),
    ("(T_T)", "crushed"),
    ("(>_>)", "stomped"),
    ("(<_<)", "blitzed"),
    ("(¬ω¬)", "tricked"),
    ("(•‿•)", "popped"),
    ("(^_^)", "outfoxed"),
];

/// Headshot kills.
const HEADSHOT_FACES: &[FaceLine] = &[
    ("(⌐■_■)", "clicked"),
    ("(°_°)", "dinked"),
    ("(o_o)", "headshot"),
    ("(._.)", "one-tapped"),
    ("(¬_¬)", "sniped"),
    ("(ಠ_ಠ)", "domed"),
    ("(•_•)", "popped"),
    ("(°ロ°)", "deleted"),
    ("(¬‿¬)", "tapped"),
    ("(X_X)", "dropped"),
    ("(o_O)", "clicked"),
    ("(O_o)", "headshot"),
    ("(>_<)", "bonked"),
    ("(⌐■_■)", "crosshaired"),
    ("(ಠ_ಠ)", "precision"),
    ("(._.)", "dink"),
    ("(¬_¬)", "scoped"),
    ("(T_T)", "popped"),
];

/// Crit kills.
const CRIT_FACES: &[FaceLine] = &[
    ("(⌐■_■)", "crit"),
    ("(°ロ°)", "critted"),
    ("(o_O)", "crit"),
    ("(¬‿¬)", "lucky"),
    ("(◔_◔)", "crit"),
    ("(•_•)", "critted"),
    ("(°_°)", "crit"),
    ("(ಠ_ಠ)", "random crit"),
    ("(T_T)", "crit"),
    ("(>_<)", "critted"),
    ("(^_^)", "crit"),
    ("(⌐■_■)", "critical"),
    ("(¬_¬)", "crit"),
    ("(o_o)", "boom"),
    ("(O_O)", "crit"),
    ("(•‿•)", "crit"),
    ("(._.)", "critted"),
    ("(≧◡≦)", "crit"),
];

/// Domination kills (4 unanswered kills on the same victim).
const DOMINATION_FACES: &[FaceLine] = &[
    ("(⌐■_■)", "dominated"),
    ("(¬‿¬)", "owned"),
    ("(ಠ_ಠ)", "dominated"),
    ("( ͡° ͜ʖ ͡°)", "claimed"),
    ("(◔_◔)", "subjugated"),
    ("(•_•)", "towered"),
    ("(o_O)", "bent"),
    ("(°ロ°)", "dommed"),
    ("(◕‿◕)", "adopted"),
    ("(¬_¬)", "farmed"),
    ("(T_T)", "dominated"),
    ("(>_<)", "outmatched"),
    ("(^_^)", "schooled"),
    ("(¬ω¬)", "tamed"),
    ("(._.)", "dominated"),
    ("(°_°)", "owned"),
    ("(≧◡≦)", "conquered"),
    ("(★ω★)", "dominated"),
    ("(•‿•)", "collected"),
    ("(￣▽￣)", "claimed"),
];

/// Revenge kills (killing someone who was dominating you).
const REVENGE_FACES: &[FaceLine] = &[
    ("(⌐■_■)", "avenged"),
    ("(¬‿¬)", "revenged"),
    ("(ಠ_ಠ)", "repaid"),
    ("( ͡° ͜ʖ ͡°)", "got back"),
    ("(°ロ°)", "settled"),
    ("(◔_◔)", "revenge"),
    ("(•_•)", "returned"),
    ("(o_O)", "avenged"),
    ("(¬_¬)", "fixed"),
    ("(T_T)", "avenged"),
    ("(>_<)", "repaid"),
    ("(^_^)", "balanced"),
    ("(¬ω¬)", "collected"),
    ("(._.)", "avenged"),
    ("(•‿•)", "vindicated"),
    ("(⌐■_■)", "revenged"),
];

/// Kill bursts (4+ kills, or 3+ with a crit / one-shot).
const GROUP_FACES: &[FaceLine] = &[
    ("(⌐■_■)", "swept"),
    ("(¬‿¬)", "wiped"),
    ("(°ロ°)", "multikill"),
    ("(ಠ_ಠ)", "cleaned up"),
    ("(•_•)", "rampage"),
    ("(o_O)", "cleaned house"),
    ("(>_<)", "unstoppable"),
    ("(^_^)", "teamwipe"),
    ("(¬_¬)", "swept"),
    ("(★ω★)", "carnage"),
];

/// Own deaths: face + death action word (for `/deathsay-faces`).
const DEATH_FACES: &[FaceLine] = &[
    ("(T_T)", "died"),
    ("(x_x)", "folded"),
    ("(>_<)", "cooked"),
    ("(¬_¬)", "unlucky"),
    ("(._.)", "skill issue"),
    ("(°ロ°)", "deleted"),
    ("(O_o)", "sent home"),
    ("(-_-)", "caught"),
    ("(o_o)", "outplayed"),
    ("(;_;)", "melted"),
    ("(X_X)", "dropped"),
    ("(ಠ_ಠ)", "humbled"),
    ("(◔_◔)", "diffed"),
    ("(￣▽￣)", "lag"),
    ("(≧◡≦)", "whiffed"),
    ("(´･_･`)", "bombed"),
    ("(°_°)", "sniped"),
    ("(⌐■_■)", "outgunned"),
    ("(¬‿¬)", "farmed"),
    ("(•_•)", "bodied"),
    ("(¬ω¬)", "tricked"),
    ("(•‿•)", "clapped"),
    ("(o_O)", "back to spawn"),
    ("(>_>)", "down bad"),
    ("(<_<)", "not like this"),
    ("(^_^)", "rip"),
    ("(._.;)", "oof"),
    ("(T_T)", "ratio"),
    ("(x_x)", "L"),
    ("(¬_¬)", "misclicked"),
    ("(°_°)", "eaten"),
    ("(._.)", "flattened"),
    ("(>_<)", "crushed"),
    ("(O_o)", "ended"),
    ("(⌐■_■)", "bottom scored"),
    ("(ಠ_ಠ)", "unlucky"),
];

fn pick(pool: &[FaceLine], seq: u64, salt: u64) -> String {
    if pool.is_empty() {
        return String::new();
    }
    let h = seq
        .wrapping_add(salt)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let x = h ^ (h >> 29);
    let (face, word) = pool[(x as usize) % pool.len()];
    format!("{face} {word}")
}

/// Kill line for the current kill style: headshots and crits use their own pools.
pub fn kill_line(style: KillStyle<'_>, seq: u64) -> String {
    if style.headshot {
        pick(HEADSHOT_FACES, seq, 0x4845_4144)
    } else if style.crit {
        pick(CRIT_FACES, seq, 0x4352_4954)
    } else {
        pick(KILL_FACES, seq, 0x4B49_4C4C)
    }
}

/// One face line for a kill burst (`crit_like` kept for parity with trash-talk group logic).
pub fn burst_line(seq: u64, _crit_like: bool) -> String {
    pick(GROUP_FACES, seq, 0x4752_4F55)
}

pub fn domination_line(seq: u64) -> String {
    pick(DOMINATION_FACES, seq, 0x444F_4D00)
}

pub fn revenge_line(seq: u64) -> String {
    pick(REVENGE_FACES, seq, 0x5245_5645)
}

/// Own-death line for `/deathsay-faces` (face + death word, no killer name).
pub fn death_line(seq: u64) -> String {
    pick(DEATH_FACES, seq, 0x4445_4154)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_pools() -> Vec<&'static [FaceLine]> {
        vec![
            KILL_FACES,
            HEADSHOT_FACES,
            CRIT_FACES,
            DOMINATION_FACES,
            REVENGE_FACES,
            GROUP_FACES,
            DEATH_FACES,
        ]
    }

    #[test]
    fn pools_are_large_and_well_formed() {
        let pools = all_pools();
        let total: usize = pools.iter().map(|p| p.len()).sum();
        assert!(total >= 120, "expected a large /faces pool, got {total}");
        let mut pairs = std::collections::HashSet::new();
        let mut faces = std::collections::HashSet::new();
        for pool in &pools {
            assert!(!pool.is_empty());
            for (face, word) in *pool {
                assert!(!face.trim().is_empty());
                assert!(!word.trim().is_empty());
                assert!(!word.contains('\n') && !face.contains('\n'));
                let line = format!("{face} {word}");
                assert!(line.len() <= 120, "line too long in bytes: {line}");
                pairs.insert(line);
                faces.insert(*face);
            }
        }
        assert!(pairs.len() >= 110, "too many duplicate pairs: {}", pairs.len());
        assert!(faces.len() >= 30, "need plenty of distinct faces, got {}", faces.len());
    }

    #[test]
    fn kill_line_uses_headshot_and_crit_pools() {
        let hs = fmt_for(true, false);
        assert!(hs.starts_with('(') || hs.starts_with('◉') || hs.starts_with('ヽ') || hs.starts_with('٩'));
        let crit = fmt_for(false, true);
        assert!(crit.starts_with('(') || crit.starts_with('◉') || crit.starts_with('ヽ') || crit.starts_with('٩'));
        let plain = fmt_for(false, false);
        for s in [hs, crit, plain] {
            assert!(s.split_whitespace().count() >= 2);
            assert!(s.len() <= 120);
        }
    }

    fn fmt_for(headshot: bool, crit: bool) -> String {
        let style = KillStyle {
            weapon: "scattergun",
            class: Some("scout"),
            crit,
            headshot,
        };
        kill_line(style, 7)
    }

    #[test]
    fn pools_cycle_without_empty_output() {
        for seq in 0..500u64 {
            let k = kill_line(
                KillStyle {
                    weapon: "rocketlauncher",
                    class: Some("soldier"),
                    crit: false,
                    headshot: false,
                },
                seq,
            );
            assert!(!k.is_empty());
            assert!(!burst_line(seq, seq % 2 == 0).is_empty());
            assert!(!domination_line(seq).is_empty());
            assert!(!revenge_line(seq).is_empty());
            assert!(!death_line(seq).is_empty());
        }
    }
}
