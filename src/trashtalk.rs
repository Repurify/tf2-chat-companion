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
        "sniper_rifle", "sniperrifle", "the_classic", "kukri", "arrow", "huntsman", "jarate",
        "bazaar", "bushwacka", "shahanshah", "machina", "hitmans", "awper", "carbon_freezer",
        "tribalman", "sydney",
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
    // Exact console-token lookup first (researched from items_game.txt + tf/console.log +
    // client.dll): avoids substring accidents like "bat" matching "battleaxe" or
    // "pistol" guessing scout for the all-class stock Pistol. A known token mapped to ""
    // means the killer class cannot be inferred from the weapon alone.
    if let Some(&(_, cls)) = crate::weapon_tokens::WEAPON_TOKEN_CLASSES.iter().find(|(t, _)| *t == w) {
        return if cls.is_empty() { None } else { Some(cls) };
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
        "scout said hi, {name}.",
        "{name} can't catch what they can't see.",
        "blink and you're back in spawn, {name}.",
        "scout's faster than {name}'s reaction time.",
        "{name} got outflanked by a scout.",
        "run faster, {name}.",
        "{name} got outgunned by a scout.",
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
        "{name} got sniped from across the map.",
        "{name} walked into the scope.",
        "{name} got picked off.",
        "click, {name}.",
        "{name} dropped before they heard the shot.",
        "{name} got sniped.",
        "{name} never saw it coming.",
        "{name} got clicked on.",
        "{name} got deleted from range.",
        "{name} got dropped.",
        "{name} got out-ranged.",
        "{name} got sent to the respawn room.",
        "{name} got bodied from range.",
        "nice shot, {name}? nope, just me.",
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

/// Headshot / one-shot sniper templates - only used when the kill really was a crit / headshot
/// with a headshot-capable weapon (sniper rifle, The Classic, huntsman, ambassador). A bodyshot
/// or an SMG kill gets the plain sniper / generic pools instead.
const HEADSHOT_LINES: &[&str] = &[
    "headshot, {name}.",
    "one shot, {name}.",
    "{name} got their head checked.",
    "{name} got domed.",
    "{name} didn't zigzag.",
    "{name} stood still. thanks {name}.",
    "{name} forgot to strafe.",
    "{name} held still. you died.",
    "{name} got their head examined.",
    "click, {name}. headshot.",
    "{name} never moved. headshot.",
    "{name} got their bell rung.",
];

/// Weapons that can actually headshot (their crit kills are headshots).
pub fn is_headshot_weapon(weapon: &str) -> bool {
    let w = weapon.to_ascii_lowercase();
    if w.is_empty() {
        return false;
    }
    ["sniperrifle", "sniper_rifle", "the_classic", "huntsman", "tf_projectile_arrow", "arrow", "ambassador"]
        .iter()
        .any(|k| w.contains(k))
}

/// Crit (non-headshot) kill lines - used when the killfeed shows `(crit)` and the weapon is not
/// a headshot weapon (e.g. a crit scattergun / rocket / minigun kill).
const CRIT_LINES: &[&str] = &[
    "crit, {name}. cry about it.",
    "random crits are skill, {name}.",
    "that crit was for you, {name}.",
    "{name} got crit. stay mad.",
    "crit! {name} can't even be mad.",
    "the game chose {name} to lose.",
    "{name} got deleted in one crit.",
    "one crit, one {name} down.",
    "{name} just donated a crit to me.",
    "crit diff, {name}.",
    "{name} got crit and {name} knows it.",
    "blame the crit, {name}.",
    "{name} ate a crit. rip.",
    "crits love me, {name} hates it.",
    "no skill needed, just crits. {name}.",
    "crit happens. mostly to {name}.",
];

/// Weapon-specific lines, keyed by killfeed weapon token (substring match, first hit wins:
/// the table is ordered so longer tokens come before their prefixes, e.g. sticky pipes before
/// plain pipes). Even kills with a matching weapon use these instead of the class pool.
const WEAPON_LINES: &[(&str, &[&str])] = &[
    ("market_gardener", &[
        "{name} got planted.",
        "market garden: {name} harvested.",
        "{name} went up. didn't come down.",
        "straight down on {name}.",
        "{name} got raked by a gardener.",
        "{name} is fertilizer now.",
        "{name} got picked fresh.",
        "rocket jump, shovel drop. {name}.",
        "{name} never saw the landing.",
    ]),
    ("sentrygun", &[
        "my sentry says hi, {name}.",
        "{name} got mowed down by a machine.",
        "{name} walked into a turret.",
        "sentry 1, {name} 0.",
        "my gun did the work, {name}.",
        "{name} got lvl 3'ed.",
        "the turret doesn't miss, {name}.",
        "{name} got deleted by a robot.",
        "{name} lost to a piece of metal.",
    ]),
    ("minisentry", &[
        "mini sentry 1, {name} 0.",
        "{name} lost to a tiny turret.",
        "my mini says no, {name}.",
        "{name} got chipped by a mini.",
        "{name} walked into mini range.",
        "mini sentry says hi, {name}.",
    ]),
    ("tf_projectile_pipe_remote", &[
        "{name} stepped on a sticky.",
        "{name} found my trap.",
        "boom, {name}.",
        "sticky'd, {name}.",
        "{name} didn't watch the floor.",
        "{name} got blown sky high.",
        "{name} walked into the trap.",
        "{name} got detonated.",
        "{name} heard the beep too late.",
    ]),
    ("stickybomb_launcher", &[
        "sticky'd, {name}.",
        "boom, {name}.",
        "{name} found my sticky.",
        "{name} stepped on it.",
        "{name} got blown up.",
        "{name} didn't check the floor.",
    ]),
    ("quickiebomb_launcher", &[
        "quick bomb, {name}.",
        "{name} got blown up fast.",
        "{name} didn't even hear it.",
        "boom, {name}.",
        "{name} stepped on a quickie.",
        "{name} got detonated.",
    ]),
    ("tf_projectile_pipe", &[
        "{name} found my pipe.",
        "{name} got pipe'd.",
        "{name} ate a grenade.",
        "{name} got lobbed.",
        "{name} didn't see it bounce.",
        "direct pipe on {name}.",
        "{name} got blown back to spawn.",
    ]),
    ("loch_n_load", &[
        "{name} got loaded.",
        "{name} ate a loch pipe.",
        "{name} took a direct loch.",
        "{name} got exploded instantly.",
        "{name} found my pipe.",
    ]),
    ("iron_bomber", &[
        "{name} got bomber'd.",
        "{name} ate iron.",
        "{name} got blasted by a bomber.",
        "{name} got exploded.",
        "{name} didn't see the cluster.",
    ]),
    ("tf_projectile_rocket", &[
        "{name} ate a rocket.",
        "{name} got rocketed.",
        "splash hit, {name}.",
        "rocket to the face, {name}.",
        "{name} got blasted.",
        "to the moon, {name}.",
        "{name} took the direct hit. embarrassing.",
        "{name} forgot to jump.",
        "{name} got airmailed a rocket.",
    ]),
    ("blackbox", &[
        "{name} fed my black box.",
        "{name} got rocketed and healed me.",
        "{name} ate a blackbox rocket.",
        "thanks for the hp, {name}.",
        "{name} got rocketed.",
        "{name} got blasted.",
    ]),
    ("cow_mangler", &[
        "{name} got mangled.",
        "{name} got moo'd.",
        "cow mangler says moo, {name}.",
        "{name} got blasted by a mangler.",
        "{name} got rocketed.",
    ]),
    ("rocketlauncher_directhit", &[
        "direct hit on {name}.",
        "{name} got direct-hit.",
        "{name} took it on the chin.",
        "{name} got sniped by a rocket.",
        "{name} got blasted.",
    ]),
    ("airstrike", &[
        "{name} got airstruck.",
        "{name} got rained on.",
        "air strike says hi, {name}.",
        "{name} got bombed.",
        "{name} got blasted.",
    ]),
    ("reserve_shooter", &[
        "{name} got peppered.",
        "{name} got a rocket from reserve.",
        "{name} got blasted.",
    ]),
    ("tf_projectile_arrow", &[
        "{name} got pinned.",
        "{name} got an arrow.",
        "{name} got skewered.",
        "bow down, {name}.",
        "{name} got hit by a stick.",
        "{name} caught a huntsman shot.",
        "{name} got pinned to the wall.",
        "{name} got arced.",
    ]),
    ("huntsman", &[
        "{name} got pinned.",
        "{name} got an arrow.",
        "{name} got skewered.",
        "bow down, {name}.",
        "{name} got hit by a stick.",
        "{name} caught a huntsman shot.",
    ]),
    ("knife", &[
        "backstabbed, {name}.",
        "{name} never checked their back.",
        "{name} got the knife.",
        "stab stab, {name}.",
        "{name} got a spine adjustment.",
        "{name} didn't look behind.",
        "right in the back, {name}.",
        "{name} got back-doored.",
        "{name} trusted the wrong teammate.",
        "{name} never turns around.",
        "{name} got backstabbed. classic.",
        "{name} got shanked.",
        "{name} got a knife. no notes.",
        "{name} learned to spycheck too late.",
    ]),
    ("kunai", &[
        "backstabbed, {name}.",
        "{name} gave me free health.",
        "kunai says thanks, {name}.",
        "{name} never checked their back.",
        "{name} got the knife.",
        "{name} got a spine adjustment.",
        "stab stab, {name}.",
        "{name} never turns around.",
        "{name} got shanked.",
    ]),
    ("spy_cicle", &[
        "backstabbed, {name}.",
        "{name} never checked their back.",
        "spycicle says hi, {name}.",
        "{name} got the knife.",
        "{name} got stabbed.",
        "stab stab, {name}.",
        "{name} never turns around.",
        "{name} got shanked.",
    ]),
    ("big_earner", &[
        "backstabbed, {name}.",
        "big earner says cha-ching, {name}.",
        "{name} never checked their back.",
        "{name} got the knife.",
        "{name} got a spine adjustment.",
        "stab stab, {name}.",
    ]),
    ("eternal_reward", &[
        "backstabbed, {name}.",
        "{name} got the golden knife.",
        "{name} never checked their back.",
        "{name} got a spine adjustment.",
        "stab stab, {name}.",
    ]),
    ("fryingpan", &[
        "{name} got served.",
        "pan shot, {name}.",
        "{name} got clanged.",
        "{name} got flattened by a frying pan.",
        "{name} got panned.",
        "{name} got cooking'd.",
    ]),
    ("frying_pan", &[
        "{name} got served.",
        "pan shot, {name}.",
        "{name} got clanged.",
        "{name} got flattened by a frying pan.",
        "{name} got panned.",
    ]),
    ("demokatana", &[
        "{name} got out-sworded.",
        "sword diff, {name}.",
        "{name} got chopped.",
        "{name} got cut down.",
        "{name} lost the blade duel.",
    ]),
    ("sword", &[
        "{name} got out-sworded.",
        "sword diff, {name}.",
        "{name} got chopped.",
        "{name} got cut down.",
        "{name} lost the blade duel.",
        "{name} got slashed.",
    ]),
    ("scattergun", &[
        "{name} got a face full of scattergun.",
        "{name} ate pellets.",
        "point blank, {name}.",
        "{name} got scattered.",
        "{name} got two-tapped.",
        "scattergun says hi, {name}.",
    ]),
    // Pretty Boy's Pocket Pistol: TF2 killfeed token is `pep_pistol` (item_logname), NOT
    // Force-a-Nature (`force_a_nature`). Do not alias this to FaN.
    ("pep_pistol", &[
        "pocket pistol says hi, {name}.",
        "{name} got pocketed.",
        "pretty boy'd, {name}.",
        "{name} got put in my pocket.",
        "pocket pistol diff, {name}.",
    ]),
    ("soda_popper", &[
        "soda popper says hi, {name}.",
        "{name} got popped.",
        "soda popper diff, {name}.",
        "{name} couldn't handle the hype.",
        "{name} got double popped.",
    ]),
    ("pep_brawlerblaster", &[
        "Baby Face says hi, {name}.",
        "{name} got outrun by a blaster.",
        "blaster diff, {name}.",
        "{name} couldn't catch the blaster.",
        "blasted, {name}.",
    ]),
    ("force_a_nature", &[
        "{name} got pushed off the planet.",
        "FaN says bye, {name}.",
        "{name} got launched.",
        "{name} got flung.",
        "{name} went flying.",
    ]),
    ("flaregun", &[
        "{name} got flared.",
        "{name} got lit up.",
        "flare to the face, {name}.",
        "{name} got a hot flash.",
        "{name} got torched from range.",
    ]),
    ("scorch_shot", &[
        "{name} got flared.",
        "{name} got lit up.",
        "{name} got scorched from range.",
        "{name} got a hot flash.",
    ]),
    ("ubersaw", &[
        "{name} got the ubersaw.",
        "{name} just gave me free uber.",
        "thanks for the charge, {name}.",
        "{name} got sawed.",
        "{name} got a free check-up with a side of uber.",
    ]),
];

/// Weapon-specific pool lookup by killfeed weapon token (substring, first match in table order).
pub fn weapon_pool(weapon: &str) -> Option<&'static [&'static str]> {
    let w = weapon.to_ascii_lowercase();
    if w.is_empty() {
        return None;
    }
    for (needle, pool) in WEAPON_LINES {
        if w.contains(needle) {
            return Some(pool);
        }
    }
    None
}

