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
    /// True when the killfeed line carries the `(crit)` suffix.
    pub crit: bool,
    /// True when the killfeed line carries the `(headshot)` suffix (rarely printed).
    pub headshot: bool,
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
    let low_tail = tail.to_ascii_lowercase();
    let crit = low_tail.contains("(crit)") || low_tail.contains("(critical)");
    let headshot = low_tail.contains("(headshot");
    Some(Kill { killer, victim, weapon, crit, headshot })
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
        "{name} got double jumped on.",
        "soda popper said hi, {name}.",
        "{name} can't catch what they can't see.",
        "blink and you're back in spawn, {name}.",
        "scout's faster than {name}'s reaction time.",
        "{name} got outflanked by a scout.",
        "run faster, {name}.",
        "{name} got pipped by a scattergun.",
        "{name} lost to a guy with a bat.",
        "{name} couldn't touch me.",
        "quick, fast, and {name} still lost.",
        "{name} just got out-sprinted.",
        "scout says: catch me if you can, {name}.",
        "you got outmaneuvered, {name}.",
        "{name} got bodied by a speedster.",
    ]),
    ("soldier", &[
        "rocket's up, {name} down.",
        "{name} got splash damaged out of existence.",
        "no rocket jumping away from that one, {name}.",
        "airshot? {name}.",
        "{name} ate the splash.",
        "soldier says hi, {name}.",
        "{name} got launched.",
        "splash zone champion: {name}.",
        "{name} caught a direct hit.",
        "that's a rocket to the face, {name}.",
        "{name} gets a free flight.",
        "{name} couldn't dodge the rocket.",
        "{name} just got rocketed.",
        "to the moon, {name}.",
        "thanks for the altitude, {name}.",
        "{name} took a crit rocket.",
        "soldier's law: {name} loses.",
        "{name} got blasted back to spawn.",
        "{name} took the splash like a champ. lost anyway.",
        "{name} ate a rocket, gg.",
    ]),
    ("pyro", &[
        "{name} got roasted.",
        "burned and sent back, {name}.",
        "{name} couldn't outrun the flames.",
        "pyro diff, {name}.",
        "toasty, {name}.",
        "{name} got toasted to spawn.",
        "mhph mhph mhph, {name}.",
        "{name} got well done.",
        "flames 1, {name} 0.",
        "{name} got cooked medium rare.",
        "{name} walked into the fire.",
        "pyro says it's warm, {name}.",
        "{name} got torched.",
        "{name} needed some tan.",
        "{name} got fried.",
        "{name} took the burn.",
        "{name} got scorched.",
        "spicy, {name}.",
        "{name} got a free tan.",
        "{name} got melted.",
    ]),
    ("demoman", &[
        "{name} got demo'd.",
        "sticky'd, {name}.",
        "{name} found my pipes.",
        "boom boom, {name}.",
        "{name} got blown back to spawn.",
        "kaboom, {name}.",
        "{name} stepped on the wrong sticky.",
        "{name} triggered my trap.",
        "pill to the face, {name}.",
        "{name} got exploded.",
        "{name} went boom.",
        "demo diff, {name}.",
        "{name} got blasted.",
        "{name} got fragged by demo.",
        "{name} didn't watch the sticky.",
        "{name} walked right into that.",
        "{name} got blown sky high.",
        "boom, {name}. next.",
        "demo's drum says {name} loses.",
        "{name} got detonated.",
    ]),
    ("heavy", &[
        "{name} got mowed down.",
        "{name} couldn't out-DPS a heavy.",
        "heavy says no, {name}.",
        "minigun says hi, {name}.",
        "{name} got sandviched.",
        "{name} stood in front of a minigun.",
        "{name} got turned to swiss cheese.",
        "you got in front of the barrel, {name}.",
        "{name} got shredded.",
        "heavy 1, {name} 0.",
        "{name} walked into a wall of bullets.",
        "{name} ate lead.",
        "brrr, {name}.",
        "{name} got melted by a heavy.",
        "{name} couldn't tank it.",
        "{name} got flattened.",
        "{name} got hosed.",
        "{name} was not prepared for the minigun.",
        "{name} lost to raw DPS.",
        "{name} got sent to the respawn queue.",
    ]),
    ("engineer", &[
        "{name} walked into the nest.",
        "sentry says hi, {name}.",
        "wrench 1, {name} 0.",
        "{name} got sent back by a sentry.",
        "{name} got built different.",
        "{name} ignored the nest. mistake.",
        "{name} got a spray and a prayer.",
        "{name} got out-tooled.",
        "{name} got wrenched.",
        "{name} got lvl 3'ed.",
        "{name} walked into my gun.",
        "{name} got zapped.",
        "{name} got the sentry special.",
        "{name} couldn't handle the nest.",
        "{name} got dismantled.",
        "{name} got taken apart by a wrench.",
        "{name} got sentinel'd.",
        "{name} didn't check the corner.",
        "{name} spotted the sentry too late.",
        "{name} got deleted by the dispenser's bodyguard.",
    ]),
    ("medic", &[
        "{name} got beat to death by a medic.",
        "medic diff, {name}.",
        "{name} got crossbowed. embarrassing.",
        "{name} lost to a healer.",
        "bonesaw says hi, {name}.",
        "{name} lost to the doctor.",
        "{name} got a prescription of loss.",
        "{name} got bled dry.",
        "you just got out-healed, {name}.",
        "{name} got the ubersaw treatment.",
        "{name} lost a 1v1 to a medic.",
        "{name} needs a medic more than I do.",
        "{name} got the doctor's note.",
        "{name} got surgically removed.",
        "{name} couldn't out-melee a medic.",
        "{name} got the needle.",
        "{name} got zapped by a doctor.",
        "{name} just got a free check-up.",
        "medic 1, {name} 0.",
        "{name} got operated on.",
    ]),
    ("sniper", &[
        "{name} didn't zigzag.",
        "headshot, {name}.",
        "one shot, {name}.",
        "{name} got sniped from across the map.",
        "{name} stood still. thanks {name}.",
        "{name} walked into the scope.",
        "{name} got picked off.",
        "click, {name}.",
        "{name} dropped before they heard the shot.",
        "{name} got sniped.",
        "{name} never saw it coming.",
        "{name} got clicked on.",
        "{name} got deleted from range.",
        "{name} got their head checked.",
        "{name} forgot to strafe.",
        "{name} held still. you died.",
        "{name} got dropped.",
        "{name} got domed.",
        "{name} got out-ranged.",
        "{name} got sent to the respawn room.",
    ]),
    ("spy", &[
        "backstabbed, {name}.",
        "{name} never checked their back.",
        "{name} got spychecked. failed.",
        "trust nobody, {name}.",
        "stab stab, {name}.",
        "{name} got a free spa day.",
        "{name} got a spine adjustment.",
        "{name} should've turned around.",
        "{name} got backstabbed.",
        "{name} got a knife in the back.",
        "{name} thought I was a teammate.",
        "{name} never checks corners.",
        "behind you, {name}.",
        "{name} got trickstabbed.",
        "{name} never heard a thing.",
        "{name} got the friendly medic treatment.",
        "{name} got ambushed.",
        "{name} got knifed.",
        "{name} got back-doored.",
        "{name} learned to spycheck the hard way.",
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
    "{name} just donated a kill.",
    "{name} got free'd.",
    "thanks for the free kill, {name}.",
    "{name} is my personal farm.",
    "{name} watching a respawn timer now.",
    "spawn room called, {name}.",
    "{name} needs to switch classes.",
    "{name} try aiming next time.",
    "{name} got caught lacking.",
    "{name} was not ready.",
    "{name} walked into that one.",
    "predictable, {name}.",
    "{name} is so back... to spawn.",
    "{name} got diffed. hard.",
    "pack it up, {name}.",
    "{name}, that was embarrassing.",
    "{name} lost the 1v1. again.",
    "who's next after {name}?",
    "{name} got folded.",
    "{name} got clapped. respectfully.",
    "{name} forgot the objective.",
    "{name} needs a respawn, not a medic.",
    "{name} is allergic to winning.",
    "{name} tripped into my crosshair.",
    "{name} got sent back to the menu.",
    "log off, {name}.",
    "{name} just handed me a win.",
    "{name} got outplayed in every way.",
    "{name} is playing on hard mode.",
    "{name} got humbled.",
    "{name} should've stayed in spawn.",
    "{name} wanted it more. still lost.",
    "{name} is my warm-up.",
    "{name} got taken to school.",
    "{name} got farmed live.",
    "{name} didn't even see it coming.",
    "{name} lost the trade and the war.",
    "{name} got cooked.",
    "{name} folded like laundry.",
    "{name} needs aim training.",
    "{name} queued up to lose.",
    "{name} is a free kill giveaway.",
    "{name} just got schooled.",
    "another one for the {name} highlight reel.",
    "{name}: deleted. next.",
    "{name} got outsmarted. easily.",
    "{name} tried to dodge, failed.",
    "{name} is having a rough round.",
    "{name} got sent back to watch.",
    "{name} couldn't do it.",
    "{name} is in shambles.",
    "{name} keeps feeding me.",
    "{name} thought they had it.",
    "{name} got read like a newspaper.",
    "{name} should main spectator.",
    "{name} got outperformed.",
    "get sat down, {name}.",
    "{name} needs a timeout.",
    "{name} challenged the wrong one.",
    "{name} got evicted.",
    "{name} is done for.",
    "{name} threw that fight.",
    "{name} got bodied.",
    "{name} wasn't even close.",
    "{name} just experienced gravity.",
    "{name} got overrun.",
    "{name}, that respawn was well earned.",
    "{name} is allergic to aiming.",
    "{name} got dropped.",
    "skate back, {name}.",
    "{name} got outgunned and outclassed.",
    "{name} needs a new plan.",
    "{name} just became a statistic.",
    "{name} is out of their league.",
    "{name} got trapped.",
    "{name} lost that duel.",
    "{name} should read the room.",
    "{name} got wiped.",
    "{name} keeps giving me freebies.",
    "{name}: 0. me: 1.",
    "{name} is having a tough time.",
    "{name} got punished.",
    "{name} found the respawn room.",
    "{name} just got humbled by physics.",
    "{name} tried.",
    "{name} got erased.",
    "{name} lost the plot.",
    "{name} is on a losing streak vs me.",
    "{name} should switch to friendly.",
    "{name} just coughed up a kill.",
    "{name} needs to reboot.",
    "{name} got served.",
    "{name} is practice mode.",
    "buh-bye, {name}.",
    "{name} dropped the ball.",
    "{name} is having a nightmare round.",
    "{name} got undone.",
    "{name} never stood a chance.",
    "{name} got made an example of.",
    "{name} got countered.",
    "{name} is my favorite target.",
    "{name} just got clipped.",
    "{name} got styled on.",
    "{name} is a walking free kill.",
    "{name} couldn't hold the angle.",
    "{name} got walked over.",
    "{name} got welcomed to the server.",
    "{name} lost that exchange.",
    "{name} got put to sleep.",
    "{name} needs a new controller.",
    "{name} couldn't handle it.",
    "{name} got sent home.",
    "{name} is out of depth.",
    "{name} should try next round.",
    "{name} got cleanly beat.",
    "{name} is getting farmed again.",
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
    "that was embarrassing.",
    "free kill.",
    "keep them coming.",
    "too slow.",
    "outclassed.",
    "zero diff.",
    "try harder.",
    "next contestant.",
    "not even close.",
    "that's a wrap.",
    "another one.",
    "took that one clean.",
    "faster than you.",
    "aim diff.",
    "game sense diff.",
    "stay in spawn.",
    "buy a helmet next time.",
    "that's called skill.",
    "my aim says otherwise.",
    "you were warned.",
    "back to the lobby.",
    "respawn speedrun, any%.",
    "GG no re.",
    "say hi to the respawn timer.",
    "try again next life.",
    "that one's going in the montage.",
    "too slick for you.",
    "keep trying, champ.",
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

/// Weapons that kill in one shot (headshot-capable) - the "one shot" half of the group trigger.
const ONE_SHOT_WEAPONS: &[&str] = &[
    "sniperrifle", "sniper_rifle", "huntsman", "tf_projectile_arrow", "arrow", "ambassador",
    "market_gardener",
];

/// True when the weapon is a one-shot weapon (sniper rifle, huntsman, ambassador, market gardener).
pub fn is_one_shot(weapon: &str) -> bool {
    let w = weapon.to_ascii_lowercase();
    !w.is_empty() && ONE_SHOT_WEAPONS.iter().any(|k| w.contains(k))
}

/// Group trash-talk templates for a burst of kills. `{n}` = number of kills, `{names}` = victims.
const GROUP_GENERIC: &[&str] = &[
    "{n} in a row: {names}. sit down, all of you.",
    "{n} kills in a row. {names} - all sent back.",
    "{names}: {n} in a row. next?",
    "{n} in a row, {names}. who's next?",
    "that's {n} in a row. {names} couldn't stop it.",
    "{n} down in a row: {names}. too easy.",
    "{names}: {n} kills in a row. take a seat.",
    "{n} in a row. {names} just fed the streak.",
    "multi-kill: {names}. {n} sent back to spawn.",
    "{n} in a row, no breaks. {names} deleted.",
];

/// Group trash-talk templates for a crit / one-shot burst (`{n}` >= 3 with a crit or one shot).
const GROUP_CRIT: &[&str] = &[
    "{n} in a row and one was a crit. {names} can't aim.",
    "crit after crit. {n} in a row: {names}.",
    "{names} - {n} in a row, crit included. cry about it.",
    "one shot, {n} in a row: {names}.",
    "{n} kills in a row, headshot included. {names} deleted.",
    "crit, crit, gone. {n} in a row: {names}.",
    "{n} in a row with a crit in the mix. {names} are done.",
    "aim diff: {n} in a row, {names}.",
    "{n} in a row, one was a crit. skill issue, {names}.",
    "{n} kills, crit in the mix: {names} sent home.",
];

fn short_name(victim: &str, max: usize) -> String {
    let v = strip_decor(victim);
    if v.chars().count() <= max {
        v
    } else {
        let mut s: String = v.chars().take(max.saturating_sub(1)).collect();
        s.push('…');
        s
    }
}

/// Renders a group trash-talk line for a burst of kills.
/// `crit_like` = at least one kill in the burst was a crit or a one-shot; `seq` rotates the pool.
pub fn burst_line(victims: &[&str], crit_like: bool, seq: u64) -> String {
    let n = victims.len();
    let mut names: Vec<String> = victims.iter().take(4).map(|v| short_name(v, 12)).collect();
    let mut joined = names.join(", ");
    if n > 4 {
        joined.push_str(&format!(" +{}", n - 4));
    }
    let pool: &[&str] = if n >= 3 && crit_like { GROUP_CRIT } else { GROUP_GENERIC };
    let t = pool[(seq as usize) % pool.len()];
    let out = t.replace("{names}", &joined).replace("{n}", &n.to_string());
    if out.chars().count() > 120 {
        let mut c: String = out.chars().take(119).collect();
        c.push('…');
        c
    } else {
        out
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
        for (cls, pool) in CLASS_LINES {
            for (i, t) in pool.iter().enumerate() {
                let l = line_for("SomeLongVictimNameHere", Some(cls), (i as u64) * 2, &[]);
                assert!(l.chars().count() <= 100, "too long: {l}");
                assert!(render(t, "SomeLongVictimNameHere").chars().count() <= 100, "{t}");
            }
        }
    }

    #[test]
    fn long_victim_is_shortened() {
        let l = line_for("A_Very_Long_Player_Name_That_Keeps_Going", None, 0, &[]);
        assert!(l.chars().count() <= 60, "{l}");
        assert!(l.contains('…'));
    }

    #[test]
    fn parses_crit_and_one_shot_flags() {
        let k = parse_kill("A killed B with sniperrifle. (crit)").unwrap();
        assert!(k.crit && !k.headshot);
        assert_eq!(k.weapon, "sniperrifle");
        assert!(is_one_shot("sniperrifle") && is_one_shot("tf_projectile_arrow") && is_one_shot("market_gardener"));
        assert!(!is_one_shot("scattergun"));
        let k = parse_kill("A killed B with scattergun.").unwrap();
        assert!(!k.crit && !k.headshot);
    }

    #[test]
    fn burst_lines_group_kills() {
        let victims = ["Alpha", "Bravo", "Charlie", "Delta"];
        let l = burst_line(&victims, false, 0);
        assert!(l.contains("4"), "{l}");
        assert!(l.contains("Alpha") && l.contains("Delta"), "{l}");
        assert!(!l.contains("+"), "no remainder for exactly 4: {l}");
        let l = burst_line(&victims, true, 0);
        assert!(l.contains("4"), "{l}");
        assert!(l.to_lowercase().contains("crit") || l.to_lowercase().contains("one shot") || l.to_lowercase().contains("headshot") || l.to_lowercase().contains("aim diff"), "{l}");
        let many = ["A", "B", "C", "D", "E", "F"];
        let l = burst_line(&many, false, 0);
        assert!(l.contains("+2"), "remainder suffix expected: {l}");
        assert!(l.chars().count() <= 120);
        // crit pool is only used from 3 kills up; 2 kills with crit uses generic pool
        let two = ["A", "B"];
        let l = burst_line(&two, true, 0);
        assert!(l.contains("2"), "{l}");
    }

    #[test]
    fn burst_lines_stay_in_chat_budget() {
        let long = ["AVeryLongVictimNameHere", "AnotherLongVictimName", "ThirdLongVictimName", "FourthLongVictim"];
        for seq in 0..20 {
            for crit in [false, true] {
                let l = burst_line(&long, crit, seq);
                assert!(l.chars().count() <= 120, "too long ({}): {l}", l.chars().count());
            }
        }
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
