<p align="center"><img src="docs/logo-256.png" width="128" alt="TF2 Chat Companion logo"></p>

# TF2 Chat Companion

**TF2 Chat Companion** is a free Team Fortress 2 chat translator and companion app for Windows: it reads your live game's chat, translates foreign-language messages into English, relays the translations into your party chat, and adds chat commands, sticky modes, Morse code and shared-key encryption to TF2.

**Website:** https://repurify.github.io/tf2-chat-companion/ · **Download:** [latest release](https://github.com/Repurify/tf2-chat-companion/releases/latest) · **Command list:** https://repurify.github.io/tf2-chat-companion/commands.html

A lightweight Windows companion app for Team Fortress 2 that reads your live game's chat, translates foreign-language messages into English and relays them into your party chat with the speaker's name — and lets you post translations and Morse code back into public, team or party chat with simple `/commands` typed right in TF2's chat box.

Built with Rust + egui/eframe. Single executable, no installer, no injected DLL, no game-file modifications.

- **Executable:** `TF2 Chat Companion.exe` (copy of `target/release/tf2-chat-companion.exe`)
- **Data folder:** `%APPDATA%\TF2ChatCompanion\` (`config.json`, `history.jsonl`, `cache.json`, `names.json`, `app.log`). Updating from an older install named TF2 Chat Translator migrates `%APPDATA%\TF2ChatTranslator\` automatically on first launch (settings, RCON password, encryption key, names cache). The feed starts **empty on every launch** — `history.jsonl` is cleared at startup.
- **CLI test tool:** `target/release/tf2ct.exe` (`selftest`, `e2e`, `replay`)

## What it does

1. **Automatic incoming translation** — every chat line is language-detected offline (whatlang + Cyrillic refinement). Messages in other languages (public, team or party) are translated into **your language** and relayed to your party chat (configurable) as:

   `[RU] Player123: Hello, how are you?`

   **Choose your language** in *Settings → Translation → Translate into* — English (`en`) by default, any of the 40 supported languages works: a French speaker picks French (`fr`) and every other language (Russian, English, German, …) is translated into French and relayed with its own tag (`[RU]`, `[EN]`, …), while French lines are skipped. The setting is the one place your language is chosen — it drives every incoming translation.

   Lines already in your language and short undetermined slang (`gg`, `ok`, `lol`) are skipped — never translated, never relayed. Usernames are never translated. The app's own output is never re-processed (fingerprint echo suppression + source classification), so no translation loops.

2. **Long messages** — the complete message is translated first, then split into numbered parts, sentence-first, then word boundaries, then grapheme boundaries (CJK), always counting prefix + `(i/n)` + UTF-8 bytes against TF2's 127-character chat limit:

   `[RU] Player123 (1/2): Hello! We're going to play on another server.`
   `[RU] Player123 (2/2): Would you like to join us?`

   Groups are sent whole and in order; concurrent players' groups never interleave.