/// How the kill happened - decides which pool a single trash-talk line comes from.
#[derive(Clone, Copy)]
pub struct KillStyle<'a> {
    /// Killfeed weapon token, e.g. `scattergun`, `market_gardener`, `obj_sentrygun3`.
    pub weapon: &'a str,
    /// Killer class guessed from the weapon (`weapon_class`).
    pub class: Option<&'a str>,
    /// Killfeed `(crit)` suffix.
    pub crit: bool,
    /// Crit/headshot with a headshot-capable weapon (sniper rifle, The Classic, huntsman, ambassador).
    pub headshot: bool,
}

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
    "ez {name}.",
    "ez kid, {name}.",
    "ez noob, {name}.",
    "ez noobs, {name}.",
    "ez read, {name}.",
    "ez dodge, {name}.",
    "ez aim, {name}.",
    "ez game, {name}.",
    "ez kill, {name}.",
    "EZ {name}.",
    "ez ez {name}.",
    "ur bad, {name}.",
    "ur so bad, {name}.",
    "ur actually bad, {name}.",
    "cry noob, {name}.",
    "cry about it, {name}.",
    "cry more, {name}.",
    "cry harder, {name}.",
    "cry me a river, {name}.",
    "qq, {name}.",
    "qq more, {name}.",
    "qq noob, {name}.",
    "pleb, {name}.",
    "pleb tier, {name}.",
    "you pleb, {name}.",
    "scrub, {name}.",
    "sit down, scrub {name}.",
    "scrub lord {name}.",
    "bad kid, {name}.",
    "bad kid {name}, sit.",
    "classic bad kid {name}.",
    "L2P, {name}.",
    "l2p noob {name}.",
    "learn to play, {name}.",
    "git gud, {name}.",
    "git gud scrub {name}.",
    "get rekt, {name}.",
    "get rekt kid {name}.",
    "rekt, {name}.",
    "u got rekt, {name}.",
    "pwned, {name}.",
    "get pwned, {name}.",
    "owned, {name}.",
    "get owned, {name}.",
    "destroyed, {name}.",
    "get destroyed, {name}.",
    "get dunked on, {name}.",
    "dunked, {name}.",
    "get diffed, {name}.",
    "diffed, {name}.",
    "hold this L, {name}.",
    "another L for {name}.",
    "L + ratio, {name}.",
    "ratio, {name}.",
    "get ratioed, {name}.",
    "stay free, {name}.",
    "you're free, {name}.",
    "free win, {name}.",
    "too ez, {name}.",
    "so ez, {name}.",
    "that was ez, {name}.",
    "ez for me, {name}.",
    "was that too ez, {name}?",
    "is that all, {name}?",
    "was that it, {name}?",
    "gg no re, {name}.",
    "no re, {name}.",
    "gg ez, {name}.",
    "gg go next, {name}.",
    "next, {name}.",
    "next noob, {name}.",
    "next scrub, {name}.",
    "sit down kid, {name}.",
    "stay mad kid, {name}.",
    "u mad, {name}?",
    "mad, {name}?",
    "cope harder, {name}.",
    "seethe, {name}.",
    "malding, {name}?",
    "ragequit incoming, {name}.",
    "uninstall, {name}.",
    "uninstall already, {name}.",
    "delete the game, {name}.",
    "refund the game, {name}.",
    "you're a bot {name}.",
    "bot, {name}.",
    "walking L, {name}.",
    "you're a walking L, {name}.",
    "you're a scrub, {name}.",
    "you're a pleb, {name}.",
    "you're a bad kid, {name}.",
    "you're a noob, {name}.",
    "you got pwned, {name}.",
    "you got owned, {name}.",
    "you got farmed, {name}.",
    "you got smoked, {name}.",
    "you got bodied, {name}.",
    "you got styled on, {name}.",
    "you got outclassed, {name}.",
    "you got sent home, {name}.",
    "you got cooked, {name}.",
    "you got deleted, {name}.",
    "you got clapped, {name}.",
    "you got folded, {name}.",
    "you got wrecked, {name}.",
    "you got trashed, {name}.",
    "you got crushed, {name}.",
    "you got rolled, {name}.",
    "you got dusted, {name}.",
    "you got schooled, {name}.",
    "you got humbled, {name}.",
    "you got outplayed, {name}.",
    "you got outaimed, {name}.",
    "you got outsmarted, {name}.",
    "you got outfarmed, {name}.",
    "you got outdone, {name}.",
    "you got beat, {name}.",
    "you got dropped, {name}.",
    "you got wrecked noob, {name}.",
    "so bad {name}.",
    "this is too easy {name}.",
    "keep crying {name}.",
    "cry {name}.",
    "stay bad {name}.",
    "stay in spawn {name}.",
    "back to spawn {name}.",
    "back to the lobby {name}.",
    "go back to training {name}.",
    "try an aim trainer {name}.",
    "plug in your mouse {name}.",
    "turn on your monitor {name}.",
    "was your monitor off {name}?",
    "play with one hand {name}?",
    "nice trackpad {name}.",
    "you play like a bot {name}.",
    "you aim like a stormtrooper {name}.",
    "you couldn't hit a barn {name}.",
    "you're allergic to aim {name}.",
    "you're allergic to winning {name}.",
    "you're free elo {name}.",
    "free elo {name}.",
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
    "ez.",
    "ez ez.",
    "ez kid.",
    "ez noob.",
    "ez noobs.",
    "ur bad.",
    "ur so bad.",
    "ur actually bad.",
    "cry noob.",
    "cry about it.",
    "cry more.",
    "cry harder.",
    "cry me a river.",
    "QQ.",
    "qq more.",
    "qq noob.",
    "pleb.",
    "pleb tier.",
    "scrub.",
    "scrub lord.",
    "bad kid.",
    "classic bad kid.",
    "L2P.",
    "l2p noob.",
    "learn to play.",
    "git gud.",
    "get rekt.",
    "get rekt kid.",
    "rekt.",
    "pwned.",
    "get pwned.",
    "owned.",
    "get owned.",
    "destroyed.",
    "get destroyed.",
    "get dunked on.",
    "dunked.",
    "get diffed.",
    "diffed.",
    "hold this L.",
    "L + ratio.",
    "ratio.",
    "get ratioed.",
    "stay free.",
    "too ez.",
    "so ez.",
    "that was ez.",
    "gg no re.",
    "no re.",
    "gg ez.",
    "gg go next.",
    "next noob.",
    "next scrub.",
    "wait, that was it?",
    "is that all?",
    "is that all you got?",
    "u mad?",
    "u mad bro?",
    "cope harder.",
    "seethe.",
    "malding.",
    "ragequit incoming.",
    "uninstall.",
    "uninstall already.",
    "delete the game.",
    "refund.",
    "bot.",
    "what a bot.",
    "walking L.",
    "free elo.",
    "free win.",
    "keep crying.",
    "stay bad.",
    "stay free, next.",
    "back to training.",
    "try an aim trainer.",
    "mouse plugged in?",
    "monitor on?",
    "scroll wheel warrior.",
    "trackpad warrior.",
    "stormtrooper aim.",
];

