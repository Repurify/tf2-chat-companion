# Test report — TF2 Chat Translator

Date: 2026-12-17. Host: Windows 11, Rust stable (MSVC). Game: Team Fortress 2 64-bit client
(`tf_win64.exe`) in a Steam library folder, `console.log` 36 MB of
history at test time.

Everything below was actually executed. Items that could not be executed are listed as
**not tested** with the reason.

## 1. Automated tests

### 1.1 Unit tests — `cargo test` → **84 passed, 0 failed**

Covering: RCON packet encode/decode and multi-packet/response handling, chat line parser
(public / dead / team / dead-team / party-debug formats, names with symbols, false-positive
rejection), slash-command parser (language codes, `-team`/`-party`/`-public` suffixes,
unknown commands), Morse encode/decode (letters, digits, punctuation, invalid input),
segmenter (single fit, 2/3+ parts, prefixes, numbering, long unbroken text, CJK, emoji,
UTF-8 byte budget, prefix shortening, content preservation), language detection (Cyrillic
refinement, English skip, short-slang floor), config defaults/validation, DPAPI round-trip,
translation cache, queue/rate-limiter logic, echo suppression, SteamID3→SteamID64 and status
line parsing, command help text.

### 1.2 End-to-end suite — `tf2ct e2e` → **24 / 24 passed**

Real engine thread, real monitor thread, real HTTP translation (Google free endpoint), mock
RCON TCP server on `127.0.0.1:57404`, temp `console.log`, isolated `APPDATA`.

| # | Check | Result |
|---|---|---|
| 1 | engine connects RCON and starts console monitor | PASS |
| 2 | incoming Russian is detected, translated and relayed to party chat (`say_party "[RU] Влад: Hi, how are you?"`) | PASS |
| 3 | incoming English is skipped (not translated) | PASS |
| 4 | duplicate console lines produce one relay | PASS |
| 5 | loop prevention: relayed output is not translated again | PASS |
| 6 | incoming Morse is decoded and relayed (`[MORSE DECODED] MorseGuy: HELLO`) | PASS |
| 7 | `/ru` translates and sends to public chat with correct quotes | PASS |
| 8 | `/morse` encodes and sends publicly | PASS |
| 9 | own-player chat command `/morse SOS` runs; `/exec` and plain chat are ignored | PASS |
| 10 | `/morse-team` sends to team chat, `/morse-party` to party chat | PASS |
| 11 | party chat (debug log line `[PartyClientDbg] [Chat] …`) is translated and relayed with the resolved persona name | PASS |
| 12 | own `/command` typed in party chat runs (own SteamID learned from the party echo) | PASS |
| 13 | `/decode` returns HELLO | PASS |
| 14 | `/detect` reports Spanish | PASS |
| 15 | `/help` lists commands | PASS |
| 16 | unknown `/exec` and `/rcon_password` are rejected and never sent | PASS |
| 17 | concurrent players: complete multi-part group first, arrival order kept, chunks not interleaved | PASS |
| 18 | RCON disconnect mid-delivery is detected and the queue pauses | PASS |
| 19 | resume after reconnect sends only the remaining segments, no duplicates, numbered in order | PASS |
| 20 | translation failure: no incomplete output sent, failure recorded | PASS |
| 21 | restart: feed is cleared (history.jsonl emptied at startup), old console.log lines not replayed | PASS |
| 22 | `/encrypt` sends an ENC1 token that decrypts with the same shared key | PASS |
| 23 | incoming ENC1 message is decrypted and relayed to party chat as `[ENC] Name: text` | PASS |
| 24 | ENC1 message encrypted with a different key is not relayed or translated | PASS |

Segment lengths verified in the long-message tests: 123 chars/123 bytes and 110/110
(≤ 127 limit, prefix + `(i/n)` included).

### 1.3 Replay — `tf2ct replay <console.log>`

Parsed 13,761 chat lines from the real 36 MB log (12,082 public, 1,679 team, 0 party — the
pre-`tf_mm_partyclient_debug` log has no party lines by design). Used to tune the Cyrillic
language refinement (short Russian lines were being detected as Bulgarian/Ukrainian/Serbian).

## 2. Live tests against the running game

Setup: TF2 client on a local listen server (`itemtest`, `plr_hightower`) and in a real casual
match; app running alongside with normal (non-elevated) rights; RCON 127.0.0.1:27015.

