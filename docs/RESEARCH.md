# Technical research — TF2 Chat Translator

This document records what was investigated before and during development, what is confirmed
by testing against a live TF2 client, and what remains unverified. Nothing in the app relies
on a capability that was not demonstrated.

Environment used for all live verification: Windows 11, Team Fortress 2 64-bit client
(`tf_win64.exe`, Dec 2026 build), listen server started through the client console with
`ip 0.0.0.0`, `hostport 27015`, `rcon_password "…"`, `net_start` in `autoexec.cfg`
(e.g. `C:\Program Files (x86)\Steam\steamapps\common\Team Fortress 2\tf\cfg\autoexec.cfg`).

## 1. Prior art investigated

| Project | What was learned |
|---|---|
| **TF2-Monitor** — github.com/Bash-09/TF2-Monitor | A companion tool that attaches to a running TF2 client: reads the console log file written with `-condebug`, and talks to the client's RCON (`-usercon`) for actions. This confirmed the general architecture: external process, no game-file edits, one RCON client at a time. |
| **tf2mon** — github.com/russellane/tf2mon | Console-log tailer with incremental reads and line parsing. Confirmed that the log is append-only text whose parse must tolerate rotation/truncation when TF2 restarts. |
| **GameTracking-TF2** — github.com/SteamTracking/GameTracking-TF2 | Tracked TF2 script/convar files; used to confirm `say`, `say_team`, `say_party` are client commands (`say_party` described as "Send a message to the user's party, if they have one"), and that `con_logfile` controls the log target. |
| **Team Fortress Wiki — Text chat** | Documented: 3 chat types, console commands `say` / `say_team` / `say_party`, maximum message length 127 characters, `"` becomes `'`, and the anti-spam rule "after sending 2-3 messages in a row, players must wait 5 seconds". Each of these was re-verified empirically where possible (see §3). |
| **TF2 client source (2020 leak mirror, `mastercomfig/tc2`)** | `src/game/client/tf/tf_partyclient.cpp`, `tf_hud_chat.cpp`, `tf_gc_client.cpp` — used to establish how party chat is sent/received/rendered and how the party-client debug log works (see §4). |

## 2. TF2 integration methods (confirmed)

### 2.1 Client RCON (`-usercon`)

* TF2's embedded client RCON listens on the `hostport` given in the client config once
  `net_start` runs with `rcon_password` set. `-usercon` on the launch options enables the
  client console interface for remote tools.
* Protocol: Source RCON over TCP — 4-byte little-endian size, 4-byte id, 4-byte type,
  payload, two NULs. `SERVERDATA_AUTH` (3) + empty `SERVERDATA_RESPONSE_VALUE`; auth failure
  is answered with id −1. `SERVERDATA_EXECCOMMAND` (2) executes a client console command.
* **Multiple simultaneous clients:** TF2's client RCON accepts several connections at once.
  Verified live: three established connections to the same `hostport` coexisted (the translator
  plus Demo Analyzer and another RCON tool). An earlier note here claiming only one client is
  accepted was wrong — the timeout seen then was TF2 not being in a map / wrong credentials.
  Only the translator itself must not run twice (two copies would translate and send the same
  chat lines).
* **Multi-packet replies:** long output (e.g. `status`, `cvarlist`) arrives as several
  response packets with the same id. The client accumulates them.
* Commands used by the app: `say "text"`, `say_team "text"`, `say_party "text"`, `echo`,
  `name`, `status`, `con_logfile <file>`, `tf_mm_partyclient_debug 1`.
* **A submitted command is not proof of delivery.** RCON only tells us the packet was sent
  and the client replied. TF2's server-side chat throttle can still drop the message
  silently, and the chat HUD does not echo the local player's `say` text back into
  `console.log` for public/team chat in all cases. The UI therefore says "segments accepted
  by the client" rather than "delivered".

### 2.2 Console log (`-condebug` / `con_logfile`)

* The log file is `<TF2>/tf/console.log`. `-condebug` forces it; without it the cvar
  `con_logfile` decides. On this machine `con_logfile` was `""` after a session (log frozen),
  so the app re-issues `con_logfile console.log` over RCON when connecting, after map-load
  markers (`Redownloading all lightmaps`, `Connected to `, `Map change`, `**** Map`,
  `EntSelectSpawnPoint`) and when the log has been idle. Verified idempotent: re-issuing does
  not truncate or reset the existing file.
