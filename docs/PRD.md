# PRD: desktop voice tool, version 1

Version 1 is an offline English dictation app for Windows that types into any application, with a personal glossary and a few voice commands. Linux follows once Windows meets its targets.

Status of assumptions: “desktop app first, then Linux” is read as **Windows first**. The product name is still open.

## Problem and user

Typing long messages, notes and prompts is slow, and general dictation often misses names and technical words. The first user is you: one person, on your own PC, speaking English for most daily work. Other users come after it works well for you.

## Goals and non-goals

### Goals

- Hold a key, speak, release, and see correct text in the app you were using.
- Work fully offline after the model download.
- Learn your vocabulary through a glossary.
- Keep the engine separate from the interface, so Linux and later features reuse it.

### Not in version 1

- Languages other than English, or mixed-language speech.
- Linux and macOS builds, or a mobile app.
- Spoken replies, language-model rewriting or an agent that acts on its own.
- Meeting transcription and speaker labels.
- Accounts, cloud sync or telemetry.

## User stories

1. As a writer, I dictate into my browser, editor or chat app without copying and pasting.
2. As a developer, I add a library name to my glossary so it is recognized more often.
3. As a user, I see a pill with moving volume bars while speaking, so I know it is listening.
4. As a user, I cancel a bad take before it is typed.
5. As a user, I recover the last dictation when it went into the wrong window.
6. As a user, I say a command to open an app I use often.

## Functional requirements

**P0** is required for the first usable release, **P1** for version 1, **P2** is later.

| ID | Requirement | Priority | Accepted when |
| --- | --- | --- | --- |
| F1 | Push-to-talk global hotkey, configurable (default: hold Ctrl + Space) | P0 | Works while another normal app has focus |
| F2 | Capture from the default or a chosen microphone | P0 | Unplugging a mic shows an error and does not crash |
| F3 | English recognition with punctuation and capitals | P0 | Meets the accuracy target below |
| F4 | Insert final text at the cursor | P0 | Passes in Chrome, Edge, VS Code, Notepad, Word and Windows Terminal |
| F5 | Top-center pill overlay with volume animation (see Recording pill) | P0 | Never takes keyboard focus |
| F6 | Cancel with Esc | P0 | Nothing is typed |
| F7 | Tray icon: pause, settings, quit | P0 | Paused state releases the microphone |
| F8 | Copy or reinsert the last dictation | P0 | Available even if insertion failed |
| F9 | First-run setup: mic test, hotkey, model download | P1 | A new user dictates without editing files |
| F10 | Glossary using TinyASR context phrases | P1 | Glossary terms are recognized more often without new false matches |
| F11 | Text replacements, such as a spoken phrase to a signature | P1 | Applied to final text only |
| F12 | Command mode on a separate hotkey: open app, open URL, press shortcut | P1 | Only user-defined commands run |
| F13 | Toggle-to-talk hotkey, configurable (default: Ctrl + Alt + Space) | P0 | One press starts, the next stops and inserts the remaining text; no key is held |
| F14 | Searchable local history | P2 | Off by default and erasable |
| F15 | Rewrite selected text by voice | P2 | Shows a preview before replacing |

## Talk hotkeys

| Mode | Default | How it works | Text is typed |
| --- | --- | --- | --- |
| Push-to-talk | Ctrl + Space | Hold to talk, release to stop | On release |
| Toggle talk | Ctrl + Alt + Space | Press once to start, press again to stop | At each natural pause, then the rest on stop |

- Each shortcut matches its exact keys, so Ctrl + Alt + Space never also starts push-to-talk.
- Only one session runs at a time. Push-to-talk is ignored while toggle mode is on.
- Esc stops listening and discards text not yet typed.
- If the focused window changes during toggle mode, listening stops and untyped text is kept for Copy.
- Toggle mode turns itself off after 60 seconds of silence, so the microphone is not left open.
- Both shortcuts can be changed. Ctrl + Space is also used by code autocomplete and input-method switching, and other apps may claim either combination.

## Main flow and states

```
Push-to-talk: Idle --hold--> Listening --release--> Finalizing --> Inserting --> Idle
Toggle:       Idle --press--> Listening --pause--> Inserting --> Listening
                              Listening --press again--> Finalizing --> Inserting --> Idle

Esc --> Idle                   Insert fails --> keep text, show Copy
```

- A push-to-talk press shorter than 200 ms is ignored.
- Silence produces no text and a short “nothing heard” notice.
- Text goes to the window that had focus at key press. If focus changed, keep the text and offer Copy.
- Never press Enter automatically.

## Recording pill

Either talk hotkey shows a small dark capsule, inspired by Apple’s pill shape, at the top center of the screen. It shows a thick rounded line in silence and volume bars while you talk.

```
Silent:    (          ━━━━━━          )
Speaking:  (        ▂ ▅ ▇ ▅ ▃ ▆ ▂     )
```

