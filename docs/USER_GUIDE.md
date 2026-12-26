# User guide — TF2 Chat Companion

The app has four pages — **Translator**, **Commands**, **Encryption**, **Settings**.

## 1. Install

1. Copy `TF2 Chat Companion.exe` anywhere (no installer needed).
2. Double-click it. On first run it looks for Team Fortress 2 in the usual Steam libraries
   and pre-fills the `console.log` path.
3. Settings, history, cache and logs live in `%APPDATA%\TF2ChatCompanion\`
   (an older `%APPDATA%\TF2ChatTranslator\` folder is migrated automatically on first launch)
   (`config.json`, `history.jsonl`, `cache.json`, `names.json`, `app.log`). Nothing is
   written into the TF2 folder.

## 2. TF2 requirements

The app reads chat from `console.log` and sends chat over the game's **client RCON**.

**Steam launch options** (Steam → right-click Team Fortress 2 → Properties → Launch Options):

```
-usercon -condebug -console
```

- `-usercon` — **required**: lets the app talk to the client RCON.
- `-condebug` — makes TF2 write `tf/console.log`. **Optional when RCON is connected**: the app
  sends `con_logfile console.log` over RCON when it connects, after map loads, and when the
  log goes idle.
- `-console` — optional, just opens the developer console at launch.

**`autoexec.cfg`** (`Steam/steamapps/common/Team Fortress 2/tf/cfg/autoexec.cfg` — create it if
missing):

```
ip 0.0.0.0
hostport 27015
rcon_password "yourpassword"
net_start
```

- `ip 0.0.0.0` — listen address, `hostport 27015` — RCON port,
  `rcon_password "yourpassword"` — shared secret (use the same one in the app; keep the
  quotes), `net_start` — starts the client RCON server.
- Party chat readable — nothing else needed: the app sends `tf_mm_partyclient_debug 1` over
  RCON automatically (session-only client cvar).
- The app never edits `autoexec.cfg` or Steam launch options.
- TF2's client RCON allows several simultaneous connections — other RCON tools (Demo Analyzer, etc.) can run alongside. Run only **one copy of the translator** at a time, otherwise both copies translate and send the same lines.
- Optional **Killfeed tab** — needs TF2's Demo Support auto-recording: `ds_enable 2` (TF2's default, records every match as `tf\demos\highlight_<date>_<time>.dem`) or `ds_enable 1`; a manual `record mydemo` file in `tf\` also works. The app follows the newest demo automatically — nothing else to configure.

## 3. Settings → RCON

Sidebar → **Settings**, first section *Team Fortress 2 · Client RCON*:

- **RCON address** — `0.0.0.0` (default) or `127.0.0.1`; both mean this PC. The wildcard
  `0.0.0.0` is a listen address and is mapped to `127.0.0.1` for the connection.
  **port** — `27015` (your `hostport`).
- **RCON password** — your `rcon_password` (tick *show* to see it). Stored DPAPI-encrypted
  for your Windows user; never logged. **Test** runs a one-shot auth + echo test,
  **Reconnect** forces a new connection.
- **TF2 folder** — e.g. `C:\Program Files (x86)\Steam\steamapps\common\Team Fortress 2`
  (*Auto-detect*), **console.log** — `<TF2>\tf\console.log` (*Default*).
- **Keep console logging + party-chat log enabled for this session** — sends
  `con_logfile console.log` and `tf_mm_partyclient_debug 1` over RCON on connect / map loads.
- **LIVE KILLFEED** — *Show the Killfeed tab* (off by default). The tab appears in the sidebar the moment you tick it and disappears when unticked; **Apply** saves the choice for the next start. Needs Demo Support auto-recording (`ds_enable 1` or `2`, see §2) or a manual demo file, plus console logging.

Press **Apply** (top-right, appears when something changed) to save. The top bar shows
`Log monitoring · TF2 running · RCON connected` and the active provider.

## 4. How translation works

- Every chat line is language-detected offline. **English (your target language) and short
  undetermined slang are skipped** — they are never translated or relayed.
- Foreign-language messages from public, team or party chat are translated and relayed into
  **party chat** by default, as `[RU] Player123: Hello, how are you?`.
- If the translation is longer than one TF2 chat message (127 chars, byte-aware), it is split
  after translation and sent as a numbered group:
  `[RU] Player123 (1/2): …` then `[RU] Player123 (2/2): …` — in order, never interleaved with
  another player's group.
- Your own output is never translated again; duplicates are suppressed.
- The app's own chat lines and the `say` replies are paced under TF2's chat throttle
  (default 1.2 s gap, plus ≥1.35 s after your own chat line).

Configurable in **Settings → Translation**:
- **Provider** (see §7), **Translate into** (your language, used for incoming translations - messages in every other language, English included, are translated into it; lines already in it are skipped).
- **Incoming chat**: Public / Team / Party checkboxes + *Translate automatically*.
- **Relay to**: Off / Party chat / Team chat / Public chat.
- **Morse**: *Decode incoming Morse*, *Relay decoded Morse*.

## 5. Chat commands

Type these in TF2 chat (**public, team or party** — the local player's own chat lines are
recognised) or in the box under the Translator feed (nothing is echoed into chat that way).

| Command | Result |
|---|---|
| `/ru Hello, how are you?` | translates into Russian, sends to **public** chat |
| `/ru-team Hello`, `/ru-party Hello` | same, to team / party chat |
| `/fr`, `/de`, `/es`, `/it`, `/pt`, `/pl`, `/tr`, `/ja`, `/ko`, `/zh`, `/ar`, `/nl`, `/sv`, `/uk`, `/en`, … | any registered language code (`/languages`) |
| `/detect <text>` | shows the detected language, sends nothing |
| `/morse hello` | International Morse → public chat (`/morse-team`, `/morse-party` also) |
| `/decode .... . .-.. .-.. ---` | decodes Morse, sends nothing |
| `/advance <text>` | rewrites in absurdly advanced, pseudo-intellectual wording → public chat (`/advance-team`, `/advance-party` also; offline, no AI) |
| `/oldeng <text>` | rewrites in medieval English — thou, art, doth, prithee, gramercy (`/oldeng-team`, `/oldeng-party` also; offline) |
| `/deathsay` (`on` / `off`) | auto death excuses: when the killfeed shows you died, a creative excuse is posted (public chat default; `/deathsay-team`, `/deathsay-party` pick the channel). 182 built-in lines with `{name}` = killer and `{weapon}`; `/deathsay on` / `/deathsay off` (or just `/deathsay`); custom lines in Settings → Death say → My lines |
| `/trashtalk` (`on` / `off`) | auto trash talk: when the killfeed shows you got a kill, a trash-talk line is posted automatically (public chat default; `/trashtalk-team`, `/trashtalk-party` pick the channel). 905 single-kill + 71 domination + 24 revenge lines + 20 group lines: generic, class-flavoured from the weapon you used, weapon-specific pools (market gardener, sentry, sticky/pipe, rocket, arrows, backstab knives, frying pan, sword, scattergun, FaN, flare, ubersaw …), crit lines for `(crit)` kills and headshot lines only for real crit-headshots (an SMG kill never says headshot); names are ASCII-folded so non-ASCII chat filters don't block the line; `{name}` for the victim; your own lines go in Settings → Trash talk → My lines (one per line, `{name}` works). Bursts: 4+ kills become ONE group line naming the victims, 3+ kills with a crit or one-shot in the mix become a crit group line (both post immediately), otherwise one line per kill on the next engine tick (~50 ms; same instant feel as death say). The 4th unanswered kill on the same victim is a **domination** (TF2's own rule, tracked from the killfeed; killing your dominator is **revenge** and clears it) and posts a domination line instead of the normal one; a revenge kill posts a revenge line (71 + 24 lines). Assists learned from the demo flush (Killfeed tab) also count toward your own domination/revenge tracking, so 2 assists + 2 kills can complete a domination and post a domination line (an assist on your dominator is assist-revenge; demo flags correct the tracked state). Lines are queued so chat rate limits only delay them |
| `/trashtalk-faces` (`on` / `off`) | face flag for `/trashtalk`: sends only a kaomoji face + action word (e.g. `(⌐■_■) clapped`, `(ಠ_ಠ) dominated`, `(¬‿¬) avenged`) — no victim name, no sentence. 178 face+word pairs, 35 distinct faces (60 kill, 18 headshot, 18 crit, 20 domination, 16 revenge, 10 multikill). Enabling it disables plain `/trashtalk`; enabling plain disables the faces flag. Channel suffixes work in either order (`/trashtalk-faces-party`, `/trashtalk-party-faces`). Bare `/trashtalk` disables whichever kill-chat variant is active |
| `/deathsay-faces` (`on` / `off`) | face flag for `/deathsay`: on your death sends only a kaomoji face + death word (36 pairs, e.g. `(T_T) died`, `(x_x) folded`) — no killer name. Mutually exclusive with plain `/deathsay`; bare `/deathsay` disables whichever death-chat variant is active |
| `/encrypt <text>` | encrypts with your shared key and sends the `ENC1.` token (`/encrypt-team`, `/encrypt-party` also) |
| `/decrypt <ENC1…>` | decrypts a token with your shared key and posts the text to party chat as `[DEC] …` (`-team` / `-public` override) |
| `/languages` | lists language codes |
| `/help` | command reference |

### Auto-Message tab

The **Auto-Message** page sends saved messages automatically:
- Each entry has an **On/Off** tick (green On when active), an interval in **seconds** (60 = 1 minute; a `(1m)` hint appears for 60+ s), a **channel** dropdown (`public`, `team`, `party`), a message field and **Remove**.
- **+ Add message** adds another entry (default 60 s, public, off). **Save & apply** (or the top-bar Apply) writes `auto_messages` to `config.json` and starts the timers.
- New entries start with a full interval after saving (a 60 s entry first sends 60 s later, not immediately). Editing text/channel keeps the current countdown; changing the interval or toggling the entry off/on restarts it with a full interval.
- Entries send only while RCON is connected; a cycle due while TF2 is closed is skipped and rescheduled (no catch-up burst). Messages are plain unnumbered text, split if longer than one TF2 chat line; public/team share the rate limiter, party is unthrottled.

### Players tab, custom aliases and ignoring

Enable *Settings → PLAYERS TAB → Show the Players tab*. The compact scoreboard shows **Player · Alias · SteamID · Class · Score · K · D · Ping · Time**; SteamID hides on narrow windows. Exact Score/K/D/Class/Team come from the demo's `tf_player_manager` entity and newer console kills are overlaid immediately so the table ticks live, then reconciles on the next demo flush. Assists are not networked per player in TF2, so there is no A column. `status` refreshes roster, Ping and Time every 5 s.

- **Player** is always the current in-game name. **Alias** shows only a **custom alias you set** (amber); otherwise `—`. Automatic name history / Steam persona names are never shown or announced.
- **Left-click** a name → Steam profile (`steamcommunity.com/profiles/<SteamID64>`); **right-click** a row/name → menu: Open Steam profile, Open SteamHistory (`steamhistory.net/id/<SteamID64>`), Set/Change alias (centred dialog), Clear custom alias, Ignore/Unignore player.
- **Ignore** applies to auto trash talk, faces, domination/revenge and death excuses. The manual ignore-list editor is hidden behind **Show manual ignore list** (default off); entries can be names or SteamIDs.
- **Party join notices**: custom aliases only. When you connect to a server, one summary line lists custom-aliased players already there; afterwards each newly connecting player with a custom alias gets one line, once per join (`[Aliases] 'Name' connected - alias: Alias`). Silent when no custom alias applies or when the app starts mid-match. Disable with **Announce custom aliases in party chat when they join**.
- `/aliases` lists custom aliases only (e.g. `[Aliases] 'Name': Alias`), or `[Aliases] none set`.

### Single instance

Only one companion can run per Windows session (named mutex). Launching a second copy exits immediately and focuses the existing window, so two copies can't double-reply or double-post trash talk.

### Arabic in TF2

TF2's chat renders Arabic one letter at a time (letters never join, order is mirrored).
The app applies the classic "Arabic for Photoshop" fix automatically: Arabic text sent to
TF2 is rewritten into Unicode Arabic Presentation Forms with each Arabic run reversed
(digits stay in order, brackets are mirrored) so TF2 shows it connected and right-to-left.
This covers `/ar …` / `+ar` output, incoming relays and anything you type. Text that already
arrives in that form (from someone else's app) is converted back to normal Arabic before
detection, translation and the feed. Disable with `"arabic_fix": false` in `config.json`.
Short Arabic lines are detected as Arabic (instead of whatlang's Persian/Urdu guesses).

### Sticky mode (`+` / `-`)

Type a `+` command once and every message you type afterwards — in TF2 chat or in the feed
box — is sent that way until you type the matching `-` command. Slash commands still work
while sticky mode is on.

| Command | Result |
|---|---|
| `+ru` … `-ru` | every message you type is translated into Russian and sent to **public** chat |
| `+ru-team` … `-ru-team` | same, sent to team chat (`+ru-party` for party chat) |
| `+<code>` | any language code: `+en`, `+ja`, `+de`, `+es-party`, … |
| `+morse` … `-morse` | every message you type is sent as Morse code (`+morse-team`, `+morse-party`) |
| `+encrypt` … `-encrypt` | every message is sent as an `ENC1.` token (`+encrypt-team`, `+encrypt-party`) |

Notes: the literal `+ru` line stays in whichever chat you typed it in (TF2 sends it before the
app sees it — use the feed box to avoid that). Ordinary chat such as `+rep`, `+1` or `-_-` is
never treated as a toggle. The sticky mode resets when the app closes; the top bar shows
`STICKY +ru → public` while it is active.

Notes:
- Suffix `-team`, `-party` or `-public` works on every sending command
  (`/fr-team bonjour`, `/morse-team sos`, `/oldeng-party hello friend`).
- Only these commands exist. `/exec`, `/rcon_password` or any other `/…` text is ignored and
  never sent anywhere or executed. Plain text without a slash typed in the Translator feed
  box is sent as-is to the outgoing channel.
- Because the app reads your own chat lines, **a command typed in TF2 chat is visible in that
  channel as an ordinary message** before the result is posted. Use the Translator feed box
  if you don't want the command text to appear in chat.
- Party chat commands require you to actually be in a party (otherwise `say_party` has
  nowhere to go).
- Replies appear ~1.5 s after the command on purpose (TF2's chat throttle drops messages
  sent faster). If you queue several, the queue strip at the top of the Translator page
  shows progress with Pause / Resume / Clear.

## 6. Morse

Morse is handled through chat commands and automatic decoding — there is no separate Morse
panel in the app:

- Outgoing: `/morse <text>` sends the International Morse code to public chat
  (`/morse-team`, `/morse-party` also). A–Z, 0–9, standard punctuation, `/` between words,
  case-insensitive. `HELLO WORLD` → `.... . .-.. .-.. --- / .-- --- .-. .-.. -..`.
- Incoming: a chat line that looks like Morse (valid tokens only, enough structure) is
  decoded and relayed as `[MORSE DECODED] Player123: HELLO`. Disable in Settings → Morse.
  `/decode <morse>` decodes a code locally.

## 7. Encryption (shared key)

**Combos:** `/encrypt-<code> <text>` translates into that language first and encrypts the
result (`/encrypt-ru hello` → token of «привет»); add a channel suffix like any other command:
`/encrypt-ru-team <text>`, `/encrypt-fr-party <text>`, `/encrypt-de-public <text>`.
Channel suffixes on their own also work for every sending command: `/ru`, `/ru-team`,
`/ru-party`, `/morse`, `/morse-team`, `/morse-party`, `/encrypt`, `/encrypt-team`, `/encrypt-party`,
`/advance`, `/advance-team`, `/advance-party`, `/oldeng`, `/oldeng-team`, `/oldeng-party`.
Auto trash talk: `/trashtalk on` / `/trashtalk off` (optionally `-team` / `-party` to pick the channel).

Every toggle posts a short bracketed confirmation in party chat so the state change is visible in game: `+ru` → `[Auto Translating To Russian]`, `-ru` → `[Auto Translating Off]`, `+morse` → `[Auto Morse On]`, `+encrypt` → `[Auto Encrypt On]`, `+advance` → `[Auto Advance On]`, `+oldeng` → `[Auto Medieval English On]`, `/trashtalk on` → `[Auto Trash Talk On]`, `/trashtalk off` → `[Auto Trash Talk Off]`, `/deathsay on` → `[Auto Death Excuses On]`, `/deathsay off` → `[Auto Death Excuses Off]`, `/trashtalk-faces on` → `[Auto Trash Talk Faces On]`, `/deathsay-faces on` → `[Auto Death Excuses Faces On]`; `/detect` → `[Detected: …]`, `/decode` → `[Decoded: …]`, `/help` → `[Help: see the Commands page in the app]`. A `-team` / `-public` suffix on the command sends the confirmation there instead of party chat.

**Sending speed:** party chat has no server-side rate limit, so party messages (command confirmations, party relays, `/trashtalk` and `/deathsay` lines set to party) are sent immediately. Public and team chat share TF2's chat throttle: those keep the configured min gap and burst limiter (Settings → Commands → Min gap), and anything that hits the limit waits in the queue and is retried instead of being dropped.

**Long messages:** if the `ENC1.…` token would not fit in one TF2 chat message (127 chars),
the text is split and sent as several `ENC1.…` tokens, one per chat line. Each token
decrypts on its own and the other app relays each decrypted chunk, so the full message
still arrives.

Sidebar → **Encryption**. Two people set the **same shared key** in their apps — type one or
press **Generate** (24 characters in 6 groups, e.g. `K7QM-3XPD-…`), then press **Apply**.
The page shows a **fingerprint** (`AB12-CD34`): if it matches on both sides you typed the
same key. The key is stored DPAPI-encrypted and never logged.

- `/encrypt meet at spawn` → encrypts with the shared key and sends `ENC1.<base64url>` to
  public chat (`/encrypt-team`, `/encrypt-party` also work).
  ChaCha20-Poly1305, key = SHA-256 of the shared key, random 12-byte nonce per message.
- Any app with the same key detects the `ENC1.` token in incoming chat, decrypts it, shows
  the plaintext in the Translator feed and relays `[ENC] Name: text` to your relay channel
  (party chat by default) when *Relay decrypted incoming messages* is on.
- `/decrypt ENC1.…` decrypts a token and posts the text to party chat as `[DEC] …` so you see
  it in-game (`/decrypt-team` / `/decrypt-public` override the channel).
- Tokens are never sent to translation providers and never treated as Morse.
- A message with a different key (or tampered ciphertext) fails authentication: nothing is
  relayed or translated; the feed shows "could not be decrypted".
- Limit: the token must fit one TF2 chat message — about 60 characters of plaintext.
  Longer messages are refused with a clear message before anything is sent.

## 8. The app pages

- **Translator** — the live feed of everything the app saw or sent (newest first).
  - Search box + channel filter (*All channels / Public / Team / Party*) + *Clear feed*. The feed is
also cleared automatically on every restart (starts empty when the app launches).
  - Each entry: language tag (or OUT), player, channel, time, delivery status, the original
    text and `→ translation`. **Details** expands the complete text and every sent segment
    (and a Retry button for failed entries).
  - Bottom: **Message or /command…** input + **Send** — same commands as chat, without
    touching TF2 chat.
  - Top: queue strip when messages are waiting (progress, Pause/Resume, Clear).
  - A status line under the input shows the last engine notice (e.g. "Sent привет to public").
- **Killfeed** (off by default — enable in *Settings → LIVE KILLFEED → Show the Killfeed tab*) — live kill feed in in-game order, **Killer + Assister [weapon] → Victim**, with class labels, team colours and badges:
  - **LIVE** rows — instant from `console.log`: killer, class guess from the killing weapon, weapon, CRIT/HEADSHOT badge, victim. Provisional `DOMINATION` / `REVENGE` badges use the 4-unanswered-kills rule (a victim killing you resets your progress; assists learned from the demo count toward later predictions).
  - **Demo rows** — after TF2 flushes its demo write buffer (about 6–30 s later): `ASSIST` name, exact `DOMINATION` / `ASSIST DOM` / `REVENGE` / `ASSIST REV` / `FEIGN` / `AUS` flags, `CRIT` / `MINI-CRIT`, `HEADSHOT` / `BACKSTAB` / `DECAP`, classes and team colours.
  - Kills before the round goes active (`teamplay_round_start` → `teamplay_round_active`) are skipped and never logged. Header shows map, demo file, kills, assists, dom/revenge, pre-round skipped and how long ago the demo flushed.
  - Needs Demo Support auto-recording (`ds_enable 2`, TF2's default) or a manual `record` demo in `tf\`; without a demo only the instant console rows appear. No DLL injection, no memory reads.
- **Commands** — the command reference: language commands (every valid code), `/detect`, `/morse`, `/decode`, `/encrypt`, `/decrypt`, `/languages`, `/help`, the `-team` / `-party` / `-public` suffixes and where to type them.
- **Encryption** — shared key, fingerprint, relay toggle, usage notes.
- **Settings** — RCON / TF2 folder, LIVE KILLFEED (Killfeed tab toggle), Translation (provider + key,
  target language, incoming channels, relay destination, Morse options), Trash talk, Death say,
  Commands (chat commands, min gap), About & updates (version, *Check for updates* / *Update &
  restart*, debug log, data folder).

## 9. Updates

On startup (and via *Check for updates*) the app asks the GitHub releases API
(`Repurify/tf2-chat-companion`) for the latest release. When the tag is newer than the
running version a **Update & restart** button appears in the sidebar and in
Settings → About & updates (with an orange ping dot on the Settings nav item); it downloads
the release `.exe`, swaps the running executable in place and restarts. `*.exe.old` is
removed on the next start. The check is anonymous — it needs a public repository/releases.

## 10. Troubleshooting

| Symptom | Cause / fix |
|---|---|
| "Timed out waiting for the RCON auth response" | TF2 isn't in a map yet, or the RCON password/port doesn't match your `autoexec.cfg`. Check those and press Reconnect — other RCON tools running at the same time are fine. |
| RCON offline / refused | TF2 not running, `-usercon` missing, or `autoexec.cfg` did not start RCON (`ip 0.0.0.0`, `hostport 27015`, `rcon_password`, `net_start`). |
| Console log says file not found | Set TF2 folder (*Auto-detect*) or the `console.log` path. Add `-condebug` to launch options. |
| Chat works but commands do nothing | Your message must come from your own player line in `console.log`. In party chat you must be in a party; the app sends `tf_mm_partyclient_debug 1` automatically when RCON is connected. Check *Run /commands typed in TF2 chat* is ticked. |
| Command reply doesn't appear immediately | TF2's chat throttle — the app waits ~1.5 s, and longer after a burst. Watch the queue strip. |
| Party chat messages show as `[U:1:…]` names | The SteamID couldn't be resolved yet; the RCON `status` list resolves players on your server (cached in `names.json`). |
| Nothing translated from party chat | Party chat is only visible with `tf_mm_partyclient_debug 1` (sent automatically); requires RCON connected. |
| Translations fail | Check your internet connection / API key. Failed translations are kept in the feed with a Retry button and nothing incomplete is sent. |
| Log stopped updating | The app re-issues `con_logfile console.log` on idle and map load; if it persists add `-condebug` to launch options. |

## 11. Privacy and security

- No telemetry, no accounts, no Steam credentials. Chat text is sent only to the translation
  provider you selected (or nowhere if translation is off).
- RCON password, provider API keys and the encryption key are stored DPAPI-encrypted for the
  current Windows user, masked in the UI, never logged.
- The app never modifies game files, never injects into the game, never runs arbitrary
  console commands received from chat, and strips/replaces quotes and control characters
  before sending any `say`/`say_team`/`say_party` command.
- Console log content is never uploaded; only individual messages are sent to the
  translation provider for translation.

## 12. Uninstall

Delete `TF2 Chat Companion.exe` and the folder `%APPDATA%\TF2ChatCompanion`
(plus `%APPDATA%\TF2ChatTranslator` if an old install left it behind). Nothing else
is touched (no registry keys, no game files, no cfg edits).
