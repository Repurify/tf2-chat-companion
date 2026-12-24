//! Auto trash talk: reads TF2 killfeed lines from console.log and produces a short
//! trash-talk line when the local player got a kill. Offline, deterministic rotation.
//!
//! The killfeed line is `Killer killed Victim with weapon. (crit)`: the weapon identifies the
//! *killer's* class (scattergun -> scout, rocket -> soldier, ...), so class-flavoured lines are
//! picked from the weapon you got the kill with. The victim's name is available as `{name}`
//! (also `{victim}` / `{v}`) in every template and in user-supplied custom lines.

/// A parsed killfeed entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kill {
    pub killer: String,
    pub victim: String,
    /// Weapon token from the killfeed, e.g. "market_gardener" or "tf_projectile_rocket".
    pub weapon: String,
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
    // Weapon token: text before the first '.' / ' ' / '(' e.g. "market_gardener. (crit)".
    let weapon = tail
        .split(|c: char| c == '.' || c == '(' || c.is_whitespace())
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    Some(Kill { killer, victim, weapon })
}

/// Weapon token substrings per class (checked in order; the weapon is the killer's).
const CLASS_WEAPONS: &[(&str, &[&str])] = &[
    ("pyro", &[
        "flamethrower", "flame", "degreaser", "phlog", "backburner", "dragons_fury", "balloffire",
        "flare", "scorch", "axtinguisher", "homewrecker", "powerjack", "back_scratcher",
        "sharpened_volcano", "detonator", "manmelter", "thermal_thruster", "hot_hand", "gas",
    ]),
    ("scout", &[
        "scattergun", "soda_popper", "short_stop", "force_a_nature", "back_scatter", "baby_face",
        "winger", "pretty_boy", "sandman", "ball", "cleaver", "wrap_assassin", "bat", "fish",
        "sun_stick", "candy_cane", "boston_basher", "pistol",
    ]),
    ("soldier", &[
        "rocket", "blackbox", "black_box", "beggars", "liberty_launcher", "cow_mangler",
        "direct_hit", "original", "reserve_shooter", "discipline", "market_gardener",
    ]),
    ("demoman", &[
        "grenade_launcher", "tf_projectile_pipe", "sticky", "boot", "eyelander", "skullcutter",
        "targe", "claymore", "caber", "iron_bomber", "loch", "tide_turner", "persian",
        "splendid", "scotsman", "ullapool", "bottle", "frying_pan", "pipe",
    ]),
    ("heavy", &[
        "minigun", "natascha", "brass_beast", "huo", "tomislav", "gloves", "eviction",
        "holiday_punch", "warrior_spirit", "gru", "sandvich",
    ]),
    ("engineer", &[
        "wrench", "jag", "southern_hospitality", "gunslinger", "eureka", "frontier_justice",
        "widowmaker", "pomson", "rescue_ranger", "wrangler", "sentry",
    ]),
    ("medic", &[
        "syringe", "crossbow", "crusaders", "ubersaw", "vita", "amputator", "bonesaw", "medigun",
        "kritzkrieg", "quick_fix", "vaccinator", "solemn_vow",
    ]),
    ("sniper", &[
        "sniper_rifle", "smg", "kukri", "arrow", "huntsman", "jarate", "bazaar", "bushwacka",
        "shahanshah", "machina", "hitmans", "awper", "carbon_freezer", "tribalman", "sydney",
    ]),
    ("spy", &[
        "knife", "revolver", "ambassador", "enforcer", "diamondback", "letranger", "spy_cicle",
        "eternal_reward", "big_earner", "saharan", "connivers", "kunai", "dead_ringer", "cloak",
    ]),
];

/// Maps a killfeed weapon token to the killer's class name ("scout", "soldier", ...).
pub fn weapon_class(weapon: &str) -> Option<&'static str> {
    let w = weapon.to_ascii_lowercase();
    if w.is_empty() {
        return None;
    }
    for (class, keys) in CLASS_WEAPONS {
        if keys.iter().any(|k| w.contains(k)) {
            return Some(class);
        }
    }
    None
}