| State | What the pill shows |
| --- | --- |
| Idle | Hidden |
| Listening, silent | Flat horizontal line with rounded ends |
| Listening, speaking | The line splits into 7 to 9 rounded bars that follow your voice level |
| Finalizing | Bars settle into a gentle pulse |
| Inserted | Pill shrinks and fades out |
| Error or nothing heard | Short message, with Copy if there is text to recover |

### Visual design

The pill should feel modern and fluid, like one living shape, never like a classic Windows dialog.

| Element | Specification |
| --- | --- |
| Surface | Near-black, about 90% opaque, fully rounded, hairline light border and soft shadow; no title bar or buttons while listening |
| Line and bars | 3 to 4 px wide bars with rounded caps and a soft cyan-to-violet gradient |
| Appear | Drops from the top edge and stretches from a dot into the pill with a light spring |
| Line to bars | The line morphs smoothly into bars, with no hard swap |
| Voice motion | Center bars move most, and neighbors follow with a slight delay |
| Finalizing | A soft shimmer travels across the bars |
| Done | Bars merge into a brief check mark, then the pill shrinks away |
| Smoothness | Matches the screen refresh rate, at least 60 frames per second |

The design is judged on a working prototype, approved by you before M2 ends.

### Behavior

- Size about 160 × 36 px, 12 px below the top edge, scaled with Windows display settings.
- It appears on the screen that holds the focused window.
- It appears within 50 ms of the key press and animates in about 150 ms.
- It stays on top and never takes focus. Clicks pass through it, except when it offers Copy.
- Bars use the real microphone level, updated at least 30 times per second, with a quick rise and slower fall.
- A noise gate keeps the line flat for fan or keyboard noise. The level is calculated outside the audio callback.
- With reduced motion turned on, a single steady level bar replaces the animation.
- Live partial text is a P1 option below the pill, off by default.

**Accepted when:** the bars stop moving within 300 ms of silence, focus never leaves the target app, and the animation causes no dropped audio.

## Quality requirements

These are targets to verify on your PC, not measured results.

| Area | Target |
| --- | --- |
| Key release to text, clips up to 30 s | under 200 ms at the 95th percentile |
| Speech to first partial text | under 500 ms at the 95th percentile |
| Word error rate on your own 100-sentence test set | 10% or lower |
| Glossary terms correct on that set | 80% or higher |
| Memory, engine only | under 200 MB |
| Memory, whole app | under 350 MB |
| Idle CPU | under 1% |
| Reliability | 8 hours running with no crash or stuck hotkey |

## Technical design

| Part | Choice | Reason |
| --- | --- | --- |
| Language | Rust | TinyASR is a Rust library, so no bridge is needed |
| Recognition | TinyASR from Git, pinned commit | Reproducible builds under Apache 2.0 |
| Interface | Tauri 2 for settings, tray and overlay | Small app; the web view stays outside the audio path |
| Audio | cpal, rtrb, rubato | Capture, lock-free buffer, resampling |
| Windows integration | `windows` crate: keyboard hook, SendInput, clipboard | Direct access to hotkeys and typing |
| Settings | One local TOML file | Easy to read and back up |

The `engine` crate exposes `start`, `push audio`, `finish`, `cancel` and a stream of `partial`, `commit` and `eou` events. It must not depend on Tauri or Windows.

### Model choice

Several TinyASR packs include English. Benchmark `en-es-it-pt` and `en-ru-uk` on your recordings and ship the better one, with language fixed to `en`. No language detection is needed.

## Privacy and safety

- Audio stays in memory and is discarded after recognition. Saving recordings for testing is an explicit opt-in.
- The network is used only to download models, which are checked against known hashes.
- Dictated text is never written to logs.
- Commands come from a user-edited list. Recognized speech is never run as a shell command.
- The app does not run as administrator, so it cannot type into elevated windows. It says so and offers Copy.

## Milestones

| Milestone | Delivers | Exit test |
| --- | --- | --- |
| M0 Benchmark | WAV test tool and your recordings | Accuracy and speed targets look achievable |
| M1 Engine | Live microphone to terminal | No dropped samples in 30 minutes |
| M2 Dictation | F1 to F8, and F13 | You use it daily for a week |
| M3 Version 1 | F9 to F12, installer | All P0 and P1 criteria pass on a clean Windows PC |
| M4 Linux X11 | Same features on X11 | Same test set passes |
| M5 Linux Wayland | One chosen desktop first | Hotkey and insertion work there |

## Risks

| Risk | Response |
| --- | --- |
| Accuracy is poor for your accent or microphone | Test at M0; try the other pack, glossary, then fine-tuning |
| x86 speed is below expectations | Profile threads and beam width at M0 |
| Some apps reject simulated typing | Clipboard paste fallback that restores text clipboard content |
| Security software flags the keyboard hook | Sign the installer; hook only the chosen keys and store no keystrokes |
| Wayland support differs by desktop | Commit to one desktop before M5 |

## Open questions

- [ ] What are your Windows version, CPU and RAM?
- [ ] Which Linux distribution and desktop come first?
- [ ] Which single feature should set this apart after version 1?
- [ ] Is this personal, open source or commercial?
