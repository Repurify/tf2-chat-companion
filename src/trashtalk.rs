//! Auto trash talk: reads TF2 killfeed lines from console.log and produces a short
//! trash-talk line when the local player got a kill. Offline, deterministic rotation.

/// A parsed killfeed entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kill {
    pub killer: String,
    pub victim: String,
}

fn strip_decor(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(*c as u32,
                    0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0xFEFF | 0x00AD)
        })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Parses a console killfeed line: `Killer killed Victim with weapon. (crit)`.
/// Chat lines (`Name :  text`) are rejected.
pub fn parse_kill(line: &str) -> Option<Kill> {
    let l = line.trim();
    if l.is_empty() || l.contains(" : ") || l.len() > 300 {
        return None;
    }
    let idx = l.find(" killed ")?;
    let killer = strip_decor(&l[..idx]);
    let rest = &l[idx + " killed ".len()..];
    let widx = rest.rfind(" with ")?;
    let victim = strip_decor(&rest[..widx]);
    let tail = rest[widx + " with ".len()..].trim();
    if killer.is_empty() || victim.is_empty() || tail.is_empty() {
        return None;
    }
    if !(tail.ends_with('.') || tail.ends_with(')')) {
        return None;
    }
    Some(Kill { killer, victim })
}

/// Trash-talk templates; `{v}` is replaced with the victim's name.
const WITH_VICTIM: &[&str] = &[
    "sit down, {v}.",
    "{v} deleted.",
    "{v} got outplayed.",
    "skill issue, {v}.",
    "{v} uninstalled yet?",
    "gg {v}. maybe next time.",
    "back to spawn, {v}.",
    "{v} just got farmed.",
    "too easy, {v}.",
    "{v} needs a medic.",
    "{v} read like a book.",
    "{v} couldn't clutch a sandbox.",
    "out-aimed, out-played, {v}.",
    "get good, {v}.",
    "{v} got diffed.",
    "cope, {v}.",
    "stay mad, {v}.",
    "{v} fumbled that 1v1.",
    "L, {v}.",
    "{v} is feeding.",
    "who invited {v}?",
    "{v}, quick tip: aim.",
    "{v} couldn't hit water in a pool.",
    "unlucky, {v}. or just bad.",
    "{v} is free.",
    "one tap, {v}. gg.",
    "ez clap, {v}.",
    "{v} tried. barely.",
    "{v} forgot to aim.",
    "nice try {v}, not.",
];

const NO_VICTIM: &[&str] = &[
    "hold that L.",
    "ez clap.",
    "sit.",
    "too easy.",
    "is it really that easy?",
    "no contest.",
    "skill issue.",
    "farmed and cooked.",
    "nice try, but no.",
    "outplayed, badly.",
    "next.",
    "anyone else?",
];

/// Shortens a victim name for chat (max 22 chars, ellipsis when cut).
fn short_victim(victim: &str) -> String {
    let v = strip_decor(victim);
    let n = v.chars().count();
    if n <= 22 {
        v
    } else {
        let mut s: String = v.chars().take(21).collect();
        s.push('…');
        s
    }
}

/// Returns the trash-talk line for kill number `seq` (rotates through the templates).
pub fn line_for(victim: &str, seq: u64) -> String {
    let s = seq as usize;
    let total = WITH_VICTIM.len() + NO_VICTIM.len();
    let pick = s % total;
    if pick < WITH_VICTIM.len() {
        WITH_VICTIM[pick].replace("{v}", &short_victim(victim))
    } else {
        NO_VICTIM[pick - WITH_VICTIM.len()].to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_killfeed_lines() {
        let k = parse_kill("fly me to the moon killed Prorab_Vasa with market_gardener. (crit)").unwrap();
        assert_eq!(k.killer, "fly me to the moon");
        assert_eq!(k.victim, "Prorab_Vasa");

        let k = parse_kill("курица killed jiuan0dz with world.").unwrap();
        assert_eq!(k.killer, "курица");
        assert_eq!(k.victim, "jiuan0dz");

        let k = parse_kill("player one killed Some Guy with tf_projectile_rocket.").unwrap();
        assert_eq!(k.killer, "player one");
        assert_eq!(k.victim, "Some Guy");

        let k = parse_kill("nemesis prime killed shed eeran (real) with blackbox.").unwrap();
        assert_eq!(k.victim, "shed eeran (real)");
    }

    #[test]
    fn rejects_non_kill_lines() {
        assert!(parse_kill("Player123 :  i killed him with a gun.").is_none());
        assert!(parse_kill("Nirrerdobriy228 #myrust defended Blue's HighTower for team #2").is_none());
        assert!(parse_kill("").is_none());
        assert!(parse_kill("someone killed someone").is_none()); // no weapon tail
        assert!(parse_kill("jiuan0dz killed foo with bar baz").is_none()); // no closing punctuation
    }

    #[test]
    fn lines_rotate_and_fill_victim() {
        let a = line_for("Bob", 0);
        assert!(a.contains("Bob"), "{a}");
        let mut seen = std::collections::HashSet::new();
        for i in 0..(WITH_VICTIM.len() + NO_VICTIM.len()) as u64 {
            let l = line_for("SomeLongVictimNameHere", i);
            assert!(l.chars().count() <= 100, "too long: {l}");
            seen.insert(l.clone());
        }
        assert!(seen.len() >= 35, "expected varied lines, got {}", seen.len());
    }

    #[test]
    fn long_victim_is_shortened() {
        let l = line_for("A_Very_Long_Player_Name_That_Keeps_Going", 0);
        assert!(l.chars().count() <= 60, "{l}");
        assert!(l.contains('…') || !l.contains("A_Very_Long_Player_Name_That_Keeps_Going"));
    }
}
