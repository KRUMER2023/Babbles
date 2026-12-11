<div align="center">

  <img src="Branding_assests/Babbles_Banner.png" alt="Babbles Banner" width="100%" />

  <br /><br />

  <img src="babbles_logo.ico" alt="Babbles Logo" width="72" />

  # Babbles

  ### *Speak. Transcribe. Create. Together.*

  <p align="center">
    <strong>A fast, local-first AI speech-to-text desktop utility for Windows that turns your voice into text anywhere you can type—powered by Faster-Whisper with zero cloud latency.</strong>
  </p>

  <p align="center">
    <img src="https://img.shields.io/badge/Python-3.10%2B-3776AB?style=for-the-badge&logo=python&logoColor=white" alt="Python 3.10+" />
    <img src="https://img.shields.io/badge/Platform-Windows-0078D6?style=for-the-badge&logo=windows&logoColor=white" alt="Windows" />
    <img src="https://img.shields.io/badge/Engine-Faster--Whisper-FF6F00?style=for-the-badge&logo=openai&logoColor=white" alt="Faster-Whisper" />
    <img src="https://img.shields.io/badge/UI-CustomTkinter-1F6FEB?style=for-the-badge" alt="CustomTkinter" />
    <img src="https://img.shields.io/badge/Acceleration-CUDA%20%7C%20CPU-76B900?style=for-the-badge&logo=nvidia&logoColor=white" alt="CUDA & CPU" />
  </p>

  <br />

  <img src="Branding_assests/Babbles_Gif.gif" alt="Babbles Demo" width="85%" />

  <a href="https://drive.google.com/file/d/1R3TIIcDayZ6VJSf_-sQE-bCuqc4bN6eB/view?usp=drive_link" target="_blank" title="Click to watch full Babbles video demo on Google Drive">
    <img src="https://img.shields.io/badge/▶%20CLICK%20TO%20WATCH%20FULL%20VIDEO%20DEMO-4285F4?style=for-the-badge&logo=googledrive&logoColor=white" alt="Play Video" />
  </a>

  <p><sub><i>Fig 1.0: Babbles in action — press the global hotkey, speak naturally, and watch your words appear instantly in any application.</i></sub></p>

</div>

---

## 🧭 Table of Contents

