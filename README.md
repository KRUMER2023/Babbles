<div align="center">

  <img src="babbles_logo.ico" alt="Babbles Logo" width="84" />

  # Babbles

  ### *Hold a key, speak naturally, release — offline English dictation in ~0.3 seconds.*

  <p align="center">
    <strong>A lightweight, privacy-first, CPU-only Windows dictation app built in Rust on Telegram's TinyASR.<br />No cloud, no Python, no Electron, no WebView2 bloat — just a 2.8 MB native executable.</strong>
  </p>

  ![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011%20x64-0078D6?style=for-the-badge&logo=windows&logoColor=white)
  ![Rust](https://img.shields.io/badge/Rust-2024%20Edition-DEA584?style=for-the-badge&logo=rust&logoColor=black)
  ![TinyASR](https://img.shields.io/badge/Engine-TinyASR%20INT4-22D3EE?style=for-the-badge)
  ![Privacy](https://img.shields.io/badge/Mode-100%25%20Offline-4ADE80?style=for-the-badge)
  ![License](https://img.shields.io/badge/License-Apache%202.0-A78BFA?style=for-the-badge)

</div>

---

## 🧭 Table of Contents

- [💡 The Problem & The Solution](#-the-problem--the-solution)
- [✨ Key Features](#-key-features)
- [🧩 Architecture & Thread Model](#-architecture--thread-model)
- [⚡ Performance & Evaluations](#-performance--evaluations)
- [🛠️ Technical Challenges & Engineering Decisions](#️-technical-challenges--engineering-decisions)
- [🎛️ Controls, Pill States & Configuration](#️-controls-pill-states--configuration)
- [📁 Project Directory Structure](#-project-directory-structure)
- [🚀 Quickstart & Build](#-quickstart--build)
- [🔒 Privacy & Safety Guarantees](#-privacy--safety-guarantees)
- [📜 License](#-license)
- [🔮 Roadmap](#-roadmap)

---

## 💡 The Problem & The Solution

### The Problem

Typing long messages, notes, and prompts is slow — and most desktop dictation tools are either cloud-dependent (uploading your voice to remote servers), heavy (bundling Electron, Python, or gigabyte-scale models), or miss domain-specific names and technical vocabulary.

```text
Traditional Dictation:
  [Mic] ──▶ [Heavy Runtime / Cloud API] ──▶ [High Latency / Privacy Risk] ──▶ [Manual Copy-Paste]
```

### The Babbles Experience

Babbles links **TinyASR** directly in a single Rust process with a dedicated audio pipeline, lock-free ring buffer, native Win32 floating recording pill, and modern offline Settings UI.

```text
Babbles Pipeline (100% Local):
  [Mic] ──▶ [Lock-Free Ring (rtrb)] ──▶ [Rubato 16 kHz + TinyASR] ──▶ [Replacements] ──▶ [Instant Paste]
```

Hold **`Ctrl + Space`**, speak, and release — clean, punctuated English lands directly at your cursor in Notepad, Chrome, Edge, VS Code, Word, or Windows Terminal.

---

## ✨ Key Features

| Feature | Description |
| :--- | :--- |
| **Push-to-Talk (`Ctrl + Space`)** | Hold to speak, release to finalize and insert immediately (ignores taps under `200 ms`). |
| **Toggle Talk (`Ctrl + Alt + Space`)** | Press once to start, press again to stop; inserts at natural pauses with a `60 s` silence auto-timeout. |
| **Command Mode (`Ctrl + Shift + Space`)** | Runs **user-defined** voice commands (`open_app`, `open_url` http/https only, `keys`). Never types the command or runs speech through a shell. |
| **Native Floating Pill** | Top-center `WS_EX_NOACTIVATE` layered capsule (`~1–2 MB` RAM). Never steals keyboard focus; idle dash expands on hover and toggles listening on click. |
| **Reduced Motion & Hide Pill** | Switch to a single steady level bar or hide the pill completely while keeping hotkeys and tray active. |
| **System Tray Icon** | Custom `babbles_logo.ico` tray menu: **Pause/Resume** (releases mic), **Copy Last Dictation**, **Settings**, **Show Floating Pill**, **Reduced Motion**, and **Quit**. |
| **Modern Offline Settings UI** | Dark glass Settings window served strictly on loopback (`127.0.0.1:0`) with **General & Hotkeys**, **Audio & Engine**, **Glossary** chips, **Text Replacements** table, and **Custom Commands** table. |
| **Personal Glossary (`F10`)** | Biases TinyASR's full-context pass toward custom names and technical terms via `Session::set_context_phrases`. |
| **Text Replacements (`F11`)** | Whole-word, case-insensitive, single-pass replacements applied strictly to final committed text. |
| **Extended Key Support** | Command mode `keys` supports `Ctrl`/`Alt`/`Shift`, `A–Z`, `0–9`, `Space`, `Esc`, `Enter`, `Tab`, `Backspace`, `Delete`, `Insert`, `PrtSc`, `Home`/`End`, `PgUp`/`PgDn`, arrows, and `F1–F12`. |
| **Silent Background Launch** | Runs with `windows_subsystem = "windows"` — no console window on double-click; optional **`Show log terminal`** toggle for debugging. |
| **Clean Atomic Config** | Settings live in `%APPDATA%\Babbles\config.toml`, written atomically (temp + rename) with automatic `.bak` recovery if invalid. |

---

## 🧩 Architecture & Thread Model

Babbles splits platform-independent logic from OS integration so **Linux (X11/Wayland)** can reuse `core`, `audio`, `engine`, and `actions` without touching them.

```mermaid
flowchart LR
    MIC["Microphone (cpal)"] -->|copy only| RING["Lock-Free Ring (rtrb, >=10s)"]
    RING --> ENG["Engine Thread<br/>(rubato 16kHz + TinyASR)"]
    HOOK["Hook Thread<br/>(WH_KEYBOARD_LL)"] --> CTRL["Controller<br/>(SessionController)"]
    ENG -->|partial / commit / level| CTRL
    CTRL -->|final text| ACT["Actions<br/>(Replacements / Commands)"]
    ACT --> OUT["Output Thread<br/>(Clipboard Ctrl+V / ShellExecute / Command)"]
    CTRL --> UI["UI Thread<br/>(Layered Pill + Tray Icon)"]
    UI -->|OpenSettings| SET["Settings UI<br/>(127.0.0.1:0 + Isolated Edge)"]
    SET -->|Save & Apply| CTRL
```

### Thread Safety & Real-Time Rules

| Thread | Responsibility | Guarantee |
| :--- | :--- | :--- |
| **Audio Callback** | Downmix to mono `f32`, push into `rtrb` | **Zero** locks, allocations, logging, or I/O |
| **Hook Thread** | Win32 `WH_KEYBOARD_LL` message loop | Exact modifier match, AltGr excluded from `Ctrl+Alt`, `Esc` captured only while active |
| **Engine Thread** | `rubato` resampling, 300 ms pre-roll, RMS level meter, TinyASR decoding | Never blocks UI or audio callback; sleeps when paused and releases the mic |
| **Controller** | Deterministic `SessionController` state machine | Session-ID tagged events drop stale results after cancel |
| **Output Thread** | Clipboard paste with restore, `open_app`, `open_url`, `press_shortcut` | Slow target apps never stall recognition |
| **UI Thread** | Persistent `GdiSurface` layered pill + `Shell_NotifyIconW` tray | Reuses a single DIB section; skips repaints when idle & settled |

---

## ⚡ Performance & Evaluations

Measured on the development machine (**Windows 11 Build 26220**, **Intel Core i5-11320H** 4c/8t AVX2, **7.79 GB RAM**, **USB 48 kHz 2-ch mic**):

### Model Pack Comparison (Manual Live Tests)

| Metric | `en-es-it-pt.tzf` | `en-ru-uk.tzf` *(default)* |
| :--- | :--- | :--- |
| **Model size (uncompressed)** | `36.9 MB` | `38.3 MB` |
| **Model load + 1 s warmup** | `~226–263 ms` | `~230 ms` |
| **Dropped samples (live runs)** | `0` | `0` |
| **Accent / technical accuracy** | Good, missed words like `"push"` → `"post"`/`"cost"` | Noticeably cleaner across daily & technical sentences |
| **Release-to-paste feel** | `~0.3 s` | `~0.3 s` |

### Standalone Build Footprint (`build/babbles-m3e-win-x64`)

| File | Size |
| :--- | ---: |
| `babbles.exe` | `2.82 MB` |
| `babbles_logo.ico` | `0.10 MB` |
| `models/en-ru-uk.tzf` | `36.49 MB` |
| `models/silero_vad.onnx` | `2.10 MB` |
| `LICENSE-tinyasr.txt` | `0.01 MB` |
| **Total standalone folder** | **~41.5 MB** |

### Automated Checks

- `cargo fmt --all -- --check` — clean
- `cargo clippy -p babbles-* --all-targets --no-deps -- -D warnings` — **0 warnings** in all workspace crates
- `cargo test` — **28 passed, 0 failed** (`actions`: 5, `audio`: 7, `bench`: 2, `core`: 8, `engine`: 3, `platform`: 3)

---

## 🛠️ Technical Challenges & Engineering Decisions

#### 1. Avoiding 2 GB Repo Bloat & Keeping TinyASR Pinned
- **The Problem:** The upstream `dkaraush/tinyasr` repository is ~2 GB because it includes all 75 language packs.
- **The Solution:** Vendored only the **22 Rust source files** (~600 KB) at pinned commit `388ffb2eb7d3ba39d9c6b39272f2d6a47b1dc454` under `third_party/tinyasr/` (Apache 2.0, zero external dependencies, `#![deny(unsafe_code)]`) and downloaded only the two English packs + `silero_vad.onnx` (~68 MB compressed). `tinypar` is intentionally never loaded so committed text is never rewritten with newlines.

#### 2. `cpal 0.18.2` Non-Fatal Stream Events Killing the Mic
- **The Problem:** Early builds logged `microphone disconnected` on every keypress because `cpal`'s error callback fires non-fatal `ErrorKind::DeviceChanged`, `ErrorKind::RealtimeDenied`, and `ErrorKind::Xrun` events while the stream stays alive.
- **The Solution:** Mapped `err.kind()` to separate atomic error and warning codes in `crates/audio/src/capture.rs` (keeping the callback lock/alloc/log-free), ignored non-fatal warnings, and kept the mic armed with a 300 ms pre-roll buffer between sessions.

#### 3. Windows 11 Notepad Dropping & Auto-Repeating `KEYEVENTF_UNICODE`
- **The Problem:** Even sending one down/up pair per `SendInput` call raced with Windows 11 Notepad's WinUI input queue, producing stretched spaces and repeated characters (`Well,hhhhhave`, `We ...................`).
- **The Solution:** Switched insertion to **clipboard paste (`Ctrl + V`) with previous-text restore** in `crates/platform/src/win.rs` (~0.3 s end-to-end, zero dropped or repeated characters), plus a runaway-punctuation guard in `crates/engine/src/lib.rs`.

#### 4. Native Layered Pill vs. WebView2/Tauri Overhead
- **The Problem:** Tauri 2 / WebView2 would add hundreds of crates and tens of megabytes of RAM for a tiny `146 × 36 px` status capsule.
- **The Solution:** Built the floating pill in `crates/platform/src/overlay.rs` using Win32 `UpdateLayeredWindow` with a **single persistent `GdiSurface` DIB section** reused across frames. Eliminated per-frame GDI allocations, skipped repaints while idle & settled, and kept the entire executable at **2.82 MB**.

#### 5. Zero-Polling Shutdown for the Modern HTML Settings UI
- **The Problem:** Opening Settings in Edge (`msedge.exe --app=...`) normally hands off the window to an existing Edge process and exits the launcher stub, leaving Settings orphaned when quitting Babbles from the tray.
- **The Solution:** `crates/platform/src/settings_web.rs` serves the embedded HTML + `babbles_logo.ico` on `127.0.0.1:0` and launches Edge with a **per-PID isolated profile** (`--user-data-dir=%TEMP%\babbles-settings-profile-<pid>`). On tray **Quit**, `SettingsHandle::close()` stops the listener thread and runs `taskkill /PID <pid> /T /F` (`CREATE_NO_WINDOW`) to close the entire Edge process tree immediately — **zero polling timers or background HTTP pings**.

#### 6. Command Mode `PauseCommit` Buffering
- **The Problem:** Command Mode ran inside a `Toggle` session, so TinyASR's `PauseCommit` immediately typed `"Open Notepad!"` into the active window and left `FinalText` empty.
- **The Solution:** Buffered all `PauseCommit` and `FinalText` chunks while `command_mode == true`, then normalized and matched the combined utterance against user-defined rules in `crates/actions/src/command.rs` without typing a single character.

---

## 🎛️ Controls, Pill States & Configuration

### Hotkeys (Defaults)

| Shortcut | Mode | Behavior |
| :--- | :--- | :--- |
| **`Ctrl + Space`** | Push-to-talk | Hold to speak, release to insert |
| **`Ctrl + Alt + Space`** | Toggle talk | Press to start, press again to stop (`60 s` silence auto-off) |
| **`Ctrl + Shift + Space`** | Command mode | Executes matching user-defined commands only |
| **`Esc`** | Cancel | Stops active session and discards untyped text |

### Floating Pill States

| State | Visual |
| :--- | :--- |
| **Idle** | Compact dark rounded dash (`68 × 14 px`) |
| **Idle (Hover)** | Widens to `146 × 36 px` with still equal-height bars; click to toggle listening |
| **Silent** | Red dot + still equal-height bars |
| **Speaking** | Red dot + 9 animated bars (or single steady bar with **Reduced Motion**) |
| **Processing** | Blue spinner + dim dots + clickable **`×`** cancel button |
| **Failure / Copy** | Amber icon + dim dots + clickable **`Copy`** button |
| **Success** | Green icon + dim dots (auto-returns to idle dash) |

### Configuration (`%APPDATA%\Babbles\config.toml`)

```toml
[hotkeys]
push_to_talk = "Ctrl+Space"
toggle = "Ctrl+Alt+Space"
command = "Ctrl+Shift+Space"

[audio]
device = "default"
preroll_ms = 300

[engine]
model = "en-ru-uk"
threads = 2
beam = 4

[toggle]
silence_timeout_s = 60

[ui]
reduced_motion = false
show_pill = true
show_terminal = false

[glossary]
phrases = ["TinyASR", "Babbles"]

[[replacements]]
find = "tiny asr"
replace = "TinyASR"

[[commands]]
phrase = "open notepad"
action = "open_app"
target = "notepad.exe"
```

---

## 📁 Project Directory Structure

```text
Babbles/
├── Cargo.toml                     # Workspace manifest & pinned dependency versions
├── Cargo.lock                     # Locked dependency graph
├── babbles_logo.ico               # App, tray, Settings UI & window icon
├── crates/
│   ├── core/                      # Session state machine & atomic TOML config (no OS deps)
│   ├── audio/                     # cpal capture, rtrb ring, rubato resampler, pre-roll, meter (no OS deps)
│   ├── engine/                    # TinyASR wrapper & runaway-punctuation guard (no OS deps)
│   ├── actions/                   # Whole-word replacements & safe command matching (no OS deps)
│   ├── platform/                  # Windows WH_KEYBOARD_LL hook, clipboard paste, pill/tray, Settings UI
│   ├── app/
│   │   ├── src/main.rs            # Windows app entry point & thread orchestration
│   │   ├── pill-prototype/        # Approved HTML/Canvas pill design prototype
│   │   └── settings-prototype/    # Embedded modern dark HTML Settings UI
│   └── bench/
│       ├── src/main.rs            # M0 WAV benchmark CLI (WER, glossary, RTF, latency)
│       └── src/bin/live.rs        # M1 live microphone-to-terminal test CLI
├── docs/
│   ├── PRD.md                     # Product Requirements Document
│   ├── TRD.md                     # Technical Requirements Document
│   ├── IMPLEMENTATION_PLAN.md     # Milestone plan (M0–M3)
│   └── benchmark_sentences.md     # 100 English recording sentences + glossary list
├── models/                        # Local downloaded models (gitignored)
└── third_party/tinyasr/           # Pinned TinyASR Rust source (Apache 2.0)
```

---

## 🚀 Quickstart & Build

### Prerequisites

- **OS:** Windows 10 (22H2+) or Windows 11 (`x86_64`, AVX2 CPU)
- **Toolchain:** Stable Rust (`x86_64-pc-windows-msvc`, edition 2024) + Visual Studio Build Tools (C++ workload)

### Run From Source

```powershell
cargo run --release -p babbles-app
```

### Run Live Mic CLI (M1 Diagnostic)

```powershell
cargo run --release -p babbles-bench --bin live -- --model models/en-ru-uk.tzf --vad models/silero_vad.onnx --threads 2 --beam 4
```

### Run WAV Accuracy Benchmark (M0)

```powershell
cargo run --release -p babbles-bench -- --models-dir models --manifest data/manifest.tsv --glossary data/glossary.txt
```

### Build Standalone Release

```powershell
cargo build --release -p babbles-app
```

Copy `target/release/babbles-app.exe` (rename to `babbles.exe`), `babbles_logo.ico`, `models/en-ru-uk.tzf`, `models/silero_vad.onnx`, and `third_party/tinyasr/LICENSE` into a single folder. Double-click `babbles.exe` to run — no extra downloads required.

### Development Checks

```powershell
cargo fmt --all -- --check
cargo clippy -p babbles-core -p babbles-audio -p babbles-engine -p babbles-actions -p babbles-platform -p babbles-app -p babbles-bench --all-targets --no-deps -- -D warnings
cargo test -p babbles-core -p babbles-audio -p babbles-engine -p babbles-actions -p babbles-platform -p babbles-app -p babbles-bench
```

---

## 🔒 Privacy & Safety Guarantees

- **100% offline runtime:** audio stays in memory and is discarded after recognition.
- **Zero sensitive logging:** logs contain only state transitions, timings, numeric audio stats, and error codes — never audio samples, dictated text, keystrokes, or window titles.
- **No shell execution:** recognized speech is never passed to `cmd.exe` or PowerShell; `open_url` allows `http://` and `https://` only.
- **No elevated execution:** Babbles never runs as administrator; elevated target windows trigger the `Copy` fallback instead.

---

## 📜 License

Babbles and the vendored **TinyASR** library are licensed under the **Apache License 2.0**. See [third_party/tinyasr/LICENSE](third_party/tinyasr/LICENSE).

---

## 🔮 Roadmap

- [x] **M0:** Cargo workspace, TinyASR wrapper, WAV benchmark CLI, 100-sentence test script
- [x] **M1:** Lock-free audio pipeline (`cpal`, `rtrb`, `rubato`, pre-roll, level meter) & live mic CLI
- [x] **M2:** Push-to-talk, toggle talk, `Esc` cancel, clipboard paste insertion, native floating pill & tray icon
- [x] **M3 (Core):** Glossary, whole-word replacements, safe command mode, extended keys, modern offline Settings UI, custom tray/window icon, silent launch toggle
- [ ] **M3 (Remaining):** Formal 100-sentence WER benchmark report, SHA-256 model integrity check on startup (`F9`), and per-user Windows installer
- [ ] **M4 / M5 (Planned):** Linux X11 (`XInput2` + `XTest`) and Wayland platform layers
- [ ] **Later (P2):** Opt-in local history (`F14`), voice rewrite with preview (`F15`)