/// Short classic lines that define the trash-talk voice (ez / ur bad / cry noob / scrub ...).
/// Chosen often and picked pseudo-randomly so the iconic lines actually show up in matches
/// instead of being buried at the end of the big generic rotation.
const CORE_LINES: &[&str] = &[
    "ez.",
    "ez ez.",
    "ez kid.",
    "ez noob.",
    "ez noobs.",
    "ez clap.",
    "ez game.",
    "ez win.",
    "ez frag.",
    "ez pick.",
    "ez kill.",
    "ez ez {name}.",
    "ez {name}.",
    "ez kid, {name}.",
    "ez noob, {name}.",
    "ez clap, {name}.",
    "ez dodge, {name}.",
    "ez read, {name}.",
    "too easy, {name}.",
    "ur bad.",
    "ur bad, {name}.",
    "bad kid.",
    "bad kid, {name}.",
    "cry noob.",
    "cry noob, {name}.",
    "cry about it.",
    "cry more.",
    "cry harder.",
    "cry me a river, {name}.",
    "pleb.",
    "pleb, {name}.",
    "scrub.",
    "scrub, {name}.",
    "get rekt.",
    "get rekt, {name}.",
    "rekt.",
    "pwned.",
    "owned.",
    "destroyed.",
    "diffed.",
    "hold this L.",
    "L.",
    "L + ratio.",
    "stay free.",
    "u mad?",
    "cope.",
    "cope harder.",
    "seethe.",
    "malding.",
    "skill issue, {name}.",
    "skill issue.",
    "git gud.",
    "L2P.",
    "QQ.",
    "uninstall.",
    "delete the game.",
    "sit.",
    "sit down, {name}.",
    "next.",
    "free kill.",
    "gg no re.",
    "gg ez.",
    "no diff.",
    "zero diff.",
    "aim diff.",
    "one tap.",
    "free.",
    "so bad.",
    "so free.",
    "embarrassing, {name}.",
    "that was free, {name}.",
    "back to spawn, {name}.",
    "try again, {name}.",
    "stay mad, {name}.",
    "cope, {name}.",
    "get good, {name}.",
    "ur trash, {name}.",
    "ur awful, {name}.",
    "ez mode.",
    "easy farm.",
];