- [💡 The Problem & The Solution](#-the-problem--the-solution)
- [✨ Key Features](#-key-features)
- [🧩 Architecture & Design Decisions](#-architecture--design-decisions)
- [🛠️ Technical Challenges & Creative Solutions](#️-technical-challenges--creative-solutions)
- [📁 Project Directory Structure](#-project-directory-structure)
- [⌨️ Controls & Configuration](#️-controls--configuration)
- [🚀 Quickstart & Installation](#-quickstart--installation)
- [📦 Building a Standalone Executable](#-building-a-standalone-executable)
- [🔮 Roadmap](#-roadmap)

---

## 💡 The Problem & The Solution

### The Problem

Modern workflows constantly require writing—emails, code comments, chat messages, prompts, and notes—yet typing remains a bottleneck. Existing voice-to-text tools often suffer from:

- **Cloud dependency & privacy concerns:** Audio is streamed to remote servers, introducing latency and exposing sensitive conversations.
- **App lock-in:** Built-in dictation tools rarely work consistently across terminals, IDEs, browsers, and desktop apps.
- **Clunky activation:** Switching windows or clicking a microphone button breaks focus and interrupts flow.

```text
Traditional Dictation:
[Switch App] ──► [Click Mic] ──► [Upload Audio to Cloud] ──► [Wait] ──► [Copy/Paste Text]
```

### The Babbles Experience

**Babbles** runs quietly in your Windows system tray with a pre-loaded local Whisper model. Hold a global hotkey (`Ctrl + Space`) or toggle recording (`Ctrl + Alt + Space`) from **any** window, speak naturally, and release. Babbles transcribes your speech in memory and pastes it directly at your cursor—then restores your previous clipboard.

```text
Babbles Workflow:
[Any App / Cursor] ──► [Hold Ctrl+Space] ──► [Speak] ──► [Local Faster-Whisper] ──► [Instant Auto-Paste]
```

---

## ✨ Key Features

| Feature | Description |
| :--- | :--- |
| **Local-First AI Transcription** | Powered by `faster-whisper` (CTranslate2), delivering up to 4× faster inference than standard Whisper with full offline privacy. |
| **GPU & CPU Auto-Fallback** | Runs `float16` on NVIDIA CUDA GPUs by default and seamlessly falls back to `int8` on CPU when CUDA is unavailable. |
| **Global Hotkey Modes** | Supports both **Push-to-Talk** (`Ctrl + Space`) and **Toggle Mode** (`Ctrl + Alt + Space`) across all Windows applications. |
| **Zero-Latency Model Pre-Load** | Pre-loads the Whisper model on a background thread during startup so the first keypress responds immediately. |
| **In-Memory Audio Pipeline** | Captures 16 kHz mono audio directly into `numpy` `float32` buffers via `sounddevice`—no temporary WAV files written to disk. |
| **Smart Clipboard Paste** | Injects transcribed text via `pyperclip` + `Ctrl + V` and restores your original clipboard contents after a configurable delay (`250ms` default). |
| **Floating Listening Overlay** | Minimal, non-intrusive Tkinter overlay (`bottom_center`) that provides real-time visual feedback while listening. |
| **System Tray & Settings UI** | Clean `pystray` tray menu paired with a `customtkinter` settings window for configuring models, hotkeys, and audio devices. |
| **Portable EXE Packaging** | Includes `build_exe.ps1` and `Babbles.spec` to bundle the app and Hugging Face Whisper models into a standalone Windows executable. |

---

## 🧩 Architecture & Design Decisions

Babbles uses a **multi-threaded, event-driven desktop architecture** designed to keep the UI responsive while running heavy audio capture and neural network inference off the main thread.

<img src="Branding_assests/Babbles_Architecture_Diagram.png" alt="Babbles Architecture Diagram" />

### Threading Model

- **Main Thread:** Runs the hidden `tkinter` root event loop, managing `ListeningOverlay` and `SettingsWindow`.
- **Tray Daemon Thread:** Runs `pystray` for system-tray icon interactions without blocking Tkinter.
- **Hotkey Daemon Thread:** Listens for global OS-level key events via `keyboard`.
- **Model Pre-Load Thread:** Initializes `WhisperModel` asynchronously at boot.
- **Pipeline Worker Thread:** Executes `audio → transcribe → paste` per recording session.

---

## 🛠️ Technical Challenges & Creative Solutions

### 1. Elevated Privileges Stripping `TCL_LIBRARY` / `TK_LIBRARY` on Windows

- **The Problem:** Global keyboard hooks on Windows (`keyboard` library) require Administrator privileges. When Python is launched as Administrator via UAC elevation, Windows strips user-level environment variables—including `TCL_LIBRARY` and `TK_LIBRARY`—causing `import tkinter` to fail with `init.tcl` lookup errors.
- **The Solution:** `main.py` executes `_fix_tcl_tk()` **before** importing `tkinter`. It reads `.venv/pyvenv.cfg` to locate the base Python installation's `tcl/` directory and dynamically sets `TCL_LIBRARY` and `TK_LIBRARY` in `os.environ`.

### 2. Eliminating First-Use Transcription Latency

- **The Problem:** Loading a Whisper model (`small`, `medium`, etc.) takes several seconds. Loading it on demand when the user first presses the hotkey creates an unacceptable delay.
- **The Solution:** Babbles spawns a dedicated background thread during startup (`main.py`) to pre-load `Faster-Whisper` into memory immediately after configuration and logging are initialized.

### 3. Preserving the User's Clipboard During Auto-Paste

- **The Problem:** Typing long transcriptions character-by-character via simulated keystrokes is slow and error-prone across different apps. Using the clipboard (`Ctrl + V`) is instant, but overwrites whatever the user had copied.
- **The Solution:** `core/output.py` snapshots the current clipboard content, writes the transcription, simulates `Ctrl + V`, and restores the original clipboard after `clipboard_restore_delay_ms` (default `250ms`).

### 4. PyInstaller Packaging with Virtual Environments & Offline Models

- **The Problem:** Packaging Tkinter apps with PyInstaller from a `.venv` often fails to locate Tcl/Tk assets, and end-users shouldn't have to download gigabytes of Whisper weights on first launch.
- **The Solution:** `build_exe.ps1` dynamically resolves `TCL_LIBRARY` / `TK_LIBRARY` from `pyvenv.cfg` at build time and copies cached Whisper models from `~/.cache/huggingface/hub` into `models/` for bundling via `Babbles.spec`.

---

## 📁 Project Directory Structure

```text
Babbles/
├── 📁 Branding_assests/           # Visual branding assets
│   ├── 🖼️ Babbles_Banner.png      # Hero banner image
│   └── 🎞️ Babbles_Gif.gif         # Live application demo GIF
├── 📁 core/                       # Core audio, AI, and OS integration
│   ├── 📄 audio.py                # In-memory sounddevice audio recorder
│   ├── 📄 hotkey.py               # Global keyboard hook listener
│   ├── 📄 output.py               # Clipboard paste & restore handler
│   └── 📄 transcriber.py          # Faster-Whisper inference & VAD
├── 📁 ui/                         # Desktop user interface components
│   ├── 📄 overlay.py              # Floating Tkinter listening overlay
│   ├── 📄 settings_ui.py          # CustomTkinter settings window
│   └── 📄 tray.py                 # System tray icon & menu (pystray)
├── 📁 docs/                       # Additional technical documentation
│   ├── 📄 ARCHITECTURE.md         # Detailed architecture notes
│   ├── 📄 CHANGELOG.md            # Version history
│   ├── 📄 SETTINGS.md             # Configuration reference
│   └── 📄 SETUP.md                # Extended setup guide
├── 📄 main.py                     # Application entry point & thread orchestrator
├── ⚙️ config.json                 # Runtime configuration (model, hotkeys, UI)
├── 📋 requirements.txt            # Python dependencies
├── ⚙️ setup.bat                   # Automated .venv creation & dependency install
├── ⚙️ run_babbles.bat             # Elevated Administrator launcher script
├── ⚙️ build_exe.ps1               # PyInstaller portable EXE build script
├── ⚙️ Babbles.spec                # PyInstaller build specification
├── 🖼️ babbles_logo.ico            # Application & tray icon
└── 📄 smoke_test.py               # Basic environment & pipeline smoke test
```

---

## ⌨️ Controls & Configuration

| Action | Default Shortcut | Behavior |
| :--- | :--- | :--- |
| **Push-to-Talk** | `Ctrl + Space` | Hold to record; release to transcribe and paste |
| **Toggle Recording** | `Ctrl + Alt + Space` | Press once to start; press again to stop and paste |

All settings can be customized via the **Settings UI** (accessible from the system tray) or directly in `config.json`:

- `model.size` — Whisper model size (e.g., `tiny`, `base`, `small`, `medium`).
- `model.device` — `cuda` (with automatic `cpu` `int8` fallback).
- `model.vad_filter` — Enables Voice Activity Detection to filter silence.
- `ui.overlay_position` — Overlay placement (default: `bottom_center`).

---

## 🚀 Quickstart & Installation

### Prerequisites

- **Windows 10 / 11** (Administrator privileges required for global hotkey hooks)
- **Python 3.10+** (added to `PATH`)
- **NVIDIA GPU + CUDA** *(optional — automatically falls back to CPU `int8`)*

### 1. Clone the Repository

```bash
git clone https://github.com/KRUMER2023/Babbles.git
cd Babbles
```

### 2. Run Automated Setup

Run `setup.bat` to create `.venv` and install all dependencies from `requirements.txt`:

```bat
setup.bat
```

### 3. Launch Babbles

Use `run_babbles.bat`, which automatically requests Administrator elevation and launches `main.py` inside `.venv`:

```bat
run_babbles.bat
```

Once running, look for the **Babbles** icon in your Windows system tray.

---

## 📦 Building a Standalone Executable

To package Babbles (including Tcl/Tk and cached Whisper models) into a portable Windows executable:

```powershell
.\build_exe.ps1
```

The compiled output is generated in `dist/` according to `Babbles.spec`.

---

## 🔮 Roadmap

- [x] Local Faster-Whisper transcription with CUDA & CPU `int8` fallback
- [x] Global Push-to-Talk and Toggle hotkey modes
- [x] Floating Tkinter listening overlay & `pystray` system tray
- [x] CustomTkinter Settings UI & `config.json` persistence
- [x] PyInstaller portable `.exe` build automation (`build_exe.ps1`)
- [ ] Multi-language auto-detection toggle in Settings UI
- [ ] Custom vocabulary / prompt biasing support
- [ ] Whisper model downloader directly inside Settings UI