/// Class-flavoured templates (`{name}` = victim). Picked from the weapon the kill was made with.
const CLASS_LINES: &[(&str, &[&str])] = &[
    ("scout", &[
        "you got outrun and outgunned, {name}.",
        "{name} just got out-paced by a scout.",
        "too slow, {name}.",
        "{name} chased and died.",
        "speed diff, {name}.",
        "scout 1, {name} 0.",
        "{name} couldn't keep up.",
    ]),
    ("soldier", &[
        "rocket's up, {name} down.",
        "{name} got splash damaged out of existence.",
        "no rocket jumping away from that one, {name}.",
        "airshot? {name}.",
        "{name} ate the splash.",
        "soldier says hi, {name}.",
    ]),
    ("pyro", &[
        "{name} got roasted.",
        "burned and sent back, {name}.",
        "{name} couldn't outrun the flames.",
        "pyro diff, {name}.",
        "toasty, {name}.",
        "{name} got toasted to spawn.",
    ]),
    ("demoman", &[
        "{name} got demo'd.",
        "sticky'd, {name}.",
        "{name} found my pipes.",
        "boom boom, {name}.",
        "{name} got blown back to spawn.",
    ]),
    ("heavy", &[
        "{name} got mowed down.",
        "{name} couldn't out-DPS a heavy.",
        "heavy says no, {name}.",
        "minigun says hi, {name}.",
        "{name} got sandviched.",
    ]),
    ("engineer", &[
        "{name} walked into the nest.",
        "sentry says hi, {name}.",
        "wrench 1, {name} 0.",
        "{name} got sent back by a sentry.",
        "{name} got built different.",
    ]),
    ("medic", &[
        "{name} got beat to death by a medic.",
        "medic diff, {name}.",
        "{name} got crossbowed. embarrassing.",
        "{name} lost to a healer.",
        "bonesaw says hi, {name}.",
    ]),
    ("sniper", &[
        "{name} didn't zigzag.",
        "headshot, {name}.",
        "one shot, {name}.",
        "{name} got sniped from across the map.",
        "{name} stood still. thanks {name}.",
    ]),
    ("spy", &[
        "backstabbed, {name}.",
        "{name} never checked their back.",
        "{name} got spychecked. failed.",
        "trust nobody, {name}.",
        "stab stab, {name}.",
    ]),
];