/// Deterministic integer mixer: `seq` still reproduces the same sequence in tests, but the
/// order is shuffled like a deck instead of walking the pool in table order.
fn mix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn pick_index(seq: u64, salt: u64, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    (mix64(seq ^ salt) as usize) % len
}

/// Rotating permutation index for small pools (headshot / crit lines): steps through every
/// entry once before repeating, instead of hash-mod, which can land on the same index for
/// several nearby `seq` values (headshots kept returning "got their bell rung").
fn cycle_index(seq: u64, salt: u64, len: usize) -> usize {
    if len <= 1 {
        return 0;
    }
    let n = len as u64;
    let gcd = |mut a: u64, mut b: u64| {
        while b != 0 {
            let t = a % b;
            a = b;
            b = t;
        }
        a
    };
    let mut step = 1 + (salt % (n - 1));
    while gcd(step, n) != 1 {
        step = (step % (n - 1)) + 1;
    }
    let offset = salt.rotate_left(17) % n;
    ((seq % n).wrapping_mul(step).wrapping_add(offset) % n) as usize
}

/// Folds common accented Latin characters to ASCII; other non-ASCII characters are dropped by
/// `ascii_clean`. TF2 chat is fine with Unicode, but community servers (e.g. UGC) run a
/// non-ASCII chat filter that blocks the whole message - trash talk names must stay pure ASCII.
fn fold_char(c: char) -> Option<char> {
    match c {
        '\u{2018}' | '\u{2019}' | '\u{02BC}' => Some('\''),
        '\u{201C}' | '\u{201D}' => Some('"'),
        '\u{2013}' | '\u{2014}' | '\u{2212}' => Some('-'),
        '\u{2026}' => Some('.'), // caller handles this as "...": see ascii_clean
        _ => {
            let lower = c.to_lowercase().next().unwrap_or(c);
            let r = match lower {
                '\u{00E0}' | '\u{00E1}' | '\u{00E2}' | '\u{00E3}' | '\u{00E4}' | '\u{00E5}' => 'a',
                '\u{00E7}' => 'c',
                '\u{00E8}' | '\u{00E9}' | '\u{00EA}' | '\u{00EB}' => 'e',
                '\u{00EC}' | '\u{00ED}' | '\u{00EE}' | '\u{00EF}' => 'i',
                '\u{00F1}' => 'n',
                '\u{00F2}' | '\u{00F3}' | '\u{00F4}' | '\u{00F5}' | '\u{00F6}' | '\u{00F8}' => 'o',
                '\u{00F9}' | '\u{00FA}' | '\u{00FB}' | '\u{00FC}' => 'u',
                '\u{00FD}' | '\u{00FF}' => 'y',
                '\u{00DF}' => 's',
                '\u{00E6}' => 'a',
                '\u{0153}' => 'o',
                _ => return None,
            };
            if c.is_uppercase() { Some(r.to_ascii_uppercase()) } else { Some(r) }
        }
    }
}

/// Cleans a player name / weapon for TF2 chat: keeps printable ASCII, folds accented Latin
/// letters, drops everything else (Cyrillic, CJK, symbols, emoji), collapses spaces.
/// Returns an empty string when nothing ASCII remains.
pub fn ascii_clean(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii() {
            if c.is_ascii_graphic() || c == ' ' {
                out.push(c);
            } else if c.is_whitespace() {
                out.push(' ');
            }
        } else if c == '\u{2026}' {
            out.push_str("...");
        } else if let Some(a) = fold_char(c) {
            out.push(a);
        }
    }
    // collapse runs of spaces, trim
    let collapsed: String = out.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
}

/// Player name for chat: keeps the full in-game name, including Unicode kaomoji/Cyrillic/CJK,
/// while dropping control characters and invisible/bidi/zero-width decorations and collapsing
/// whitespace. (The old `ascii_clean` path turned names like `(°ロ°)` into `()`; the full name
/// is what players actually see and type.)
pub fn chat_name(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let cp = c as u32;
        if c.is_control() {
            if c.is_whitespace() {
                out.push(' ');
            }
            continue;
        }
        if matches!(
            cp,
            0x200B..=0x200F
                | 0x202A..=0x202E
                | 0x2060..=0x206F
                | 0xFEFF
                | 0x00AD
                | 0x180E
                | 0xFE00..=0xFE0F
                | 0xE0000..=0xE007F
        ) {
            continue;
        }
        out.push(c);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// ASCII-safe fallback when a name has no ASCII characters left after cleaning.
fn safe_name(fallback: &str) -> &'static str {
    match fallback {
        "killer" => "someone",
        _ => "someone",
    }
}

/// Victim name for chat: full Unicode in-game name, normalized by `chat_name` (control and
/// invisible characters removed, whitespace collapsed). The whole name is kept whenever the
/// finished line fits TF2's 120-byte budget; only an exceptionally long name is shortened,
/// just enough to make the line fit (see `render`).
fn short_victim(victim: &str) -> String {
    let v = chat_name(victim);
    let v = v.trim();
    if v.is_empty() {
        safe_name("victim").to_string()
    } else {
        v.to_string()
    }
}

/// Cap a rendered chat line at 120 UTF-8 bytes (TF2's limit is 127; leave safety room), cutting
/// at a character boundary and appending `...`.
fn cap_120(s: String) -> String {
    if s.len() <= 120 {
        return s;
    }
    let mut out = String::new();
    for c in s.chars() {
        if out.len() + c.len_utf8() + 3 > 120 {
            break;
        }
        out.push(c);
    }
    out.push_str("...");
    out
}

/// Fill `{name}` / `{victim}` / `{v}` with at most `budget` UTF-8 bytes of the name.
fn take_name_bytes(name: &str, budget: usize) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if out.len() + c.len_utf8() > budget {
            break;
        }
        out.push(c);
    }
    out
}