3. **Chat commands typed in TF2** — messages from your own player are read from the console log (public/team chat directly, party chat via `tf_mm_partyclient_debug 1`) and recognised as commands (including `/advance`, the offline absurdly-advanced-wording rewriter):

   | Command | Effect |
   |---|---|
   | `/ru Hello, how are you?` | translate to Russian, send to public chat |
   | `/ru-team Hello`, `/ru-party Hello` | same, to team chat / party chat |
   | `/fr`, `/de`, `/es`, `/it`, `/pt`, `/pl`, `/tr`, `/ja`, `/ko`, `/zh`, `/ar`, `/nl`, `/sv`, `/uk`, `/en`, … | any language in the registry (short codes; `-team`/`-party`/`-public` suffix on all sending commands) |
   | `/detect <text>` | show the detected language (nothing is sent) |
   | `/morse <text>` | encode to International Morse and send to public chat (`/morse-team`, `/morse-party` too) |
   | `/decode <morse>` | decode Morse (nothing is sent) |
   | `/advance <text>` | rewrite in absurdly advanced, pseudo-intellectual wording and send to public chat (`/advance-team`, `/advance-party` too; offline rewriter, no AI) |
   | `/oldeng <text>` | rewrite in medieval English — thou, art, doth, prithee, gramercy (`/oldeng-team`, `/oldeng-party` too; offline) |
   | `/deathsay` | toggle auto **death excuses**: when the TF2 killfeed shows **you** died, a creative excuse is posted to public chat — `{name}` = the killer, `{weapon}` = what got you (e.g. `"{name}, y-y-you're hacking!"`, `"CAN YOU PLEASE KICK {name} HES CHEATING"`, `"lag. definitely lag."`). 182 built-in lines; `/deathsay on` / `/deathsay off`, `-team` / `-party` suffix picks the channel; custom lines in Settings → Death say → My lines |
   | `/trashtalk` | toggle auto trash talk: when the TF2 killfeed shows **you** got a kill, a trash-talk line is posted automatically. `/trashtalk on` / `/trashtalk off` sets it explicitly; `-team` / `-party` suffix picks the channel (default public). 905 built-in single-kill lines + 71 domination lines + 24 revenge lines + 20 group lines — including classic ez / ez kid / ez noob / ur bad / cry noob / pleb / scrub / bad kid / rekt / pwned / L2P / QQ / gg no re one-liners, generic, class-flavoured (from the kill weapon: scattergun → scout, rocket → soldier, …), weapon-specific pools (market gardener, sentry/mini-sentry, sticky/pipe, rocket variants, huntsman arrows, backstab knives, frying pan, sword, scattergun, FaN, flare, ubersaw, …), crit lines for killfeed `(crit)` and headshot lines only for real crit-headshots (sniper rifle / The Classic / huntsman / ambassador — a bodyshot or SMG kill never claims a headshot) — with `{name}` for the victim (ASCII-folded: `...` instead of `…`, Cyrillic/symbols dropped, so UGC-style non-ASCII chat filters never block the line), or your own lines from Settings → Trash talk → My lines (one per line, `{name}` works there too). **Domination & revenge** are tracked from the killfeed with TF2's own rule (4 unanswered kills on the same victim = domination; killing your dominator = revenge, which clears it): the 4th unanswered kill posts a domination line instead of the normal one and a revenge kill posts a revenge line. Assists read from the demo recording (the Killfeed tab's flush) also feed your own tracker — assist + kills can complete a domination and post a domination line, and an assist on your dominator is assist-revenge — and demo-confirmed flags correct the tracked state. bursts: 4+ kills in a burst become **one group line** naming the victims (`4 in a row: A, B, C, D. sit down, all of you.`) and 3+ kills with a crit or one-shot in the mix become a crit group line — both post the moment the threshold is reached; otherwise one line per kill on the next engine tick (~50 ms; same instant feel as death say); lines are queued so chat rate limits only delay them, never drop them |
   | `/trashtalk-faces [on|off]` | **face flag for `/trashtalk`**: posts only a kaomoji face + action word (e.g. `(⌐■_■) clapped`, `(ಠ_ಠ) dominated`, `(¬‿¬) avenged`) — no victim name, no sentence. 178 face+word pairs across 35 distinct faces (60 kill, 18 headshot, 18 crit, 20 domination, 16 revenge, 10 multikill); shuffled per pool. Enabling it disables plain `/trashtalk` and vice versa; channel suffix in either order (`/trashtalk-faces-party`, `/trashtalk-party-faces`, `-team`, `-public`). Bare `/trashtalk` turns off whichever kill-chat variant is active |
