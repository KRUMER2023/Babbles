# TRD: desktop voice tool, version 1

Version 1 is a single Windows process in Rust, with TinyASR on a dedicated thread and a Tauri 2 interface for the pill, tray and settings. This document says how to build the requirements in the PRD tab. The same core moves to Linux by replacing the platform layer.

TinyASR interfaces below were read from the source at commit `388ffb2eb7d3ba39d9c6b39272f2d6a47b1dc454`. Nothing has been compiled or measured yet.

## Baseline

| Item | Decision |
| --- | --- |
| Target | Windows 10 22H2 and Windows 11, x86_64 (proposed until your PC is known) |
| Minimum CPU | AVX2, with 4 cores recommended (proposed) |
| Toolchain | Stable Rust, MSVC target, edition 2024 support |
| Dependency | `tinyasr` from Git, pinned to the commit above |
| Packaging | Per-user installer, no administrator rights |

## Components

```
crates/
  core/       state machine, messages, config types (no OS code)
  audio/      capture, ring buffer, resampler, level meter
  engine/     TinyASR models and sessions
  platform/   hotkeys, text insertion, focus, clipboard
  actions/    replacements and commands
  app/        Tauri shell: pill, tray, settings, wiring
  bench/      WAV runner, accuracy and latency reports
```

`core`, `audio`, `engine` and `actions` must build on Linux from the first commit. Run that build in CI.

## Threads and data flow

| Thread | Owns | Input | Output |
| --- | --- | --- | --- |
| Hook | Keyboard hook and message loop | Key events | Hotkey messages |
| Audio callback | Producer side of the ring | Microphone frames | Samples in the ring |
| Engine | Models, session, resampler | Ring and control messages | Transcript and level events |
| Controller | State machine | Hotkeys and engine events | Commands to other parts |
| Output | Clipboard and SendInput | Final text | Success or failure |
| UI | Tauri windows and tray | UI events | Settings changes |

- The ring holds at least 10 seconds of mono samples. Overflow is counted and shown as an error, never silently ignored.
- The engine wakes about every 20 ms while capturing and sleeps on its channel when idle.
- Every message carries a session ID, so late results from a cancelled session are dropped.

## Session state machine

| State | Event | Next | Action |
| --- | --- | --- | --- |
| Idle | Push-to-talk down | Listening (hold) | Record target window, start session, show pill |
| Idle | Toggle pressed | Listening (toggle) | Same |
| Listening (hold) | Key up | Finalizing | Drain ring, call `finish()` |
| Listening (toggle) | Toggle pressed | Finalizing | Drain ring, call `finish()` |
| Listening (toggle) | Pause commit | Listening (toggle) | Queue text for output |
| Finalizing | Final events | Inserting | Apply replacements, send text |
| Inserting | Success or failure | Idle | Keep last text, update pill |
| Any active | Esc | Idle | Drop session, discard queued text |

Auto-repeat key events are ignored. A push-to-talk press under 200 ms is discarded.

## Audio

- Capture with `cpal` in the device’s native format. The callback converts to mono `f32` and writes to `rtrb`.
- The engine resamples to 16 kHz with `rubato`.
- While armed, keep the stream open with a 300 ms pre-roll. With pre-roll off or the app paused, close the stream.
- On device loss, end the session, keep recognized text and retry the default device.
- Level meter: RMS over 20 ms, mapped from decibels to 0 to 1, with a calibrated noise floor. Send at 30 to 60 Hz.

## Recognition engine

```rust
let mut models = Models::load_file(asr_path, vad_path)?;
models.set_threads(threads);            // before any session

let opt = Options { clock: Some(monotonic), beam: 4, ..Options::default() };
let mut session = Session::new(&models, "en", opt)?;
session.set_context_phrases(&glossary, 0.0); // 0.0 = default score
let events = session.push(&pcm16k);
let last = session.finish();            // a session is used once
```

| Event | Handling |
| --- | --- |
| `Commit(words)` | Final. Buffer in push-to-talk; queue for typing in toggle mode |
| `Partial { open, tail }` | Preview only, never typed |
| `Eou { at, p }` | Log timing only; `Commit` drives output |
| `Replace(words)` | Must not occur, because `tinypar` is not loaded |

- Leave `tinypar` off in version 1. It can rewrite committed words and add line breaks, which is unsafe for text already typed.
- Join words with a space unless `join` is set.
- `push` does the decoding on the calling thread, so it never runs on the UI or audio thread.
- The glossary biases the full-context pass only, so live preview may not show it.
- Warm up with one second of silence through a throwaway session.
- Default threads: 2, then set from the M0 benchmark.