/// Fills a template: `{name}` / `{victim}` / `{v}` become the victim's full cleaned name.
/// If the full name would push the line over 120 bytes, the name alone is shortened just
/// enough to fit; normal names (including decorated/Unicode names like `(°ロ°)` or
/// `[Clan] Long Name`) stay whole.
pub fn render(template: &str, victim: &str) -> String {
    let name = short_victim(victim);
    let fill = |n: &str| {
        template
            .replace("{name}", n)
            .replace("{victim}", n)
            .replace("{v}", n)
    };
    let full = fill(&name);
    if full.len() <= 120 {
        return full;
    }
    let overhead = template
        .replace("{name}", "")
        .replace("{victim}", "")
        .replace("{v}", "")
        .len();
    let budget = 120usize.saturating_sub(overhead + 3);
    let short = format!("{}...", take_name_bytes(&name, budget));
    cap_120(fill(short.trim()))
}

/// Returns the trash-talk line for kill number `seq`.
///
/// Headshots and crits always use their specific pools. Otherwise a weapon/class-specific
/// pool is used about half the time, the short classic `CORE_LINES` (ez / ur bad / cry noob ...)
/// about a third, and the large WITH_VICTIM/NO_VICTIM pool the rest. Picks are shuffled with
/// `seq` via `mix64` instead of walking the tables in order. `custom` replaces all of it.
pub fn line_for(victim: &str, style: KillStyle, seq: u64, custom: &[String]) -> String {
    let custom: Vec<&String> = custom.iter().filter(|l| !l.trim().is_empty()).collect();
    if !custom.is_empty() {
        let pick = custom[(seq as usize) % custom.len()];
        return render(pick, victim);
    }
    if seq == 0 {
        // First kill of the session keeps the original deterministic pick (also anchors tests).
        if style.headshot {
            return render(HEADSHOT_LINES[0], victim);
        }
        if style.crit {
            return render(CRIT_LINES[0], victim);
        }
        if let Some(pool) = weapon_pool(style.weapon) {
            return render(pool[0], victim);
        }
        if let Some(cls) = style.class {
            if let Some((_, pool)) = CLASS_LINES.iter().find(|(c, _)| *c == cls) {
                return render(pool[0], victim);
            }
        }
        return render(WITH_VICTIM[0], victim);
    }
    if style.headshot {
        return render(HEADSHOT_LINES[cycle_index(seq, 0x51ED_270B, HEADSHOT_LINES.len())], victim);
    }
    if style.crit {
        return render(CRIT_LINES[cycle_index(seq, 0xC2B2_AE3D, CRIT_LINES.len())], victim);
    }
    let ctx_pool: Option<&'static [&'static str]> = weapon_pool(style.weapon).or_else(|| {
        style
            .class
            .and_then(|cls| CLASS_LINES.iter().find(|(c, _)| *c == cls).map(|(_, p)| *p))
    });
    if let Some(pool) = ctx_pool {
        if mix64(seq ^ 0xA076_1D64_78BD_642F) % 100 < 50 {
            return render(pool[pick_index(seq, 0xE703_7ED1_A0B4_28DB, pool.len())], victim);
        }
    }
    let core_chance = if ctx_pool.is_some() { 32 } else { 62 };
    if mix64(seq ^ 0x8EBC_6AF0_9C88_C6E3) % 100 < core_chance {
        return render(CORE_LINES[pick_index(seq, 0x5899_65CD_3A9C_2B4B, CORE_LINES.len())], victim);
    }
    let total = WITH_VICTIM.len() + NO_VICTIM.len();
    let pick = pick_index(seq, 0x1D8E_4E27_C47D_124F, total);
    if pick < WITH_VICTIM.len() {
        render(WITH_VICTIM[pick], victim)
    } else {
        NO_VICTIM[pick - WITH_VICTIM.len()].to_string()
    }
}

/// Weapons that kill in one shot (headshot-capable) - the "one shot" half of the group trigger.
const ONE_SHOT_WEAPONS: &[&str] = &[
    "sniperrifle", "sniper_rifle", "the_classic", "huntsman", "tf_projectile_arrow", "arrow",
    "ambassador", "market_gardener",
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
    let v = chat_name(victim);
    let v = v.trim();
    if v.is_empty() {
        return safe_name("victim").to_string();
    }
    if v.chars().count() <= max {
        v.to_string()
    } else {
        let mut s: String = v.chars().take(max.saturating_sub(3)).collect();
        s.push_str("...");
        s.trim().to_string()
    }
}

/// Renders a group trash-talk line for a burst of kills. ASCII only.
/// `crit_like` = at least one kill in the burst was a crit or a one-shot; `seq` rotates the pool.
pub fn burst_line(victims: &[&str], crit_like: bool, seq: u64) -> String {
    let n = victims.len();
    let pool: &[&str] = if n >= 3 && crit_like { GROUP_CRIT } else { GROUP_GENERIC };
    let t = pool[(seq as usize) % pool.len()];
    let fit = |max: usize| -> String {
        let names: Vec<String> = victims
            .iter()
            .take(4)
            .map(|v| if max == 0 { short_victim(v) } else { short_name(v, max) })
            .collect();
        let mut joined = names.join(", ");
        if n > 4 {
            joined.push_str(&format!(" +{}", n - 4));
        }
        t.replace("{names}", &joined).replace("{n}", &n.to_string())
    };
    // Prefer the full names; only fall back to short (12-char) names if four full names
    // cannot fit in one chat line.
    let full = fit(0);
    if full.len() <= 120 {
        full
    } else {
        cap_120(fit(12))
    }
}

