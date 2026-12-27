//! Auto death excuses: reads TF2 killfeed lines from console.log and, when the local player is
//! the victim, posts a creative excuse automatically. Offline, deterministic rotation.
//!
//! Killfeed line format: `Killer killed Victim with weapon. (crit)`.
//! For death excuses `{name}` is the KILLER's name, `{weapon}` the weapon token tidied for chat
//! (`market_gardener` -> `market gardener`, `tf_projectile_rocket` -> `rocket`), also `{killer}`
//! and `{v}` alias `{name}`.

use crate::trashtalk::{parse_kill, Kill};

/// Tidies a killfeed weapon token for chat: strips `tf_projectile_`, swaps underscores for spaces.
pub fn tidy_weapon(weapon: &str) -> String {
    let w = weapon.trim().trim_end_matches('.');
    let w = w.strip_prefix("tf_projectile_").unwrap_or(w);
    let w = w.replace('_', " ");
    if w.is_empty() {
        "mystery".to_string()
    } else {
        w
    }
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

/// Killer name for chat: full Unicode in-game name via `trashtalk::chat_name` (control and
/// invisible decorations removed, whitespace collapsed). The full name is kept whenever the
/// finished line fits; only an overflowing line shortens the name, just enough to fit.
fn short_killer(killer: &str) -> String {
    let v = crate::trashtalk::chat_name(killer);
    let v = v.trim();
    if v.is_empty() {
        "someone".to_string()
    } else {
        v.to_string()
    }
}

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

/// Fills a template: `{name}` / `{killer}` / `{v}` = killer's full Unicode name, `{weapon}` =
/// tidy weapon. Full names stay whole unless the rendered line would exceed 120 bytes.
pub fn render(template: &str, killer: &str, weapon: &str) -> String {
    let name = short_killer(killer);
    let w = tidy_weapon(weapon);
    let fill = |n: &str| {
        template
            .replace("{name}", n)
            .replace("{killer}", n)
            .replace("{v}", n)
            .replace("{weapon}", &w)
    };
    let full = fill(&name);
    if full.len() <= 120 {
        return full;
    }
    let overhead = template
        .replace("{name}", "")
        .replace("{killer}", "")
        .replace("{v}", "")
        .replace("{weapon}", &w)
        .len();
    let budget = 120usize.saturating_sub(overhead + 3);
    let short = format!("{}...", take_name_bytes(&name, budget));
    cap_120(fill(short.trim()))
}

/// Built-in death-excuse templates. `{name}` = the player who killed you.
const LINES: &[&str] = &[
    // the classics
    "{name}, y-y-you're hacking!",
    "CAN YOU PLEASE KICK {name} HES CHEATING",
    "REPORT {name} FOR AIMBOT",
    "THIS SERVER IS RIGGED",
    "{name} is using wallhacks, obviously",
    "everyone report {name}, they didn't even say sorry",
    "kick {name}, they're using two hands",
    "{name} is literally spinbotting",
    "call the police, {name} just killed me",
    "{name} is hacking! ...probably",
    // lag / connection excuses
    "lag. definitely lag.",
    "my ping spiked to 900 right as {name} showed up",
    "I had 400 ping, that doesn't count",
    "my mouse disconnected, I swear",
    "my keyboard died mid-fight",
    "I was lagging so hard I saw the future and still lost",
    "packet loss. that's my story.",
    "the server lagged, not me",
    "I was rubber-banding, {name} just stood there",
    "my internet blinked",
    // real-life interruptions
    "my cat walked on the keyboard",
    "my mom called me",
    "I was eating, {name} picked on a hungry player",
    "I was drinking water, no fair",
    "my dog barked and I jumped",
    "who moved my chair?",
    "I was typing in chat",
    "I was reading chat, {name} is a chat sniper",
    "sorry, I was alt-tabbed",
    "my phone rang mid-fight",
    "I sneezed, {name} got lucky",
    "I blinked and {name} killed me",
    "I was scratching my nose",
    "I dropped my mouse",
    "my hand slipped",
    // skill / aim excuses
    "my crosshair was off",
    "I wasn't even trying",
    "I was warming up, {name} tried so hard",
    "my sensitivity was wrong",
    "I was practising, you're welcome {name}",
    "that was a lucky shot, {name}",
    "{name} got lucky, won't happen twice",
    "I was going easy on {name}",
    "I panicked",
    "I misclicked",
    "my muscle memory betrayed me",
    "{name} only won because I missed",
    "my aim assist is broken",
    "I swear I hit {name} first",
    // crit / game mechanics excuses
    "of course it was a crit",
    "random crits aren't skill, {name}",
    "crit. naturally. {name} crit me.",
    "{name} only wins with crits",
    "that crit was rigged",
    "who gave {name} a crit?",
    "{name} killed me with a {weapon}? embarrassing for them",
    "killed by a {weapon}, I need to lie down",
    "a {weapon}? really {name}?",
    "I was killed by a {weapon}, I'm telling my mom",
    "{weapon} diff. that's all I'm saying",
    // TF2 flavour
    "I forgot I was on fire",
    "I thought I had a medic",
    "where is my team??",
    "I was pushing the cart alone",
    "I was capping the point solo, thanks team",
    "I was dead-ringer-ing, wait no I wasn't",
    "my cloak ran out right then",
    "my sentry was down, {name} got a freebie",
    "I was looking for the dispenser",
    "I was tabbed looking at the scoreboard",
    "I thought {name} was a teammate",
    "{name} was disguised as a teammate, that's cheating",
    "I was reloading!",
    "I was out of rockets",
    "my sticky trap failed me",
    "I forgot to switch weapons",
    "my uber ran out, {name} waited it out",
    "my rocket jumped the wrong way",
    "I backstabbed the air, honest",
    "I was eating a sandvich, {name} interrupted lunch",
    "I was mid-tab-in",
    "I let {name} win, charity",
    // all-caps / dramatic ones
    "{name} IS A BOSS FIGHT AND I WASN'T READY",
    "BANNED {name} FOR CHEATING, NOT FAIR",
    "{name} IS TOO GOOD, KICK HIM FOR UNFAIRNESS",
    "REFUND MY HARD-EARNED HEALTH",
    "NOT FAIR, {name} USED A WEAPON",
    "HELP, {name} IS TOO SWEATY",
    "I DEMAND A REMATCH, {name} PROBABLY CHEATED",
    // playful one-liners
    "I was just letting {name} feel good about themselves",
    "I was doing {name} a favour",
    "{name} needed that, they've been having a hard time",
    "you're welcome for the free kill, {name}",
    "that one's on the house, {name}",
    "I was bored anyway",
    "I meant to do that",
    "that was a tactical death",
    "I threw myself at you on purpose, {name}",
    "I was respawn testing",
    "{name} won the battle, not the war",
    "enjoy your kill, {name}, it's your only one",
    "I was cosplaying as a corpse",
    "I died the way I lived: confused",
    "I saw {name} coming and everything",
    "I was checking my loadout",
    "I was actually looking at my inventory",
    "my brain disconnected for a second",
    "I sneezed and my mouse moved",
    "I was busy doing math",
    "I was thinking about lunch",
    "I was trying to remember what I was doing",
    "my favourite streamer said to never look behind, I looked",
    "I got distracted by my own rocket",
    "I was complimenting my own shot",
    "I heard something and looked away",
    "I was checking the scoreboard, {name} should be ashamed",
    "I was fixing my hat",
    "I was posing for a screenshot",
    "the killfeed distracted me",
    "I was looking at the killfeed, you're in it now {name}",
    "I was waiting for respawn anyway",
    "I was practising my ragdoll",
    "I was trying to land somewhere stylish",
    "I flew into that one by choice",
    "gravity has it out for me",
    "physics is broken in this game",
    "my chair squeaked and I flinched",
    "I was reading the patch notes",
    "I was watching the objective",
    "I was listening to music",
    "I forgot to move",
    "I stood up to stretch",
    "I was reaching for a snack",
    "my hand was on the wrong side of the keyboard",
    "{name} should thank me for the free kill",
    "I was trying a new strategy, it failed",
    "I was testing gravity, it works",
    "that was simulation lag",
    "I was so confused I stopped moving",
    "I was admiring {name}'s hat",
    "I was thinking too hard",
    "my mouse was out of battery",
    "I was trying to switch classes and it went wrong",
    "I saw the shot and let it happen",
    "I was about to win too",
    "I was just leaving anyway",
    "{name} didn't beat me, the floor did",
    "that was a warm-up round",
    "I was on my phone",
    "I was checking if my mic was on",
    "I was reading what {name} typed",
    "I was replying to {name}, then got killed by {name}",
    "I wasn't ready, best of three?",
    "I thought it was spawn protection",
    "I thought I was on the other team",
    "I was pretending to be an npc",
    "I was mid-sentence in chat",
    "I was thinking about a sandwich",
    "I was mid-yawn",
    "my aim was on holiday",
    "I sneezed on my mouse",
    "I was busy being a spy (incorrectly)",
    "I was doing a bit",
    "that was a rehearsal",
    "I was letting the plot thicken",
    "I was trying to lose with style",
    "{name} is on my list now",
    "I was distracted by the engine noise",
    "the map did this to me",
    "I was staring at a wall",
    "I was trying to jump a gap",
    "I was 1 hp and didn't know it",
    "I thought I had 200 hp, turns out 2",
    "I misread the situation",
    "{name} caught me in a bad build",
    "I was thinking about dinner",
    "I was doing my taxes in my head",
    "I was waiting for the boop",
    "I was hoping it was friendly fire",
    "I was admiring the explosion",
    "I was checking my connection",
    "I was trying to type something clever and forgot",
];

/// Returns the death-excuse line for death number `seq` (deterministic rotation).
/// `custom` (one line per entry, `{name}` / `{weapon}` supported) replaces the built-in pool.
pub fn line_for(killer: &str, weapon: &str, seq: u64, custom: &[String]) -> String {
    let custom: Vec<&String> = custom.iter().filter(|l| !l.trim().is_empty()).collect();
    if !custom.is_empty() {
        let pick = custom[(seq as usize) % custom.len()];
        return render(pick, killer, weapon);
    }
    let pick = LINES[(seq as usize) % LINES.len()];
    render(pick, killer, weapon)
}

/// Parses a killfeed line only to check whether the local player died; returns (killer, weapon).
pub fn death_of(line: &str, own_name: &str) -> Option<Kill> {
    let k = parse_kill(line)?;
    let own = strip_decor(own_name);
    if !own.is_empty() && strip_decor(&k.victim).to_lowercase() == own.to_lowercase() {
        Some(k)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidy_weapon_names() {
        assert_eq!(tidy_weapon("market_gardener"), "market gardener");
        assert_eq!(tidy_weapon("tf_projectile_rocket"), "rocket");
        assert_eq!(tidy_weapon("tf_projectile_pipe"), "pipe");
        assert_eq!(tidy_weapon("scattergun."), "scattergun");
        assert_eq!(tidy_weapon(""), "mystery");
    }

    #[test]
    fn renders_all_placeholders() {
        assert_eq!(
            render("{name}|{killer}|{v}|{weapon}", "Bob", "market_gardener"),
            "Bob|Bob|Bob|market gardener"
        );
    }

    #[test]
    fn classic_lines_are_present_and_rendered() {
        let all: Vec<String> = (0..LINES.len() as u64)
            .map(|i| line_for("EnemyGuy", "scattergun", i, &[]))
            .collect();
        assert!(all.iter().any(|l| l == "EnemyGuy, y-y-you're hacking!"), "hacking line missing");
        assert!(all.iter().any(|l| l == "CAN YOU PLEASE KICK EnemyGuy HES CHEATING"), "kick line missing");
    }

    #[test]
    fn pool_is_large_and_varied() {
        let mut seen = std::collections::HashSet::new();
        for i in 0..LINES.len() as u64 {
            let l = line_for("EnemyGuy", "rocket", i, &[]);
            assert!(!l.is_empty());
            assert!(l.chars().count() <= 100, "too long: {l}");
            seen.insert(l);
        }
        assert!(seen.len() >= 150, "expected a big varied pool, got {}", seen.len());
    }

    #[test]
    fn full_killer_name_is_kept_when_it_fits() {
        let name = "[Chud] Morbidly A Beast";
        let l = line_for(name, "scattergun", 0, &[]);
        assert!(l.contains(name), "full killer name must be kept: {l}");
        assert!(l.chars().count() <= 120, "{l}");
        assert!(l.is_ascii(), "{l}");
    }

    #[test]
    fn only_an_overflowing_long_killer_is_shortened() {
        let huge = "A_Very_Long_Player_Name_That_Keeps_Going_And_Going_And_Going_And_Going_And_Going_And_Going_And_Going_And_Going_On";
        let l = line_for(huge, "scattergun", 0, &[]);
        assert!(l.chars().count() <= 120, "{l}");
        assert!(l.contains("...") || !l.contains(huge));
        assert!(l.is_ascii(), "{l}");
    }

    #[test]
    fn unicode_killer_names_are_preserved() {
        for nm in ["☃", "♃", "†bullseyeツ", "(°ロ°)", "бонпари кошмарик", "José", "VERY EVIL CAT!!! [Kikko]"] {
            for seq in 0..12u64 {
                let l = line_for(nm, "scattergun", seq, &[]);
                assert!(!l.trim().is_empty());
                assert!(!l.chars().any(|c| c.is_control()), "control char in {l}");
                assert!(l.len() <= 120, "over byte budget: {l}");
                // Every line with a name placeholder keeps the full cleaned Unicode name.
                if crate::deathsay::LINES[seq as usize % crate::deathsay::LINES.len()].contains("{name}")
                    || crate::deathsay::LINES[seq as usize % crate::deathsay::LINES.len()].contains("{killer}")
                    || crate::deathsay::LINES[seq as usize % crate::deathsay::LINES.len()].contains("{v}")
                {
                    assert!(l.contains(&crate::trashtalk::chat_name(nm)), "name missing: {l}");
                }
            }
        }
    }

    #[test]
    fn custom_lines_override_pool() {
        let custom = vec!["{name} is a hacker".to_string(), "lag again".to_string()];
        assert_eq!(line_for("Bob", "rocket", 0, &custom), "Bob is a hacker");
        assert_eq!(line_for("Bob", "rocket", 1, &custom), "lag again");
        assert_eq!(line_for("Bob", "rocket", 2, &custom), "Bob is a hacker");
    }

    #[test]
    fn death_of_matches_own_victim() {
        let k = death_of("Enemy killed TestPlayer with scattergun.", "TestPlayer").unwrap();
        assert_eq!(k.killer, "Enemy");
        assert!(death_of("TestPlayer killed Enemy with scattergun.", "TestPlayer").is_none());
        assert!(death_of("Enemy killed Other with scattergun.", "TestPlayer").is_none());
        assert!(death_of("TestPlayer :  hello there", "TestPlayer").is_none());
    }
}
