# Implementation Plan — Babbles (v1, Windows)

Source of truth: [PRD.md](file:///e:/GIT/Babbles/docs/PRD.md) and [TRD.md](file:///e:/GIT/Babbles/docs/TRD.md).
Do **not** build F14, F15, or Linux support in v1.

## Prerequisites (Before M0)

- Install **Rust stable** (`x86_64-pc-windows-msvc`, edition 2024 support) and **Visual Studio Build Tools (C++ workload)**.
- Build `tinyasr` at pinned commit `388ffb2eb7d3ba39d9c6b39272f2d6a47b1dc454` and verify its public API.

---

## M0 — Benchmark (Go / No-Go)

**Goal:** Command-line tool that runs WAV files and reports WER, glossary hits, realtime factor (speed), latency, and memory across `en-es-it-pt` and `en-ru-uk`, threads `1 / 2 / 4`, and beam `1 / 4`.

| Task | PRD IDs | Crates | Acceptance Test |
| --- | --- | --- | --- |
| M0.1 Create Cargo workspace skeleton (`core`, `audio`, `engine`, `actions`, `platform`, `app`, `bench`) with pinned deps & `Cargo.lock` | — | workspace | `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` pass; `core`/`audio`/`engine`/`actions` have zero Windows/Tauri deps |
| M0.2 Wrap `tinyasr` (`Models::load_file`, `set_threads`, `Session::new`, `set_context_phrases`, `push`, `finish`) without `tinypar` | F3, F10 | `engine` | Unit/integration test loads model & runs 1 s silence warmup |
| M0.3 Implement WAV runner with WER, glossary hit rate, RTF, latency (p50/p95), and peak RSS | F3, F10 | `bench` | Runs matrix: 2 packs × 3 thread counts × 2 beam widths; outputs CSV/Markdown table |
| M0.4 Provide 100 English sentences to record (daily prose, technical terms, names) | F3, F10 | `docs` | File saved with ground-truth transcripts & glossary term list |
| M0.5 Run benchmark on user's WAV recordings & report against PRD targets | F3, F10 | `bench` | Report reviewed and approved by user before M1 begins |

---

## M1 — Live Engine

**Goal:** Live microphone to terminal with `partial` and `commit` events, timing logs, and a dropped-sample counter.

| Task | PRD IDs | Crates | Acceptance Test |
| --- | --- | --- | --- |
| M1.1 Lock-free ring buffer (`rtrb`, ≥10 s capacity) + `cpal` capture (mono `f32`, native format, no locks/alloc/log/I/O in callback) | F2 | `audio` | Unit test verifies ring overflow counter increments; callback contains zero locks/allocs |
| M1.2 Resampler (`rubato` to 16 kHz) + 300 ms pre-roll ring + RMS level meter (20 ms, dB→0..1, noise floor) | F2, F5 | `audio` | Unit tests verify 48 kHz→16 kHz output rate and level meter silence/tone response |
| M1.3 Dedicated engine thread waking every ~20 ms, sleeping when idle, emitting session-ID-tagged `partial`, `commit`, `eou`, and level events | F3 | `engine` | Live CLI prints partial/commit events with timings; zero dropped samples over 30-minute run |
| M1.4 Device loss handling & recovery | F2 | `audio`, `engine` | Unplugging mic emits error event, preserves recognized text, retries default device without crashing |

---

## M2 — Dictation (Core App)

**Goal:** F1 to F8 and F13 working daily on Windows, including pill prototype approval before wiring it in.

| Task | PRD IDs | Crates | Acceptance Test |
| --- | --- | --- | --- |
| M2.1 Session state machine (`Idle`, `Listening (hold/toggle)`, `Finalizing`, `Inserting`), 200 ms debounce, 60 s toggle silence timeout, session-ID filtering | F1, F6, F13 | `core` | Exhaustive unit tests covering all transitions, auto-repeat ignore, Esc cancel, and focus-change handling |
| M2.2 TOML config loader/saver (atomic write, invalid-file backup & fallback to defaults) | F1, F13 | `core` | Unit tests for valid, missing, and corrupt TOML files |
| M2.3 Windows `WH_KEYBOARD_LL` hook (exact modifier match, AltGr handling, swallow Space, Esc only while active, sleep/lock reset) | F1, F6, F13 | `platform` | Manual verification in normal apps: Ctrl+Alt+Space never triggers PTT; Esc cancels cleanly |
| M2.4 Windows text insertion (`SendInput` Unicode ≤500 chars, clipboard paste fallback >500 chars or paste list, wait for modifier release, elevated check, never send Enter/newline) | F4, F8 | `platform` | Manual pass in Chrome, Edge, VS Code, Notepad, Word, and Windows Terminal; elevated app shows Copy |
| M2.5 Recording pill visual prototype (HTML/Canvas, spring appear, line→7–9 bars, shimmer, checkmark, reduced motion) | F5 | `app` | User approves working prototype before wiring into Tauri |
| M2.6 Wire Tauri 2 shell: transparent `WS_EX_NOACTIVATE` top-center pill, tray icon (pause/settings/quit), Copy/reinsert last dictation | F5, F7, F8 | `app` | Pill never steals focus; bars settle within 300 ms of silence; pause releases mic; no dropped audio |

---

## M3 — Version 1

**Goal:** F9 to F12, settings UI, first-run setup, verified model download, and per-user installer.

| Task | PRD IDs | Crates | Acceptance Test |
| --- | --- | --- | --- |
| M3.1 Glossary UI & wiring to `Session::set_context_phrases` | F10 | `engine`, `app` | Benchmark confirms glossary terms hit ≥80% without new false matches |
| M3.2 Whole-word, case-insensitive single-pass text replacements on final text only | F11 | `actions`, `app` | Unit tests for word boundaries, case-insensitivity, overlapping terms; never modifies partials |
| M3.3 Command mode (`Ctrl+Shift+Space`): `open_app`, `open_url` (http/https only), `keys` (no shell execution) | F12 | `actions`, `platform`, `app` | Unit tests verify exact match & rejection of shell strings; unmatched shows "unknown command" |
| M3.4 Settings UI for hotkeys, mic device, pre-roll, threads, beam, glossary, replacements, commands | F1, F2, F7, F10–F13 | `app` | Changes persist atomically to `%APPDATA%` and apply without manual file edits |
| M3.5 First-run setup: mic test, hotkey selection, verified SHA-256 model download & atomic decompress/rename | F9 | `app` | Clean PC setup completes without editing files; corrupted hash rejected |
| M3.6 Per-user Windows installer (no admin rights) with TinyASR, Silero VAD, and dependency license notices | F9 | `app` | All P0 and P1 checks pass on a clean Windows PC |