| What | How | Actual result | Status |
|---|---|---|---|
| Detect running TF2 / auto-detect install | first run | TF2 folder auto-detected from the `steamapps\common\Team Fortress 2` layout, console.log found | PASS |
| Client RCON connect + auth | Dashboard → Test / auto-connect | Connected, 12–1966 ms auth latency; one client at a time enforced | PASS |
| Console log frozen (`con_logfile ""`) | observed log mtime stale; `con_logfile` query | app sent `con_logfile console.log` over RCON → log resumed; re-issue idempotent (no truncation) | PASS (fixed) |
| `tf_mm_partyclient_debug 1` auto-enable | RCON query after connect | cvar present, set to 1 alongside `con_logfile` | PASS |
| Incoming Russian → English → party chat (casual) | real casual match, public chat by another player (Russian lines asking about item trading in public chat) | app translated and sent `say_party "Does anyone sell Cases?"` / `"I'll pay Metals!"`; both accepted by client; visible in party chat | PASS |
| Incoming English not translated | casual public chat (English lines) | skipped (no translation, no relay) | PASS |
| `/ru hey` typed in public/team chat | typed in game | app read own line → translated `привет` → `say "привет"` to public chat → appeared in chat | PASS (after throttle fix, see §3) |
| `/morse hey` typed in **party chat** | typed in game while in a party (casual) | `[PartyClientDbg] [Chat] [U:1:…] …: /morse hey` in console.log → app ran it → `say ".... . -.--"` to public chat, accepted | PASS |
| `/morse anyone speak morse?` typed in party chat | typed in game | sent `. - -. -.-- --- -. . / ... .--. . .- -.- / -- --- .-. ... . ..--..` to public | PASS |
| `/morse-team hey` / `/ru` variants | typed in game | `say_team` / `say` / `say_party` routed per suffix (team/public live, party via e2e) | PASS |
| Party chat with a second player | needs 2nd party member | **not tested** — live client was a party of one; the same debug-log line path handles all `MemberChat` senders | NOT TESTED |
| Chat throttle measurement | RCON `say` floods at 0.42 s / 0.55 s / 1.5 s spacing | messages < ~1 s apart silently dropped; ~4 in a row then ~5 s lockout — see RESEARCH §3 | measured, limiter tuned |
| Own echo suppression | app log after relay | "suppressed own echo" lines; relayed text never re-translated | PASS |
| Overlay hotkey + window (removed in 1.2.1) | keybd_event Ctrl+Shift+F11 (test config) | "Quick Command" always-on-top window opened, input sent | PASS (feature dropped - focus steal in fullscreen) |
| GUI with demo log (isolated APPDATA) | demo console.log with ru/team/party/de/ja/morse/long lines | entries 1–7 produced, UI pages render | PASS |

## 3. Defects found during testing and fixed

1. **Replies dropped by TF2's chat throttle.** `/ru hey` produced `привет` in the app but
   nothing appeared in chat. Log showed the RCON `say` was accepted — TF2's server-side
   throttle silently drops messages sent < ~1 s after another. Fixed by measuring the rule,
   raising the limiter to 1200 ms gap / 2 per 10 s burst, making own chat lines consume
   tokens, and delaying replies ≥ 1.35 s after any own chat line.
2. **`con_logfile` is `""` after some sessions** → log frozen. Fixed: app re-issues
   `con_logfile console.log` on connect, map-load markers and idle.
3. **Party chat invisible.** Fixed via `tf_mm_partyclient_debug 1` + new parser for
   `[PartyClientDbg] [Chat] …` lines + SteamID→name resolution (`status` list, XML fallback).
4. **Old console.log not valid UTF-8** in replay → lossy read.
5. **Short Cyrillic detected as bg/uk/sr** → Cyrillic refinement in `lang.rs`.
6. **Test-side segment assertions** counted `(1/N)` prefixes — test helper fixed.

## 4. Not tested / limitations

* Party chat with a second party member (no second account/player available).
* DeepL and LibreTranslate providers against real API keys (no keys present); their request
  building and fallback are covered by unit tests only.
* Multi-segment delivery in a live server (covered by the e2e suite; single segments verified
  live).
* Very long usernames live (unit-tested prefix shortening).
* The free Google endpoint's behaviour under heavy load over time.
* Shared-key encryption with a second person live (both sides ran the same code path in the
  e2e suite; `/encrypt` was also verified to produce a decryptable `ENC1.` token in the mock
  RCON chat).
* The self-updater against a real published GitHub release (the check path returns
  "no release published yet" while the repository is private; version comparison is unit
  tested).