## Hotkeys

Use a `WH_KEYBOARD_LL` hook, because push-to-talk needs key-up events.

- The callback only compares keys and posts a message. Windows can drop a slow hook.
- Match modifiers exactly. Swallow the Space press and release for a matched shortcut.
- Treat AltGr (reported as Ctrl + right Alt) as not matching Ctrl + Alt.
- Capture Esc only while a session is active.
- Reset key state on session lock, sleep and resume to avoid a stuck hotkey.
- Command mode: proposed default Ctrl + Shift + Space, configurable.

## Text insertion

1. Wait until Ctrl, Alt and Shift are released, or the injected text can trigger shortcuts.
2. Check that the foreground window is still the recorded target. If not, keep the text and offer Copy.
3. Check whether the target runs elevated. `SendInput` does not clearly report this block, so test before sending.
4. Up to 500 characters: send UTF-16 units with `KEYEVENTF_UNICODE`.
5. Longer text, or apps on a paste list: set the clipboard, send Ctrl + V, then restore the previous text.
6. Never send Enter or newline characters.

Restoring non-text clipboard content is not guaranteed. In that case, ask before using paste.

## Pill and interface

- A pre-created, transparent, always-on-top window with no taskbar entry. It stays hidden when idle.
- Apply `WS_EX_NOACTIVATE` so it cannot take focus. Ignore cursor events except when Copy is shown.
- Position at the top center of the target window’s monitor, using per-monitor DPI.
- Draw bars on a canvas with `requestAnimationFrame`. Interpolate between level messages and use spring easing.
- Stop all animation work while hidden.
- Web content is bundled locally. No remote scripts or network access from the interface.

## Commands and replacements

Replacements match whole words, ignoring case, in one pass on final text. Commands match a complete normalized utterance against the user’s list.

| Action type | Parameter |
| --- | --- |
| `open_app` | Executable path |
| `open_url` | `http` or `https` address |
| `keys` | A named key combination |

No action passes recognized speech to a shell. Unmatched speech shows “unknown command”.

## Configuration and storage

Files live under `%APPDATA%` for settings and `%LOCALAPPDATA%` for models and logs. The app name is still open.

```toml
[hotkeys]
push_to_talk = "Ctrl+Space"
toggle = "Ctrl+Alt+Space"
command = "Ctrl+Shift+Space"

[audio]
device = "default"
preroll_ms = 300

[engine]
model = "en-es-it-pt"   # final choice after M0
threads = 2
beam = 4

[toggle]
silence_timeout_s = 60

[glossary]
phrases = []
```

Write settings atomically. An invalid file falls back to defaults and is preserved for repair.

## Models, security and logging

- Download the gzipped recognizer and `silero_vad.onnx` from the pinned repository commit.
- Verify a SHA-256 hash shipped with the app, decompress to a temporary file, then rename.
- Logs hold timings, state changes, error codes and buffer overflows. They never hold audio, text, key presses or window titles.
- Include TinyASR, Silero VAD and other license notices in the installer.

## Errors

| Failure | Behavior |
| --- | --- |
| Model missing or corrupt | Disable talking and offer download |
| Microphone blocked or missing | Pill message with a link to Windows microphone settings |
| Hook cannot be installed | Tray error and restart option |
| Insertion fails | Keep text in memory and offer Copy |
| Engine thread panics | Restart the app process; TinyASR’s release profile aborts on panic, so confirm ours |

## Testing

| Level | Covers |
| --- | --- |
| Unit | State machine, shortcut matching, replacements, config |
| Replay | WAV files fed through `engine`: word error rate and glossary hits |
| Latency | Timestamps at key up, `finish()` return and last character sent |
| Integration | Insertion into each app named in F4 |
| Soak | 8 hours, repeated sessions, sleep and device changes |

Latency and accuracy pass marks are the ones in the PRD.

## Traceability and build order

| PRD items | Crates | Milestone |
| --- | --- | --- |
| Benchmark | engine, bench | M0 |
| F2, F3 | audio, engine | M1 |
| F1, F13, F4, F6, F8 | core, platform | M2 |
| F5, F7 | app | M2 |
| F9, F10, F11, F12 | app, engine, actions | M3 |
| F14, F15 | Not designed yet (P2) | Later |

## Linux changes

Replace only `platform` and packaging. X11 uses XInput2 and XTest. Wayland needs the GlobalShortcuts portal or evdev, and libei or uinput for typing. Pill placement and focus behavior depend on the compositor, so prototype them before committing to a desktop.