/// Domination trash-talk templates: `{name}` = the victim you just dominated (4 unanswered
/// kills on the same victim, TF2's own domination rule).
const DOMINATION_LINES: &[&str] = &[
    "domination on {name}. that's 4. sit down.",
    "{name} is dominated. 4 unanswered. no excuse.",
    "4 kills on {name}. you're mine now.",
    "dominated {name}. someone check on them.",
    "{name} just got dominated. gg go next.",
    "{name} is officially my property now.",
    "domination complete: {name}. 4-0.",
    "{name} got dominated. no notes needed.",
    "that's a domination on {name}. accept it.",
    "{name} couldn't answer 4 times. dominated.",
    "call the scorekeeper: {name} is dominated.",
    "dominating {name}. that's a lifestyle now.",
    "{name} is my personal farm. 4 straight.",
    "4 in a row on {name}. domination certified.",
    "look up, {name}. you're dominated.",
    "{name} is dominated. 4 times over.",
    "{name} has left the conversation. dominated.",
    "dominated {name}. that's not a phase.",
    "{name} got outclassed 4 to nothing. dominated.",
    "domination on {name}. ruthless.",
    "another one: {name} is dominated.",
    "{name} just learned what domination means.",
    "4 clean kills on {name}. that's a domination.",
    "{name} is dominated. try walking faster.",
    "dominated {name} without breaking a sweat.",
    "{name} can't answer the bell anymore. dominated.",
    "domination on {name}. the killfeed speaks.",
    "{name} ate 4. that's domination.",
    "{name}: dominated. thanks for coming.",
    "4 on {name}. call it a domination.",
    "dominated {name}. better luck next respawn.",
    "{name} got sent back 4 times. dominated.",
    "domination clocked on {name}. clean.",
    "{name} is dominated. skill issue, not lag.",
    "4 unanswered on {name}. domination. simple.",
    "{name} is done. dominated. next target.",
    "dominated {name}. zero rebuttals given.",
    "{name} got owned 4 times straight. dominated.",
    "domination: {name}. case closed.",
    "that's 4 unanswered on {name}. domination.",
    "{name} is dominated and it wasn't close.",
    "{name} got a front row seat to domination.",
    "dominated {name}. that's the whole story.",
    "{name} is my turf. dominated.",
    "four rounds on {name}. owned and dominated.",
    "{name} didn't stand a chance. dominated.",
    "domination on {name}. too easy.",
    "{name} is dominated. proof is in the killfeed.",
    "{name}: dominated. moving on.",
    "{name} just got dominated. read the room.",
    "dominated {name}. not even mad, just better.",
    "{name} needs a new hobby. dominated.",
    "domination on {name}. the streak says hi.",
    "{name} got wrecked 4 times. dominated.",
    "{name} is dominated. someone call a medic.",
    "dominated {name}. the respawn timer knows me.",
    "{name} is done being a problem. dominated.",
    "4 unanswered on {name}. domination, plain and simple.",
    "{name} can't stop dying to me. dominated.",
    "domination: {name}. 4 and oh.",
    "{name} got dominated. zero notes.",
    "{name} is dominated. you can stop trying.",
    "dominated {name}. that's what 4 in a row looks like.",
    "{name} is dominated. deserved.",
    "domination on {name}, served 4 times.",
    "{name} is officially dominated. congrats to me.",
    "4 unanswered kills on {name}: domination.",
    "dominated {name}. here to ruin your session.",
    "{name} got dominated. no hard feelings.",
    "{name} is dominated. next.",
    "domination on {name}. 4 unanswered, 0 excuses.",
];

/// Revenge trash-talk templates: `{name}` = the former dominator you just killed.
const REVENGE_LINES: &[&str] = &[
    "revenge on {name}. domination cancelled.",
    "{name} was dominating me. not anymore.",
    "{name}'s domination is over. you're welcome.",
    "revenge: {name} is back to nobody.",
    "{name} thought they owned me. cute.",
    "domination broken. {name}, it's over.",
    "{name} got their revenge served cold by me.",
    "revenge on {name}. tab closed.",
    "{name} isn't dominating anyone anymore.",
    "that's revenge on {name}. dominance revoked.",
    "{name} lost their trophy. revenge.",
    "revenge on {name}. 4 kills means nothing now.",
    "{name}, your domination has been cancelled.",
    "revenge served. {name} can sit back down.",
    "{name} had a streak on me. had.",
    "revenge on {name}. the debt is paid.",
    "{name} is no longer my problem. revenge.",
    "domination ended: {name} got caught slipping.",
    "{name} said they dominated me. i disagree.",
    "revenge on {name}. check the killfeed.",
    "{name} lost the bragging rights. revenge.",
    "one kill is all it takes: {name}, revenge.",
    "{name}'s little domination era is finished.",
    "revenge on {name}. perfectly balanced.",
];

/// Picks and renders a domination trash-talk line for `victim` (`seq` rotates the pool).
/// Output is ASCII only and stays within TF2's chat budget.
pub fn domination_line(victim: &str, seq: u64) -> String {
    let pool = DOMINATION_LINES;
    cap_120(render(pool[(seq as usize) % pool.len()], victim))
}