/// Generic templates (`{name}` = victim).
const WITH_VICTIM: &[&str] = &[
    "sit down, {name}.",
    "{name} deleted.",
    "{name} got outplayed.",
    "skill issue, {name}.",
    "{name} uninstalled yet?",
    "gg {name}. maybe next time.",
    "back to spawn, {name}.",
    "{name} just got farmed.",
    "too easy, {name}.",
    "{name} needs a medic.",
    "{name} read like a book.",
    "{name} couldn't clutch a sandbox.",
    "out-aimed, out-played, {name}.",
    "get good, {name}.",
    "{name} got diffed.",
    "cope, {name}.",
    "stay mad, {name}.",
    "{name} fumbled that 1v1.",
    "L, {name}.",
    "{name} is feeding.",
    "who invited {name}?",
    "{name}, quick tip: aim.",
    "{name} couldn't hit water in a pool.",
    "unlucky, {name}. or just bad.",
    "{name} is free.",
    "one tap, {name}. gg.",
    "ez clap, {name}.",
    "{name} tried. barely.",
    "{name} forgot to aim.",
    "nice try {name}, not.",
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

/// Fills a template: `{name}` / `{victim}` / `{v}` become the victim's (shortened) name.
pub fn render(template: &str, victim: &str) -> String {
    let name = short_victim(victim);
    template
        .replace("{name}", &name)
        .replace("{victim}", &name)
        .replace("{v}", &name)
}

/// Returns the trash-talk line for kill number `seq`.
///
/// * `class` - the killer's class from the weapon (`weapon_class`); even kills use that class's
///   pool when available, odd kills use the generic pool.
/// * `custom` - user-supplied lines (one per line in the settings); when non-empty they replace
///   the built-in pools entirely. `{name}` works in custom lines too.
pub fn line_for(victim: &str, class: Option<&str>, seq: u64, custom: &[String]) -> String {
    let custom: Vec<&String> = custom.iter().filter(|l| !l.trim().is_empty()).collect();
    if !custom.is_empty() {
        let pick = custom[(seq as usize) % custom.len()];
        return render(pick, victim);
    }
    if seq % 2 == 0 {
        if let Some(cls) = class {
            if let Some((_, pool)) = CLASS_LINES.iter().find(|(c, _)| *c == cls) {
                let pick = pool[((seq / 2) as usize) % pool.len()];
                return render(pick, victim);
            }
        }
    }
    let s = seq as usize;
    let total = WITH_VICTIM.len() + NO_VICTIM.len();
    let pick = s % total;
    if pick < WITH_VICTIM.len() {
        render(WITH_VICTIM[pick], victim)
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
        assert_eq!(k.weapon, "market_gardener");

        let k = parse_kill("курица killed jiuan0dz with world.").unwrap();
        assert_eq!(k.killer, "курица");
        assert_eq!(k.victim, "jiuan0dz");
        assert_eq!(k.weapon, "world");

        let k = parse_kill("player one killed Some Guy with tf_projectile_rocket.").unwrap();
        assert_eq!(k.killer, "player one");
        assert_eq!(k.victim, "Some Guy");
        assert_eq!(k.weapon, "tf_projectile_rocket");

        let k = parse_kill("nemesis prime killed shed eeran (real) with blackbox.").unwrap();
        assert_eq!(k.victim, "shed eeran (real)");
        assert_eq!(k.weapon, "blackbox");
    }

    #[test]
    fn rejects_non_kill_lines() {
        assert!(parse_kill("Player123 :  i killed him with a gun.").is_none());
        assert!(parse_kill("Nirrerdobriy228 #myrust defended Blue's HighTower for team #2").is_none());
        assert!(parse_kill("").is_none());
        assert!(parse_kill("someone killed someone").is_none());
        assert!(parse_kill("jiuan0dz killed foo with bar baz").is_none());
    }

    #[test]
    fn weapon_to_class() {
        assert_eq!(weapon_class("scattergun"), Some("scout"));
        assert_eq!(weapon_class("tf_projectile_rocket"), Some("soldier"));
        assert_eq!(weapon_class("blackbox"), Some("soldier"));
        assert_eq!(weapon_class("flamethrower"), Some("pyro"));
        assert_eq!(weapon_class("tf_projectile_pipe"), Some("demoman"));
        assert_eq!(weapon_class("minigun"), Some("heavy"));
        assert_eq!(weapon_class("wrench"), Some("engineer"));
        assert_eq!(weapon_class("ubersaw"), Some("medic"));
        assert_eq!(weapon_class("sniper_rifle"), Some("sniper"));
        assert_eq!(weapon_class("knife"), Some("spy"));
        assert_eq!(weapon_class("market_gardener"), Some("soldier"));
        assert_eq!(weapon_class("world"), None);
    }

    #[test]
    fn class_lines_use_the_victim_name() {
        // seq 0 is even -> class pool when a class is known
        let l = line_for("Bob", Some("sniper"), 0, &[]);
        assert!(l.contains("Bob"), "{l}");
        assert!(
            l.to_lowercase().contains("zigzag")
                || l.to_lowercase().contains("headshot")
                || l.to_lowercase().contains("one shot")
                || l.to_lowercase().contains("sniped")
                || l.to_lowercase().contains("stood still"),
            "{l}"
        );
        // odd seq -> generic pool
        let g = line_for("Bob", Some("sniper"), 1, &[]);
        assert!(g.to_lowercase().contains("bob") || NO_VICTIM.iter().any(|t| *t == g.as_str()), "{g}");
    }

    #[test]
    fn custom_lines_override_pools() {
        let custom = vec!["get clapped {name}".to_string(), "ez {name}, ez".to_string()];
        assert_eq!(line_for("Bob", None, 0, &custom), "get clapped Bob");
        assert_eq!(line_for("Bob", None, 1, &custom), "ez Bob, ez");
        assert_eq!(line_for("Bob", None, 2, &custom), "get clapped Bob");
    }

    #[test]
    fn renders_all_placeholders() {
        assert_eq!(render("hi {name} / {victim} / {v}", "Bob"), "hi Bob / Bob / Bob");
    }

    #[test]
    fn lines_rotate_and_fill_victim() {
        let a = line_for("Bob", None, 0, &[]);
        assert!(a.contains("Bob"), "{a}");
        let mut seen = std::collections::HashSet::new();
        for i in 0..(WITH_VICTIM.len() + NO_VICTIM.len()) as u64 {
            let l = line_for("SomeLongVictimNameHere", None, i, &[]);
            assert!(l.chars().count() <= 100, "too long: {l}");
            seen.insert(l.clone());
        }
        assert!(seen.len() >= 35, "expected varied lines, got {}", seen.len());
    }

    #[test]
    fn long_victim_is_shortened() {
        let l = line_for("A_Very_Long_Player_Name_That_Keeps_Going", None, 0, &[]);
        assert!(l.chars().count() <= 60, "{l}");
        assert!(l.contains('…'));
    }

    #[test]
    fn no_template_exceeds_chat_budget() {
        for (_, pool) in CLASS_LINES {
            for t in *pool {
                assert!(render(t, "SomeLongVictimNameHere").chars().count() <= 120, "{t}");
            }
        }
        for t in WITH_VICTIM {
            assert!(render(t, "SomeLongVictimNameHere").chars().count() <= 120, "{t}");
        }
    }
}