| `/deathsay-faces [on|off]` | **face flag for `/deathsay`**: on your own death posts only a kaomoji face + death word (36 pairs, e.g. `(T_T) died`, `(x_x) folded`) — no killer name, no excuse sentence. Mutually exclusive with plain `/deathsay`; same channel suffixes. Bare `/deathsay` turns off whichever death-chat variant is active |
| `/aliases` | list the **custom aliases** you set in the Players tab (right-click → Set alias) in party chat |
| `/encrypt <text>` | encrypt with the shared key and send the `ENC1.` token (`/encrypt-team`, `/encrypt-party` too); a message too long for one TF2 chat line is split into several `ENC1.` messages, each decryptable on its own |
   | `/encrypt-<code> <text>` | translate into that language first, then encrypt the translation and send the token — channel suffix works too (`/encrypt-ru hello`, `/encrypt-fr-team hello`, `/encrypt-de-party hello`) |
   | `/decrypt <ENC1…>` | decrypt a token and post the text to party chat as `[DEC] …` (`-team` / `-public` override) |
   | `/detect <text>` / `/decode <morse>` | print the result in-app and confirm it to party chat (`[Detected: Spanish (es)]`, `[Decoded: HELLO]`) |
   | `/languages` / `/help` | `/languages` posts the compact code list to party chat; `/help` confirms `[Help: see the Commands page in the app]` and shows the full reference in-app |

   **Sticky mode** — put `+` in front of a command token and every message you type afterwards (TF2 chat or the feed box) is sent that way until you type the matching `-`:
   `+ru` / `-ru` (every message → Russian, public chat), `+ru-team`, `+ru-party`, `+morse`, `+morse-team`, `+morse-party`, `+encrypt`, `+encrypt-team`, `+advance`, `+advance-team`, `+advance-party`, `+oldeng`, `+oldeng-team`, `+oldeng-party`, any `+<code>`; the top bar shows `STICKY +ru → public` while active. Every toggle also posts a short confirmation in party chat so you can see it in game: `+ru` → `[Auto Translating To Russian]`, `-ru` → `[Auto Translating Off]`, `+morse` → `[Auto Morse On]`, `+encrypt` → `[Auto Encrypt On]`, `+advance` → `[Auto Advance On]`, `+oldeng` → `[Auto Medieval English On]`, `/trashtalk on` → `[Auto Trash Talk On]`, `/trashtalk off` → `[Auto Trash Talk Off]`; add `-team` / `-public` to a command to send its confirmation to that channel instead. Slash commands still work meanwhile, and ordinary chat like `+rep` or `+1` is not treated as a toggle.

   Only explicitly supported commands are recognised; `/exec`, `/rcon_password` and any other chat text are never executed. Unknown slash messages are ignored.

   The same commands can also be typed into the box under the Translator feed (or into TF2 chat) - the feed box doesn't echo the command text into any chat channel.

4. **Morse system** — full International Morse encoder/decoder (A–Z, 0–9, standard punctuation, `/` word separator, case-insensitive). Incoming Morse in chat (`.... . .-.. .-.. ---`) is detected with structural confidence checks, decoded and relayed as `[MORSE DECODED] Player123: HELLO` (can be disabled).

5. **Shared-key encryption** — set the same secret key on two installs (Encryption page: type one, or *Generate key*, compare the key fingerprint). `/encrypt <message>` posts `ENC1.<base64url>` (ChaCha20-Poly1305, key = SHA-256 of the shared key) to chat; the other app decrypts it, shows the text and relays it to party chat as `[ENC] Name: text`. `/decrypt <ENC1…>` decodes a token and posts it to party chat as `[DEC] …` (`-team` / `-public` override). Tokens are never translated or Morse-processed, and messages with a wrong key are ignored. One token fits one TF2 chat message (~56 bytes of plaintext); longer messages are split and sent as several `ENC1.` tokens (one per chat line), each decryptable on its own.


6. **Auto-update** — on startup the app asks the GitHub releases API for the latest release. When a newer tag exists, a small accent **ping dot appears on the right edge of the Settings row** in the sidebar (and an **Update & restart** button + `vX.Y.Z available` shows at the bottom of the sidebar, with details in Settings → About & updates). It downloads the release `.exe`, swaps the running executable in place (`*.exe.old`) and restarts. *Check for updates* is in Settings → About & updates.

7. **Arabic for TF2** — TF2's chat font draws Arabic letter-by-letter (no shaping, no bidi). Outgoing Arabic (your `/ar …` / `+ar` output, relays, Type-in text) is converted like the classic "Arabic in Photoshop" tools: every letter becomes its Unicode Arabic Presentation Form and Arabic runs are reversed (digits kept, brackets mirrored), so TF2 displays connected right-to-left Arabic. Incoming presentation-form text is converted back to logical Arabic before detection/translation. Short Arabic chat lines are detected as Arabic (whatlang alone often calls them Persian/Urdu). Toggle: hidden config field `arabic_fix` (default true).

8. **Reliability** — incremental `console.log` tailing with rotation/truncation detection, persistent last-processed position (no replay of old lines), duplicate suppression, translation cache, provider fallback chain, message/translation/send queues, grouped delivery with pause/resume/discard/retry, configurable rate limiting tuned to TF2's real chat throttle (party chat has no throttle — party sends and command confirmations go out immediately, while the min-gap + burst limiter only pace public/team chat), disconnect handling (stops mid-group, resumes without duplicates), full history of complete messages and all segments.