/// Picks and renders a revenge trash-talk line for `victim` (the former dominator).
pub fn revenge_line(victim: &str, seq: u64) -> String {
    let pool = REVENGE_LINES;
    cap_120(render(pool[(seq as usize) % pool.len()], victim))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(class: Option<&'static str>) -> KillStyle<'static> {
        KillStyle { weapon: "", class, crit: false, headshot: false }
    }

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
    fn smg_is_not_sniper_and_classic_is() {
        assert_eq!(weapon_class("smg"), None);
        assert_eq!(weapon_class("the_classic"), Some("sniper"));
        assert_eq!(weapon_class("sniperrifle"), Some("sniper"));
        assert!(is_headshot_weapon("sniperrifle") && is_headshot_weapon("the_classic") && is_headshot_weapon("tf_projectile_arrow"));
        assert!(!is_headshot_weapon("smg") && !is_headshot_weapon("scattergun"));
    }

    #[test]
    fn class_lines_use_the_victim_name() {
        // seq 0 is even -> class pool when a class is known
        let l = line_for("Bob", plain(Some("sniper")), 0, &[]);
        assert!(l.contains("Bob"), "{l}");
        assert!(
            l.to_lowercase().contains("sniped")
                || l.to_lowercase().contains("scope")
                || l.to_lowercase().contains("picked off")
                || l.to_lowercase().contains("click")
                || l.to_lowercase().contains("ranged")
                || l.to_lowercase().contains("bodied"),
            "{l}"
        );
        // body-shot sniper lines must not claim a headshot
        assert!(!l.to_lowercase().contains("headshot") && !l.to_lowercase().contains("zigzag"), "{l}");
        // later kills are shuffled across the class, core and generic pools
        let g = line_for("Bob", plain(Some("sniper")), 1, &[]);
        assert!(!g.is_empty() && g.is_ascii(), "{g}");
        let mut saw_core = false;
        for s in 1..200u64 {
            let l = line_for("Bob", plain(Some("sniper")), s, &[]);
            if CORE_LINES.iter().any(|t| render(t, "Bob") == l) {
                saw_core = true;
                break;
            }
        }
        assert!(saw_core, "CORE_LINES (ez / ur bad ...) should appear in the rotation");
    }

    #[test]
    fn headshot_lines_only_for_real_headshots() {
        let hs_style = KillStyle { weapon: "sniperrifle", class: Some("sniper"), crit: true, headshot: true };
        let hs = line_for("Bob", hs_style, 0, &[]);
        assert!(
            hs.to_lowercase().contains("head")
                || hs.to_lowercase().contains("zigzag")
                || hs.to_lowercase().contains("one shot")
                || hs.to_lowercase().contains("domed")
                || hs.to_lowercase().contains("strafe")
                || hs.to_lowercase().contains("stood still")
                || hs.to_lowercase().contains("bell")
                || hs.to_lowercase().contains("click"),
            "{hs}"
        );
        let body_style = KillStyle { weapon: "sniperrifle", class: Some("sniper"), crit: false, headshot: false };
        let body = line_for("Bob", body_style, 0, &[]);
        assert!(!body.to_lowercase().contains("headshot") && !body.to_lowercase().contains("domed") && !body.to_lowercase().contains("zigzag") && !body.to_lowercase().contains("head"), "{body}");
    }

    #[test]
    fn headshot_pool_cycles_all_lines_without_repeating() {
        let hs_style = KillStyle { weapon: "sniperrifle", class: Some("sniper"), crit: true, headshot: true };
        let mut seen = std::collections::HashSet::new();
        for seq in 1..=HEADSHOT_LINES.len() as u64 {
            seen.insert(line_for("Bob", hs_style, seq, &[]));
        }
        assert_eq!(seen.len(), HEADSHOT_LINES.len(), "every headshot line should appear once per cycle: {seen:?}");
        let crit_style = KillStyle { weapon: "scattergun", class: Some("scout"), crit: true, headshot: false };
        let mut crit_seen = std::collections::HashSet::new();
        for seq in 1..=CRIT_LINES.len() as u64 {
            crit_seen.insert(line_for("Bob", crit_style, seq, &[]));
        }
        assert_eq!(crit_seen.len(), CRIT_LINES.len(), "every crit line should appear once per cycle");
    }

    #[test]
    fn crit_lines_for_non_headshot_crits() {
        let crit_style = KillStyle { weapon: "scattergun", class: Some("scout"), crit: true, headshot: false };
        let l = line_for("Bob", crit_style, 0, &[]);
        assert!(l.to_lowercase().contains("crit"), "{l}");
        let rocket_crit = KillStyle { weapon: "tf_projectile_rocket", class: Some("soldier"), crit: true, headshot: false };
        let l2 = line_for("Bob", rocket_crit, 0, &[]);
        assert!(l2.to_lowercase().contains("crit"), "{l2}");
    }

    #[test]
    fn weapon_specific_pools() {
        // market gardener
        let mg = KillStyle { weapon: "market_gardener", class: Some("soldier"), crit: false, headshot: false };
        let l = line_for("Bob", mg, 0, &[]);
        assert!(l.to_lowercase().contains("bob"), "{l}");
        assert!(weapon_pool("market_gardener").unwrap().iter().any(|t| render(t, "Bob") == l), "{l}");
        // sentry levels
        assert!(weapon_pool("obj_sentrygun3").is_some());
        assert!(weapon_pool("obj_minisentry").is_some());
        // sticky pipes come before plain pipes (longer token first)
        assert_eq!(weapon_pool("tf_projectile_pipe_remote").unwrap()[0], "{name} stepped on a sticky.");
        assert_eq!(weapon_pool("tf_projectile_pipe").unwrap()[0], "{name} found my pipe.");
        // knife -> backstab lines
        let kn = KillStyle { weapon: "knife", class: Some("spy"), crit: false, headshot: false };
        let l = line_for("Bob", kn, 0, &[]);
        assert!(l.to_lowercase().contains("back") || l.to_lowercase().contains("stab") || l.to_lowercase().contains("knife") || l.to_lowercase().contains("spine") || l.to_lowercase().contains("shank") || l.to_lowercase().contains("spycheck"), "{l}");
        // pan
        assert!(weapon_pool("fryingpan").is_some());
        // unknown weapon falls through to class / generic
        assert!(weapon_pool("some_unknown_gun").is_none());
    }

    #[test]
    fn custom_lines_override_pools() {
        let custom = vec!["get clapped {name}".to_string(), "ez {name}, ez".to_string()];
        let st = KillStyle { weapon: "knife", class: Some("spy"), crit: true, headshot: true };
        assert_eq!(line_for("Bob", st, 0, &custom), "get clapped Bob");
        assert_eq!(line_for("Bob", st, 1, &custom), "ez Bob, ez");
        assert_eq!(line_for("Bob", st, 2, &custom), "get clapped Bob");
    }

    #[test]
    fn renders_all_placeholders() {
        assert_eq!(render("hi {name} / {victim} / {v}", "Bob"), "hi Bob / Bob / Bob");
    }

    #[test]
    fn lines_rotate_and_fill_victim() {
        let a = line_for("Bob", plain(None), 0, &[]);
        assert!(a.contains("Bob"), "{a}");
        let mut seen = std::collections::HashSet::new();
        for i in 0..(WITH_VICTIM.len() + NO_VICTIM.len()) as u64 {
            let l = line_for("SomeLongVictimNameHere", plain(None), i, &[]);
            assert!(l.chars().count() <= 100, "too long: {l}");
            seen.insert(l.clone());
        }
        assert!(seen.len() >= 35, "expected varied lines, got {}", seen.len());
        for (_, pool) in CLASS_LINES {
            for t in *pool {
                let l = render(t, "SomeLongVictimNameHere");
                assert!(l.chars().count() <= 100, "too long: {l}");
                assert!(l.is_ascii(), "non-ascii template: {l}");
            }
        }
        let mut saw_core = false;
        let mut saw_context = false;
        for i in 1..80u64 {
            let l = line_for("SomeLongVictimNameHere", plain(Some("sniper")), i, &[]);
            assert!(l.chars().count() <= 100, "too long: {l}");
            let needle = l.replace(", SomeLongVictimNa...", "").replace(", SomeLongVictimNa...", "");
            let _ = needle;
            if CORE_LINES.iter().any(|t| render(t, "SomeLongVictimNameHere") == l) {
                saw_core = true;
            }
            if CLASS_LINES.iter().any(|(c, p)| *c == "sniper" && p.iter().any(|t| render(t, "SomeLongVictimNameHere") == l)) {
                saw_context = true;
            }
        }
        assert!(saw_core && saw_context, "expected both core and class pools in the rotation");
        for (_, pool) in WEAPON_LINES {
            for t in *pool {
                let l = render(t, "SomeLongVictimNameHere");
                assert!(l.chars().count() <= 100, "too long: {l}");
                assert!(l.is_ascii(), "non-ascii template: {l}");
            }
        }
        for t in CRIT_LINES.iter().chain(HEADSHOT_LINES.iter()) {
            let l = render(t, "SomeLongVictimNameHere");
            assert!(l.chars().count() <= 100, "too long: {l}");
            assert!(l.is_ascii(), "non-ascii template: {l}");
        }
    }

    #[test]
    fn full_victim_name_is_kept_when_it_fits() {
        let name = "[Chud] Morbidly A Beast";
        let l = line_for(name, plain(None), 0, &[]);
        assert!(l.contains(name), "full victim name must be kept: {l}");
        assert!(l.chars().count() <= 120, "{l}");
        assert!(l.is_ascii(), "{l}");
    }

    #[test]
    fn only_an_overflowing_long_victim_is_shortened() {
        let huge = "A_Very_Long_Player_Name_That_Keeps_Going_And_Going_And_Going_And_Going_And_Going_And_Going_And_Going_And_Going_On";
        let l = line_for(huge, plain(None), 0, &[]);
        assert!(l.chars().count() <= 120, "{l}");
        assert!(l.contains("..."));
        assert!(l.is_ascii(), "{l}");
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
                assert!(l.is_ascii(), "non-ascii: {l}");
            }
        }
    }

    #[test]
    fn unicode_names_are_preserved_without_invisible_chars() {
        let names = ["☃", "♃", "†bullseyeツ", "(°ロ°)", "бонпари кошмарик", "VERY EVIL CAT!!! [Kikko]", "José Ünïcode"];
        let styles = [
            KillStyle { weapon: "market_gardener", class: Some("soldier"), crit: false, headshot: false },
            KillStyle { weapon: "sniperrifle", class: Some("sniper"), crit: true, headshot: true },
            KillStyle { weapon: "scattergun", class: Some("scout"), crit: true, headshot: false },
            KillStyle { weapon: "knife", class: Some("spy"), crit: false, headshot: false },
            plain(None),
        ];
        for nm in names {
            for st in styles {
                for seq in 0..40u64 {
                    let a = line_for(nm, st, seq, &[]);
                    assert!(a.len() <= 120, "over byte budget for {nm}: {a}");
                    assert!(!a.trim().is_empty());
                    assert!(!a.chars().any(|c| c.is_control()), "control char in {a}");
                }
            }
            let b = death_style_render(nm);
            assert!(!b.trim().is_empty());
        }
        // The old ascii_clean path turned a kaomoji-only name into "()"; the chat path keeps it.
        let kaomoji = "(°ロ°)";
        let l = line_for(kaomoji, plain(None), 0, &[]);
        assert!(l.contains(kaomoji), "full kaomoji name must be kept: {l}");
        assert_eq!(ascii_clean("José Ünïcode"), "Jose Unicode");
        assert_eq!(ascii_clean("♃"), "");
        assert_eq!(ascii_clean("†bullseyeツ"), "bullseye");
    }

    fn death_style_render(nm: &str) -> String {
        let n = chat_name(nm);
        if n.is_empty() { "someone".to_string() } else { n }
    }

    #[test]
    fn invisible_decorations_removed_but_unicode_kept() {
        for nm in ["a\u{200B}b", "A\u{FEFF}B"] {
            let l = line_for(nm, plain(None), 0, &[]);
            assert!(!l.contains('\u{200B}') && !l.contains('\u{FEFF}'), "{l}");
            assert!(l.contains("ab") || l.contains("AB"), "{l}");
        }
        let l = line_for("ｆｕｌｌｗｉｄｔｈ", plain(None), 0, &[]);
        assert!(l.contains("ｆｕｌｌｗｉｄｔｈ"), "fullwidth name should be kept: {l}");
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

    #[test]
    fn force_a_nature_killfeed_token_uses_fan_pool() {
        // Force-a-Nature's console token is `force_a_nature`; `pep_pistol` is the
        // Pretty Boy's Pocket Pistol and must NOT share the FaN pool.
        let p = weapon_pool("force_a_nature").expect("force_a_nature maps to a weapon pool");
        assert!(p.iter().any(|l| l.contains("pushed off the planet")), "{:?}", p);
        let pocket = weapon_pool("pep_pistol").expect("pep_pistol maps to its own weapon pool");
        assert_ne!(p, pocket);
        assert!(pocket.iter().any(|l| l.contains("pocket pistol")), "{:?}", pocket);
        let l = line_for(
            "Bob",
            KillStyle { weapon: "force_a_nature", class: Some("scout"), crit: false, headshot: false },
            0,
            &[],
        );
        assert!(l.contains("planet") || l.contains("FaN") || l.contains("launched") || l.contains("flung") || l.contains("flying"), "{l}");
        let l2 = line_for(
            "Bob",
            KillStyle { weapon: "pep_pistol", class: Some("scout"), crit: false, headshot: false },
            0,
            &[],
        );
        assert!(l2.to_lowercase().contains("pocket"), "{l2}");
        let scout = CLASS_LINES.iter().find(|(c, _)| *c == "scout").unwrap().1;
        for t in scout {
            let low = t.to_lowercase();
            assert!(!low.contains("soda popper") && !low.contains("pocket pistol") && !low.contains("force-a-nature"), "class pool names a specific unlock: {t}");
        }
    }

    #[test]
    fn console_weapon_tokens_map_to_the_right_class() {
        // Researched from items_game.txt (item_logname/item_class), tf/console.log kill
        // lines and client.dll class names. Every token below has a unique killer class
        // (or deliberately none when the weapon is all-class / ambiguous).
        let cases: &[(&str, Option<&str>)] = &[
            ("pep_pistol", Some("scout")),         // Pretty Boy's Pocket Pistol (NOT Force-a-Nature)
            ("force_a_nature", Some("scout")),
            ("soda_popper", Some("scout")),
            ("pep_brawlerblaster", Some("scout")), // Baby Face's Blaster
            ("shortstop", Some("scout")),
            ("scattergun", Some("scout")),
            ("rocketlauncher_directhit", Some("soldier")), // The Direct Hit
            ("quake_rl", Some("soldier")),         // The Original
            ("airstrike", Some("soldier")),
            ("dumpster_device", Some("soldier")),  // Beggar's Bazooka
            ("disciplinary_action", Some("soldier")),
            ("unique_pickaxe_escape", Some("soldier")), // Escape Plan
            ("shotgun_soldier", Some("soldier")),
            ("shotgun_primary", Some("engineer")),
            ("shotgun_pyro", Some("pyro")),
            ("shotgun_hwg", Some("heavy")),
            ("flamethrower", Some("pyro")),
            ("deflect_rocket", Some("pyro")),
            ("dragons_fury_bonus", Some("pyro")),
            ("syringegun_medic", Some("medic")),
            // SMG is Sniper's secondary, but the sniper class pool is rifle-flavoured
            // ("sniped from across the map") so it stays unmapped by design.
            ("smg", None),
            ("long_heatmaker", Some("heavy")),
            ("awper_hand", Some("sniper")),
            ("pro_rifle", Some("sniper")),         // Hitman's Heatmaker
            ("nessieclub", Some("demoman")),
            ("battleaxe", Some("demoman")),        // Scotsman's Skullcutter (must not match scout "bat")
            ("splendid_screen", Some("demoman")),
            ("wrangler_kill", Some("engineer")),
            ("robot_arm_combo_kill", Some("engineer")),
            ("taunt_heavy", Some("heavy")),
            ("ball", Some("scout")),
            // Known tokens with no single killer class: must return None, not a guess.
            ("world", None),
            ("bleed_kill", None),
            ("player", None),
            ("pistol", None),                      // scout + engineer
            ("fryingpan", None),                   // all-class
            ("demokatana", None),                  // demoman + soldier
        ];
        for (tok, want) in cases {
            assert_eq!(weapon_class(tok), *want, "token {tok}");
        }
        // Tokens absent from the table still use the legacy substring guesser.
        assert_eq!(weapon_class("tf_projectile_pipe_remote"), Some("demoman"));
        assert_eq!(weapon_class("mkb42_unknown_token"), None);
    }

    #[test]
    fn domination_and_revenge_pools_are_ascii_and_rotate() {
        assert!(DOMINATION_LINES.len() >= 60, "domination pool too small");
        assert!(REVENGE_LINES.len() >= 20, "revenge pool too small");
        for t in DOMINATION_LINES.iter().chain(REVENGE_LINES.iter()) {
            assert!(t.is_ascii(), "non-ascii template: {t}");
            assert!(t.contains("{name}"), "template without {{name}}: {t}");
            let line = render(t, "SomeLongVictimNameHere");
            assert!(line.is_ascii(), "{line}");
            assert!(line.chars().count() <= 120, "{line}");
            // unicode victim names are preserved in full (within the byte budget)
            let l2 = render(t, "♃†курица");
            assert!(l2.contains("♃†курица"), "{l2}");
            assert!(l2.len() <= 120, "{l2}");
        }
        let a = domination_line("VictimOne", 0);
        let b = domination_line("VictimOne", 1);
        assert_ne!(a, b);
        assert!(a.contains("VictimOne"));
        let r1 = revenge_line("Bully", 0);
        assert!(r1.contains("Bully"));
    }
}