* Observed chat line formats (public/team):
  * `Player Name :  message` (public)
  * `*DEAD* Player Name :  message` (public, dead)
  * `(TEAM) Player Name :  message`
  * `*DEAD*(TEAM) Player Name :  message` — parsed with prefix stripping; `[DEAD]` text kept
* The local player's own chat lines are echoed into the log in the same format, including
  the literal text of `/commands` typed in chat. That is the basis for chat-command support
  (§5) — the command is seen *after* TF2 has already sent it to the channel.
* The log has no timestamps by default and can contain arbitrary console noise; the parser
  is a strict whitelist of the chat formats above.

### 2.3 Party chat (the hard part)

Initial evidence: a 36 MB `console.log` covering days of play contained ~13,760 parsed chat
lines (12,082 public, 1,679 team, **0 party**) even though party chat had been used. Typing
`/morse hey` in party chat while the app ran produced nothing in the log and nothing in the
app.

Source analysis of `tf_hud_chat.cpp` (`CHudChat::FireGameEvent`, `party_chat` event) shows
party chat is rendered straight into the HUD chat panel with `RenderPartyChatMessage` /
`GetChatHistory()->InsertString(...)`; it never passes through the SayText2/console print
path, so it never reaches `console.log`. `net_showevents 2` (engine game-event dump, which
would include `party_chat`) is **cheat-flagged** and refused in multiplayer
("Can't use cheat cvar net_showevents in multiplayer").

Working route — `tf_partyclient.cpp`:

```
void CTFPartyClient::SendPartyChat(const char* pszMessage)   // your own party chat
void CTFPartyClient::ReceivedPartyChatMsg(CMsgPartyChatMsg&) // incoming from the GC
void CTFPartyClient::PostChatGameEvent(...) {
    IGameEvent* pEvent = gameeventmanager->CreateEvent("party_chat");
    ... SetString("text", pszText) ...
    gameeventmanager->FireEventClientSide(pEvent);
    PartyDbg( "[Chat] %s [%s (%d)]: %s\n", steamID.Render(), typeName, type, pszText );
}
#define PartyDbg(...) do { if ( BPartyDbg() ) { Msg( "[PartyClientDbg] " __VA_ARGS__ ); } } while(false)
ConVar tf_mm_partyclient_debug( "tf_mm_partyclient_debug", "0" );
```

`tf_mm_partyclient_debug` is a plain **client** cvar (no cheat flag; confirmed present and
settable on the Dec 2026 client). With `tf_mm_partyclient_debug 1`, every party chat message —
incoming and your own GC echo — is printed to the console and therefore to `console.log`:

```
[PartyClientDbg] [Chat] [U:1:123456] [k_eTFPartyChatType_MemberChat (1)]: /morse hey
```

The app parses exactly this format (only `MemberChat` type; join/leave/system events and the
`Sent party chat:` debug block are ignored). The line carries a SteamID3, not a nickname, so
the app resolves `[U:1:…]` to a name by:

1. **RCON `status`** — `#  123 "Name"  [U:1:123456]  09:51 130 0 active` — local, no
   HTTP, covers party members in the same match; also identifies the local player's own
   SteamID (name matches the `name` cvar).
2. Fallback: Steam Community public profile XML
   (`https://steamcommunity.com/profiles/<steamid64>/?xml=1`, no API key) — can return HTTP
   429 when rate-limited.
3. Cached in `%APPDATA%\TF2ChatTranslator\names.json`; unresolved players keep their
   `[U:1:…]` placeholder.

Own party-chat lines are recognised by the own SteamID learned from `status` (or from the
echo of a `say_party` the app itself sent), so `/commands` typed in **party chat** work the
same as in public/team chat.

Unverified: party chat with a second party member (the live client was a party of one).

## 3. Measured TF2 chat limits and throttle

* **127 characters** per chat message (wiki). The segmenter enforces a character budget and
  a UTF-8 byte budget (configurable, default 127/127 with a 4-unit safety margin), because
  the console is byte-oriented: Cyrillic is 2 bytes/char, CJK 3. Prefix, `(i/n)` marker and
  separators are counted.