9. **Live Killfeed tab (optional, demo-powered — off by default)** — tick *Settings → LIVE KILLFEED → Show the Killfeed tab* to add the page to the side menu (it appears as soon as you tick it; press Apply to keep it across restarts). It shows every TF2 kill in in-game killfeed order, **Killer + Assister [weapon] → Victim**, with class labels, team colours and badges. Two data sources are merged:
   - **LIVE rows (instant)** — parsed from the `console.log` kill line (`Killer killed Victim with weapon. (crit)`), shown with a green `LIVE` badge as soon as the kill happens, including CRIT/HEADSHOT badges and a class guess from the weapon. Provisional `DOMINATION` / `REVENGE` estimates are added by the killfeed rule (4 unanswered kills on the same victim = domination; killing your dominator resets the counter and shows revenge; assister progress resets when they are killed too).
   - **Demo rows (full data, ~6–30 s later)** — read from TF2's own client demo recording (the newest `tf/demos/highlight_*.dem` from Demo Support auto-recording, or a manual `record` file in `tf/`). When TF2 flushes its demo write buffer, each kill is replaced by the complete row: assister name, true `death_flags` (`DOMINATION`, `ASSIST DOM`, `REVENGE`, `ASSIST REV`, `FEIGN`, `AUS`, plus `CRIT` / `MINI-CRIT`, `HEADSHOT` / `BACKSTAB` / `DECAP`), classes and team colours. Assists and exact flags learned from the demo also feed the live domination predictor, so once a victim has 2 known assists + 2 live kills the second kill shows `DOMINATION` immediately. Kills that happen before a round is active (`teamplay_round_start` → `teamplay_round_active`) are skipped and never logged; post-round kills are kept. The page shows map, demo file, kill/assist/domination totals, pre-round skipped count and how long ago TF2 last flushed the demo.
   - Needs Demo Support auto-recording (`ds_enable 1` or `2`; `2` = all matches is TF2's default and writes `highlight_*.dem` into `tf\demos`) — or one manual `record` file — plus the monitored `console.log`. No DLL injection, no memory reads, no game-file edits. Without a demo recording only the instant console killfeed rows are shown.

10. **Players tab (optional — off by default)** — tick *Settings → PLAYERS TAB → Show the Players tab* to add a compact live scoreboard. Columns: Player, Alias (only custom aliases you set), SteamID, Class, Score, K, D, Ping, Time. Exact Score/K/D/Class/Team come from the demo's `tf_player_manager` entity (the same numbers the in-game scoreboard shows); newer console kills are overlaid immediately so K/D/Score tick live, then reconcile on the next demo flush. Assists are not networked per player in TF2, so there is no A column. Ping/Time/roster refresh from `status` every 5 s. Click a player name for their Steam profile; right-click a row/name for the menu: Open Steam profile, Open SteamHistory, Set/Change/Clear custom alias, Ignore/Unignore player. Custom aliases are stored in `config.json` (`player_aliases`); the Alias column never shows automatic name history or Steam persona names. Ignore applies to auto trash talk, faces, domination/revenge and death excuses. The manual ignore-list editor is hidden behind **Show manual ignore list**; party-chat join notices announce custom aliases only (once per join, plus one summary when you connect to a server; tick *Announce custom aliases in party chat when they join* to disable).

11. **Auto-Message tab** — saved messages sent automatically every N seconds. Each entry has an **On/Off** tick, interval in seconds (60 = 1 minute; shows `(1m)`), channel dropdown (`public`, `team`, `party`), full-width message field, Remove, and a **+ Add message** button. **Save & apply** (or the top-bar Apply) writes `auto_messages` to `config.json` and starts the timers. New entries start with a full interval; editing text/channel doesn't reset the countdown; changing the interval or toggling off/on restarts it. Messages send only while RCON is connected (a cycle due while TF2 is closed is skipped and rescheduled, no burst); plain unnumbered text, split if longer than one chat line; public/team use the rate limiter, party is unthrottled.

12. **Single instance** — only one TF2 Chat Companion can run per Windows session (named mutex). Launching a second copy exits immediately and brings the existing window to the front, so you never get double replies/trash talk from two copies.

## Screenshots

![TF2 Chat Companion app window — Translator feed, Commands, Encryption and Settings pages](docs/screenshot.png)

![Live in-game example — Russian chat translated and relayed to party chat as [RU] Name: stuck to the chair / bad (names blurred)](docs/in-game-translation.png)

![TF2 Chat Companion banner — TF2-style orange emblem with chat bubbles](docs/banner.png)

## Requirements

- **Windows 10 or Windows 11 (64-bit)**
- **Team Fortress 2** (Steam), launched with the launch options `-usercon -condebug`
- **Client RCON enabled in `tf/cfg/autoexec.cfg`** (`ip 0.0.0.0`, `hostport 27015`, `rcon_password "…"`, `net_start` — see below)
- An internet connection for translation (the default Google free endpoint needs no key; DeepL / LibreTranslate are optional)

No installer and no extra runtime are needed — it is a single executable (`TF2ChatCompanion.exe`, ~13 MB). It does not inject into the game, does not modify game files and is not an overlay.

## Setup (first time)

### 1. Steam launch options — add `-usercon -condebug`

Steam → Library → right-click **Team Fortress 2** → *Properties* → *Launch Options*:

```
-usercon -condebug
```

- `-usercon` — **required**: lets the app talk to TF2's client RCON.
- `-condebug` — makes TF2 write `tf/console.log`. **Optional when RCON is up**: the app
  re-enables console logging itself over RCON (`con_logfile console.log`) when it connects,
  after map loads and when the log goes idle, and it also enables `tf_mm_partyclient_debug 1`
  (which is what makes party chat readable).

### 2. Enable the client RCON in `autoexec.cfg`

Edit `Steam/steamapps/common/Team Fortress 2/tf/cfg/autoexec.cfg` (create it if it doesn't
exist) and add:

```
ip 0.0.0.0
hostport 27015
rcon_password "your-password"
net_start
```

- `ip 0.0.0.0` — address the RCON server listens on
- `hostport 27015` — RCON port
- `rcon_password "your-password"` — the shared secret; put your own password between the
  quotes and use the same one in the app (step 4)
- `net_start` — starts the client RCON server

### 3. Start TF2, then start `TF2 Chat Companion.exe`

Load a map/server first (an empty main menu has no client RCON yet).

### 4. Point the app at RCON

Open **Settings** (sidebar) → *Team Fortress 2 · Client RCON*:

- **RCON address**: `0.0.0.0` (or `127.0.0.1`) — the wildcard is mapped to `127.0.0.1` for the socket; **port** `27015`
- **RCON password**: the same `rcon_password` you put in `autoexec.cfg` (press **Test**, then **Apply** top-right)

The password is stored DPAPI-encrypted for your Windows user and never logged.

Detailed instructions, provider setup and troubleshooting: [docs/USER_GUIDE.md](docs/USER_GUIDE.md).

## Build from source

Requirements: Windows 10/11, Rust stable (`cargo`), MSVC build tools.

```
cargo build --release --bin tf2-chat-companion
cargo test                        # unit tests
cargo build --release --bin tf2ct
target/release/tf2ct.exe e2e      # 42-check end-to-end suite (mock RCON, temp log, live translation)
target/release/tf2ct.exe replay "C:\Program Files (x86)\Steam\steamapps\common\Team Fortress 2\tf\console.log"
```

Dependencies: `eframe`/`egui` 0.31 (UI), `serde`/`serde_json`, `chrono`, `ureq` (HTTP, rustls), `whatlang` (offline language detection), `unicode-segmentation`, `png` (embedded window icon), `windows-sys` (DPAPI), `chacha20poly1305` + `sha2` + `base64` + `getrandom` (shared-key chat encryption), `tf-demo-parser` (client demo killfeed parsing).

## Project layout

```
src/
  main.rs / lib.rs        entry points
  app.rs                  minimal egui UI: Translator, Killfeed (optional), Commands, Encryption, Settings
  livefeed.rs             live demo killfeed: newest highlight_*.dem watcher, player_death / round
                          event parsing, console-kill merge, live domination predictions
  domination.rs           killfeed + assist domination/revenge tracker (TF2 CalcDominationAndRevenge rule)
  engine.rs               state machine: pipeline, queues, rate limiter, echo suppression,
                          group delivery, SteamID→name resolution, logging upkeep
  config.rs               AppConfig, DPAPI secret storage, TF2 auto-detection
  chat.rs                 console.log line parser (public/team/dead/party-debug formats)
  commands.rs             slash command parser + reference text
  lang.rs                 language registry + offline detection + Cyrillic refinement
  en_words.rs             English word-frequency list used by the detector
  translate.rs            providers (Google free endpoint, DeepL, LibreTranslate),
                          input-limit pre-splitting, persistent cache, fallback to Google
  morse.rs                International Morse encoder/decoder + detection
  arabic.rs               "Arabic for TF2": presentation-form reshape + reversal (fix/unfix)
  crypto.rs               shared-key ChaCha20-Poly1305 encryption for /encrypt, /decrypt
  updater.rs              GitHub release check + in-place exe swap (Update & restart)
  segment.rs              127-char/UTF-8-byte segmentation, prefixes, numbering
  monitor.rs              incremental console.log tailer (rotation/truncation aware)
  rcon.rs                 Source RCON TCP client (multi-packet replies, auth, timeouts)
  history.rs              history.jsonl store
  theme.rs                theme/fonts (system Segoe UI + YaHei/Gothic/Malgun for CJK)
  selftest.rs / e2e.rs    CLI self-tests
  bin/tf2ct.rs            test/replay CLI
docs/
  RESEARCH.md             technical research: integration methods, limits, party chat path
  TEST_REPORT.md          what was tested, how, results, limitations
  index.html / commands.html  GitHub Pages website (https://repurify.github.io/tf2-chat-companion/)
  logo-1024.png … favicon.png  logo + banner + favicon assets
  screenshot.png / banner.png  app screenshot + 1280x640 social preview
  USER_GUIDE.md           setup, commands, providers, troubleshooting
```

## Documentation

- [docs/USER_GUIDE.md](docs/USER_GUIDE.md) — installation, RCON setup, commands, providers, troubleshooting
- [docs/RESEARCH.md](docs/RESEARCH.md) — confirmed TF2 capabilities and limits, RCON, console log formats, party chat research, translation options
- [docs/TEST_REPORT.md](docs/TEST_REPORT.md) — unit tests, end-to-end suite and live in-game test results
- [Website](https://repurify.github.io/tf2-chat-companion/) · [Command reference](https://repurify.github.io/tf2-chat-companion/commands.html) · [Latest release](https://github.com/Repurify/tf2-chat-companion/releases/latest)
- [docs/USER_GUIDE.md](docs/USER_GUIDE.md#10-troubleshooting) — troubleshooting section

## Known limitations

- **Party chat** is not written to `console.log` by TF2 itself. The app enables `tf_mm_partyclient_debug 1` (a plain client cvar) which makes TF2 log party chat lines `[PartyClientDbg] [Chat] [U:1:…] …`; the app parses those and resolves SteamIDs to names via the RCON `status` list. Party chat in a party of one is verified live; a second party member could not be tested.
- TF2's client RCON accepts **multiple connections at the same time** — other RCON tools (e.g. Demo Analyzer) can keep running alongside the translator. Only run **one copy of the translator itself**: two copies would process the same chat lines and send duplicate messages.
- **TF2's server-side chat throttle** silently drops messages sent less than ~1 s apart (measured). The app spaces output and accounts for your own chat lines; replies therefore appear ~1.5 s after you type a command, and bursts may wait ~5 s.
- The default translation provider is Google's free web endpoint (no key, unofficial). For guaranteed availability configure DeepL or a self-hosted LibreTranslate (which is also the offline/Argos route). DeepL and LibreTranslate code paths are implemented but were not exercised against live keys in the test environment.
- Argos Translate is not bundled as a Python dependency; offline translation is supported through `libretranslate` pointed at a local instance (which can use Argos models).
- The Steam Community profile XML fallback for SteamID→name can be rate-limited (HTTP 429); the RCON `status` list is the primary source.
- An `/encrypt` token fits one TF2 chat message (~56 bytes of plaintext); longer messages are split into several `ENC1.` tokens (one chat message each), each decryptable on its own.
- Update checks call the GitHub releases API anonymously: they only find releases once the repository or its releases are public.
- **Killfeed tab (optional):** kills from `console.log` are instant, but TF2 does not print assists, domination/revenge flags, classes or scores to the console — those come only from the client demo recording, which TF2 writes to disk in ~736 KB buffer flushes, so demo rows run about 6–30 s behind the kill. Live assists/revenge/domination flags therefore cannot be known before that flush; the live `DOMINATION`/`REVENGE` badges are killfeed-rule estimates (4 unanswered kills; assists learned from each flushed demo count toward later predictions). Pre-round kills are filtered once the demo flush carries the `teamplay_round_start` / `teamplay_round_active` events; instant `LIVE` rows may flash briefly before that. The tab needs Demo Support auto-recording (`ds_enable 2`, TF2's default) or a manual `record` demo plus a working console log.


## FAQ

**What is TF2 Chat Companion?**
TF2 Chat Companion is a free Windows companion app for Team Fortress 2. It reads your game's chat, translates foreign-language messages into your language (English by default — pick any of 40 in Settings → Translate into), relays them into your party chat, and adds `/commands`, sticky modes, Morse code and shared-key encryption to TF2 chat.

**Can I use it if I don't speak English?**
Yes. Settings → Translation → **Translate into** sets your own language (e.g. French, German, Spanish, Russian, Arabic, … 40 languages). Every message in any other language — English included — is translated into yours and tagged with its source language (`[EN]`, `[RU]`, …); lines already in your language are skipped. Per-user setting, saved in `config.json`.

**How does TF2 Chat Companion work?**
It tails TF2's `console.log` to see incoming public, team and party chat, translates foreign lines, and sends messages back through the game's client RCON (`say`, `say_team`, `say_party`). It does not inject a DLL, does not modify game files and is not an overlay.

**Is TF2 Chat Companion safe to use?**
Yes. It is a free single executable with publicly available source code with no installer and no game modifications. Passwords and API keys are stored encrypted with Windows DPAPI and never logged.

**Does TF2 Chat Companion need TF2 running?**
TF2 must be running and loaded into a server for the RCON connection and console log to work. The app itself can be started before or after the game.

**Does TF2 Chat Companion work on community servers?**
Yes for reading chat and sending public or team chat. Party chat (`say_party`) is only delivered by TF2 when you are in a party on Valve servers, so on community servers use relay-to-public or relay-to-team.

**Does the Killfeed tab show live assists and dominations?**
Yes, with one timing caveat. Kills appear instantly as `LIVE` rows from `console.log`, and the page predicts `DOMINATION` / `REVENGE` from the killfeed rule (4 unanswered kills). Assists, exact domination/revenge flags, crit types and classes come from TF2's own demo recording: tick *Settings → LIVE KILLFEED → Show the Killfeed tab* and leave Demo Support auto-recording on (`ds_enable 2`, TF2's default, writes `highlight_*.dem` to `tf\demos`). TF2 flushes its demo write buffer every ~736 KB, so the full rows land roughly 6–30 s behind the kill; assists learned from each flush are then counted in live domination predictions. Pre-round kills are skipped. No DLL injection or memory reading.

**Is TF2 Chat Companion free?**
Yes, it is free. Download the latest `TF2ChatCompanion.exe` from the [releases page](https://github.com/Repurify/tf2-chat-companion/releases/latest).

## Troubleshooting

Common problems and fixes are in the [troubleshooting section of the user guide](docs/USER_GUIDE.md#10-troubleshooting) — e.g. RCON not connecting, no console log, party chat not showing (it only works in a party on Valve servers), translation provider errors. The app's **Settings → About & updates** shows the live status dots and log path (`%APPDATA%\TF2ChatCompanion\app.log`).

## Contributing

Issues and pull requests are welcome on [GitHub](https://github.com/Repurify/tf2-chat-companion/issues).

- Build: `cargo build --release --bin tf2-chat-companion`
- Tests: `cargo test` (unit) and `target/release/tf2ct.exe e2e` (end-to-end: mock RCON, temp log, live translation)
- Console tools: `tf2ct selftest`, `tf2ct e2e`, `tf2ct replay <console.log>`
- Please keep changes free of personal data (usernames, SteamIDs, real chat lines) and do not modify game files.

## Credits

- Author and maintainer: [Repurify](https://github.com/Repurify)
- Built with [Rust](https://www.rust-lang.org/) and [egui/eframe](https://github.com/emilk/egui)
- Offline language detection: [whatlang](https://github.com/greyblake/whatlang-rs); English word-frequency list: google-10000-english; encryption: [RustCrypto](https://github.com/RustCrypto/AEADs) (ChaCha20-Poly1305)
- Translation providers: Google Translate free web endpoint (default), DeepL, LibreTranslate
- Team Fortress 2 is a trademark of Valve Corporation. This project is not affiliated with or endorsed by Valve.

## License

No license file has been added to this repository yet. Until one is added, the source is publicly viewable for reference only — open an issue if you need a license (e.g. MIT) for reuse.