* **Throttle measured on a live listen server** via RCON `say`:
  * messages at t = 0 / 0.55 / 1.10 / 1.65 s → only #1 and #3 reached chat (a `say` less than
    ~1 s after another message is silently dropped);
  * six messages at 1.5 s spacing → the first four appeared, the last two did not (a lockout
    of ~5 s after a short burst, matching the wiki's "after 2-3 messages in a row").
* App defaults derived from this: minimum gap **1200 ms**, burst **2 per 10 s** token bucket;
  the local player's own chat lines consume tokens too, and after any own chat line the next
  send is held ≥ **1.35 s** so a reply never lands inside TF2's minimum gap. Multi-segment
  groups and multi-player queues inherit these paces.
* `"` in outgoing text is replaced with `'` (TF2 itself does this) and control characters
  become spaces before the text is wrapped in quotes — chat content can never break out of
  the `say "…"` argument or become a console command.

## 4. Slash-command interception — what is and is not possible

* **Not possible without modifying the game:** reading `console.log` (or anything external)
  cannot intercept keystrokes *before* TF2 submits the chat line. RCON cannot intercept
  input either; it only executes commands you send.
* What the app does instead (closest reliable alternatives, both implemented):
  1. **Own-chat command channel** — the local player's chat lines appear in `console.log`
     after submission (public/team directly; party through the debug line of §2.3). The app
     recognises only the whitelisted `/commands` and acts on them. Trade-off: the command
     text itself is visible in the channel it was typed into (as an ordinary chat line) —
     the command is not hidden from other players.
  2. **Compose box in the app** — the Translator page has a message/command input; typing
     a command there sends the result to the chosen channel without putting the command
     text in any chat. (An earlier always-on-top hotkey overlay was removed: it stole focus
     from fullscreen TF2 and could not be moved.)
* Arbitrary chat text is never executed: `commands::parse` maps only known verbs
  (`/ru…`, `/auto`, `/detect`, `/morse`, `/decode`, `/languages`, `/help`) plus a fixed
  `-team` / `-party` / `-public` suffix; everything else is ignored.

## 5. Translation options evaluated

| Option | Verdict |
|---|---|
| **Google Translate free web endpoint** (`translate.googleapis.com/translate_a/single?client=gtx`) | Default. No API key, good quality, auto-detects source. Unofficial endpoint — could change or rate-limit; a fallback and cache mitigate this. |
| **LibreTranslate** (libretranslate.com or self-hosted) | HTTP API with configurable URL (`http://127.0.0.1:5000` default) and optional API key. Self-hosted LibreTranslate is the supported **offline** route and can use Argos Translate models. |
| **DeepL API** (Free/Pro) | Best quality; needs an API key (stored DPAPI-encrypted). The free host is picked automatically from the key suffix (`:fx` = Free). |
| **Argos Translate** (Python package) | Offline, but per-direction model packages (~100 MB+) and a Python runtime — not bundled. Reachable through self-hosted LibreTranslate. |

Provider behaviour in the app:
* Interchangeable `translate::translate_with_chain` with configurable order and automatic
  fallback; the UI shows which provider produced the last translation.
* Per-provider input limits handled inside `translate.rs`: input is split at sentence
  boundaries to fit the limit, every part is translated, and the parts are joined back into
  the **complete** translation before TF2 segmentation (translate first, segment second).
* Persistent translation cache (`cache.json`); cache key = provider+src+tgt+text hash.
* Language detection is offline and separate from translation: `whatlang` 0.16 with a minimum
  confidence for Latin script, plus a Cyrillic refinement (distinctive letters and common
  words) that biases short Cyrillic lines to Russian instead of bg/uk/sr. English (target)
  and undetermined short Latin text are skipped entirely.

## 6. Unicode and message-length handling

* Segmentation operates on **grapheme clusters** (`unicode-segmentation`), so it never splits
  a multi-codepoint character (emoji, combining marks, ZWJ sequences).
* Sentence boundary → word boundary → grapheme boundary fallback order; CJK text without
  spaces is handled by the grapheme path.
* Both a character budget and a UTF-8 byte budget are enforced for every segment including
  its prefix (`[RU] Name (1/2): `). Over-long usernames are shortened with `…` at a grapheme
  boundary in the prefix; the complete username stays in the history record.
* A single unbreakable token longer than the budget is split at grapheme boundaries without
  loss (tested), never truncated silently.
* Morse is encoded before segmentation and split on token boundaries only (`long Morse`
  test).

## 7. Architecture (as implemented)

```
ConsoleLogMonitor ──lines──▶ ChatMessageParser ──▶ Engine (state machine)
                                                       │  language detect (lang.rs)
                                                       │  duplicate/echo suppression
                                                       │  TranslationManager (translate.rs)
                                                       │  MessageSegmenter (segment.rs)
                                                       │  MessageQueue / group scheduler
                                                       │  ChatMessageSender (rcon.rs)
                                                       ▼
                                                    HistoryStore (history.jsonl)

SlashCommandProcessor (commands.rs) ◀── own chat lines | compose box
MorseEncoderDecoder (morse.rs) — independent of translation
SettingsManager (config.rs + DPAPI) · ApplicationUI (app.rs) · Logging (app.log)
```

Threading: UI thread (egui) ↔ engine thread (channel messages `EngineMsg`), monitor thread
(log tailer), one short-lived worker per translation/name lookup, RCON I/O inside the engine
with a bounded command channel. No blocking network calls on the UI thread.

## 7b. Shared-key encryption design

- Goal: two people running the app can post messages only each other can read, without any
  server or key exchange — a pre-shared key typed into both apps.
- Cipher: **ChaCha20-Poly1305** (RustCrypto `chacha20poly1305` 0.10). Key = SHA-256 of the
  shared passphrase with a domain-separation prefix (`"tf2-chat-translator/enc/v1\0"`).
  Random 12-byte nonce per message (`getrandom`), 16-byte authentication tag.
- Wire format (must survive TF2 chat, 127-char limit, no quoting issues):
  `ENC1.<base64url-nopad(nonce || ciphertext || tag)>`. Fixed overhead 43 chars; with the
  123-char effective budget that leaves ~60 bytes of plaintext — one TF2 chat message.
  Longer messages are refused before anything is sent (no truncation, no multi-part
  ciphertext reassembly in v1).
- Detection: `crypto::extract_token` finds `ENC1.` followed by ≥16 base64url characters in
  any chat line. Encrypted lines bypass language detection, Morse detection and translation;
  they are decrypted (or recorded as undecryptable when the tag fails / key missing) and,
  with `encrypt_relay`, relayed as `[ENC] Name: plaintext`. Own outgoing `ENC1.` tokens are
  suppressed by the normal echo-fingerprint mechanism.
- Key storage: DPAPI-encrypted (`encryption_key_dpapi`), like the RCON password; the UI shows
  a short key fingerprint (first 4 bytes of the derived key, e.g. `AB12-CD34`) so two people
  can confirm they have the same key without reading it out.

## 7c. Self-update

- Checks `https://api.github.com/repos/Repurify/tf2-chat-translator/releases/latest`
  (anonymous, 8 s timeout) on startup and from *Check for updates*. Compares `tag_name`
  against `CARGO_PKG_VERSION` (`is_newer`: numeric dot comparison).
- Picks the first release asset whose name ends with `.exe`. Download (60 s timeout) is
  validated (`MZ` header, ≥ 512 KiB) and installed in place: rename the running exe to
  `*.exe.old`, write the new bytes to the original path, spawn it, exit. The `.old` file is
  removed on next start. Same flow as the TF2 Sound Studio updater.
- Because the releases endpoint is anonymous, a private repository returns 404 → shown as
  "no release published yet"; the update button appears once releases are reachable
  (public repo / public releases).

## 8. Sources

* Team Fortress Wiki — Text chat: https://wiki.teamfortress.com/wiki/Text_chat
* TF2-Monitor: https://github.com/Bash-09/TF2-Monitor
* tf2mon: https://github.com/russellane/tf2mon
* GameTracking-TF2: https://github.com/SteamTracking/GameTracking-TF2
* Argos Translate: https://github.com/argosopentech/argos-translate
* LibreTranslate: https://libretranslate.com/
* DeepL API: https://www.deepl.com/pro-api
* TF2 client source mirror used for the party-chat path: `mastercomfig/tc2`
  — `src/game/client/tf/tf_partyclient.cpp`, `src/game/client/tf/tf_hud_chat.cpp`
* Live measurements: §3 above, performed against the local TF2 client on 2026-12-17.