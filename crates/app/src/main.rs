//! Babbles v1 Windows dictation runner (M2.6).
//!
//! Wires `babbles-core` (state machine + config), `babbles-audio` (capture + ring +
//! resampler + pre-roll), `babbles-engine` (TinyASR on its own thread), and
//! `babbles-platform` (Windows `WH_KEYBOARD_LL` hook + `SendInput`/clipboard insertion).
//!
//! Privacy rule: never logs audio, dictated text, keystrokes, or window titles.

use std::env;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use babbles_audio::{CaptureStream, LevelMeter, MonoResampler, PreRollBuffer, list_input_devices};
use babbles_core::{
    Config, ControllerCommand, ControllerEvent, LoadOutcome, SessionController, load_config,
};
use babbles_engine::{EngineEvent, EngineModels, EngineSession, join_words};
use babbles_platform::HotkeyEvent;
use babbles_platform::Shortcut;

#[cfg(windows)]
use babbles_platform::InsertResult;
#[cfg(windows)]
use babbles_platform::win::{WindowsHotkey, foreground_window, insert_text};

enum EngineMsg {
    Start { session_id: u64 },
    Stop { session_id: u64 },
    Cancel { session_id: u64 },
    Shutdown,
}

enum EngineOut {
    SpeechActivity {
        session_id: u64,
    },
    PauseCommit {
        session_id: u64,
        text: String,
    },
    FinalText {
        session_id: u64,
        text: String,
    },
    DeviceReady {
        name: String,
        sample_rate: u32,
        channels: u16,
    },
    DeviceError(String),
}

enum InsertOut {
    Done { session_id: u64, success: bool },
}

fn config_path() -> PathBuf {
    if let Ok(appdata) = env::var("APPDATA") {
        PathBuf::from(appdata).join("Babbles").join("config.toml")
    } else {
        PathBuf::from("config.toml")
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut model_override: Option<PathBuf> = None;
    let mut vad_path = PathBuf::from("models/silero_vad.onnx");

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--model" if i + 1 < args.len() => {
                model_override = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--vad" if i + 1 < args.len() => {
                vad_path = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            other => {
                eprintln!("Unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }

    let cfg = match load_config(&config_path()) {
        Ok(LoadOutcome::Loaded(c)) | Ok(LoadOutcome::Missing(c)) => c,
        Ok(LoadOutcome::RecoveredDefaults {
            config,
            backup_path,
        }) => {
            eprintln!("[babbles] invalid config backed up to {backup_path}; using defaults");
            config
        }
        Err(e) => {
            eprintln!("[babbles] config load error: {e}; using defaults");
            Config::default()
        }
    };

    let model_path =
        model_override.unwrap_or_else(|| PathBuf::from(format!("models/{}.tzf", cfg.engine.model)));

    #[cfg(not(windows))]
    {
        let _ = (model_path, vad_path, cfg);
        eprintln!("babbles-app M2.6 currently supports Windows only.");
        std::process::exit(1);
    }

    #[cfg(windows)]
    run_windows(cfg, model_path, vad_path);
}

#[cfg(windows)]
fn run_windows(cfg: Config, model_path: PathBuf, vad_path: PathBuf) {
    let t_start = Instant::now();
    let now_ms = || t_start.elapsed().as_millis() as u64;

    let t_load = Instant::now();
    let mut models = EngineModels::load_file(&model_path, &vad_path)
        .unwrap_or_else(|e| panic!("failed to load models: {e}"));
    models.set_threads(cfg.engine.threads);
    models
        .warmup("en", cfg.engine.beam)
        .unwrap_or_else(|e| panic!("warmup failed: {e}"));
    eprintln!(
        "[babbles] engine ready in {:.0} ms (threads={} beam={} reduced_motion={})",
        t_load.elapsed().as_secs_f64() * 1000.0,
        cfg.engine.threads,
        cfg.engine.beam,
        cfg.ui.reduced_motion
    );

    let devices = list_input_devices();
    if devices.is_empty() {
        eprintln!("[babbles] warning: no input devices detected");
    } else {
        eprintln!("[babbles] available mics: {}", devices.join(" | "));
    }

    let ptt = Shortcut::parse(&cfg.hotkeys.push_to_talk).expect("valid push_to_talk hotkey");
    let toggle = Shortcut::parse(&cfg.hotkeys.toggle).expect("valid toggle hotkey");
    let command = Shortcut::parse(&cfg.hotkeys.command).expect("valid command hotkey");

    let (hotkey, hk_rx) =
        WindowsHotkey::start(ptt, toggle, command).expect("failed to install keyboard hook");

    let (eng_tx, eng_rx) = mpsc::channel::<EngineMsg>();
    let (eng_out_tx, eng_out_rx) = mpsc::channel::<EngineOut>();
    let device_cfg = (cfg.audio.device != "default").then(|| cfg.audio.device.clone());
    let beam = cfg.engine.beam;
    let glossary = cfg.glossary.phrases.clone();
    let preroll_ms = cfg.audio.preroll_ms;

    thread::Builder::new()
        .name("babbles-engine".to_string())
        .spawn(move || {
            engine_thread(
                models, beam, glossary, device_cfg, preroll_ms, eng_rx, eng_out_tx,
            )
        })
        .expect("failed to spawn engine thread");

    let (ins_tx, ins_rx) = mpsc::channel::<(u64, String, u64)>();
    let (ins_out_tx, ins_out_rx) = mpsc::channel::<InsertOut>();
    thread::Builder::new()
        .name("babbles-output".to_string())
        .spawn(move || {
            while let Ok((session_id, text, target_hwnd)) = ins_rx.recv() {
                let char_count = text.chars().count();
                let res = insert_text(&text, target_hwnd, false);
                let success = matches!(res, InsertResult::Inserted);
                if success {
                    eprintln!("[babbles] s{session_id} inserted ({char_count} chars)");
                } else {
                    eprintln!("[babbles] s{session_id} insert result: {res:?} (kept for Copy)");
                }
                let _ = ins_out_tx.send(InsertOut::Done {
                    session_id,
                    success,
                });
            }
        })
        .expect("failed to spawn output thread");

    let mut ctrl = SessionController::new(cfg.toggle.silence_timeout_s * 1000);
    eprintln!(
        "[babbles] running (headless). Hold {} (PTT), press {} (Toggle), Esc (Cancel). Ctrl+C to quit.",
        cfg.hotkeys.push_to_talk, cfg.hotkeys.toggle
    );

    loop {
        hotkey.set_session_active(ctrl.is_active());

        while let Ok(ev) = hk_rx.try_recv() {
            let cmds = match ev {
                HotkeyEvent::PttDown => ctrl.handle(ControllerEvent::PttDown {
                    now_ms: now_ms(),
                    target_window: foreground_window(),
                    is_repeat: false,
                }),
                HotkeyEvent::PttUp => ctrl.handle(ControllerEvent::PttUp { now_ms: now_ms() }),
                HotkeyEvent::ToggleDown => ctrl.handle(ControllerEvent::TogglePressed {
                    now_ms: now_ms(),
                    target_window: foreground_window(),
                    is_repeat: false,
                }),
                HotkeyEvent::Esc => ctrl.handle(ControllerEvent::EscPressed),
                HotkeyEvent::CommandDown => Vec::new(),
            };
            dispatch_commands(cmds, &eng_tx, &ins_tx);
        }

        while let Ok(ev) = eng_out_rx.try_recv() {
            let cmds = match ev {
                EngineOut::DeviceReady {
                    name,
                    sample_rate,
                    channels,
                } => {
                    eprintln!("[babbles] mic active: \"{name}\" ({sample_rate} Hz, {channels} ch)");
                    Vec::new()
                }
                EngineOut::SpeechActivity { session_id } => {
                    ctrl.handle(ControllerEvent::SpeechActivity {
                        session_id,
                        now_ms: now_ms(),
                    })
                }
                EngineOut::PauseCommit { session_id, text } => {
                    ctrl.handle(ControllerEvent::PauseCommit { session_id, text })
                }
                EngineOut::FinalText { session_id, text } => {
                    eprintln!(
                        "[babbles] s{session_id} finalized ({} chars)",
                        text.chars().count()
                    );
                    ctrl.handle(ControllerEvent::FinalText { session_id, text })
                }
                EngineOut::DeviceError(err) => {
                    eprintln!("[babbles] audio error: {err}");
                    Vec::new()
                }
            };
            dispatch_commands(cmds, &eng_tx, &ins_tx);
        }

        while let Ok(InsertOut::Done {
            session_id,
            success,
        }) = ins_out_rx.try_recv()
        {
            let cmds = ctrl.handle(ControllerEvent::InsertFinished {
                session_id,
                success,
            });
            dispatch_commands(cmds, &eng_tx, &ins_tx);
        }

        let cmds = ctrl.handle(ControllerEvent::Tick { now_ms: now_ms() });
        dispatch_commands(cmds, &eng_tx, &ins_tx);

        thread::sleep(Duration::from_millis(10));
    }

    #[allow(unreachable_code)]
    let _ = eng_tx.send(EngineMsg::Shutdown);
}

#[cfg(windows)]
fn dispatch_commands(
    cmds: Vec<ControllerCommand>,
    eng_tx: &mpsc::Sender<EngineMsg>,
    ins_tx: &mpsc::Sender<(u64, String, u64)>,
) {
    for cmd in cmds {
        match cmd {
            ControllerCommand::StartEngineSession { session_id, mode } => {
                eprintln!("[babbles] s{session_id} start ({mode:?})");
                let _ = eng_tx.send(EngineMsg::Start { session_id });
            }
            ControllerCommand::StopEngineSession { session_id } => {
                eprintln!("[babbles] s{session_id} finalizing");
                let _ = eng_tx.send(EngineMsg::Stop { session_id });
            }
            ControllerCommand::CancelEngineSession { session_id } => {
                eprintln!("[babbles] s{session_id} cancelled");
                let _ = eng_tx.send(EngineMsg::Cancel { session_id });
            }
            ControllerCommand::InsertText {
                session_id,
                text,
                target_window,
            } => {
                let _ = ins_tx.send((session_id, text, target_window));
            }
            ControllerCommand::KeepForCopy { text: _ } => {
                eprintln!("[babbles] text kept in memory for Copy");
            }
            ControllerCommand::ShowPill { state } => {
                eprintln!("[babbles] pill -> {state:?}");
            }
            ControllerCommand::HidePill => {
                eprintln!("[babbles] pill -> hidden");
            }
            ControllerCommand::NotifyNothingHeard => {
                eprintln!("[babbles] nothing heard");
            }
        }
    }
}

#[cfg(windows)]
fn engine_thread(
    models: EngineModels,
    beam: usize,
    glossary: Vec<String>,
    mut device_name: Option<String>,
    preroll_ms: u32,
    rx: mpsc::Receiver<EngineMsg>,
    tx: mpsc::Sender<EngineOut>,
) {
    let mut read_buf = vec![0.0_f32; 4096];

    loop {
        let (capture, mut consumer) = match CaptureStream::open(device_name.as_deref()) {
            Ok(pair) => pair,
            Err(err) => {
                let _ = tx.send(EngineOut::DeviceError(err));
                device_name = None;
                thread::sleep(Duration::from_secs(1));
                continue;
            }
        };

        let sample_rate = capture.sample_rate();
        let _ = tx.send(EngineOut::DeviceReady {
            name: capture.device_name().to_string(),
            sample_rate,
            channels: capture.channels(),
        });

        let mut resampler = match MonoResampler::new(sample_rate) {
            Ok(r) => r,
            Err(err) => {
                let _ = tx.send(EngineOut::DeviceError(err));
                thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        let mut meter = LevelMeter::new(16_000, -50.0);
        let mut preroll = PreRollBuffer::new(16_000, preroll_ms);
        let mut active: Option<(u64, EngineSession<'_>)> = None;

        // Keep microphone armed with pre-roll while running; reconnect on device loss.
        loop {
            if let Some(warn) = capture.take_warning() {
                eprintln!("[babbles] audio warning: {warn}");
            }
            if let Some(err) = capture.take_error() {
                let _ = tx.send(EngineOut::DeviceError(err.to_string()));
                if let Some((sid, session)) = active.take() {
                    let tail = finish_session_text(session);
                    let _ = tx.send(EngineOut::FinalText {
                        session_id: sid,
                        text: tail,
                    });
                }
                device_name = None;
                thread::sleep(Duration::from_millis(500));
                break;
            }

            while let Ok(cmd) = rx.try_recv() {
                match cmd {
                    EngineMsg::Start { session_id, .. } => {
                        match models.start_session("en", beam, &glossary) {
                            Ok(mut session) => {
                                let pre = preroll.drain();
                                if !pre.is_empty() {
                                    for ev in session.push(&pre) {
                                        if let EngineEvent::Commit(words) = ev {
                                            let text = join_words(&words);
                                            if !text.is_empty() {
                                                let _ = tx.send(EngineOut::PauseCommit {
                                                    session_id,
                                                    text,
                                                });
                                            }
                                        }
                                    }
                                }
                                active = Some((session_id, session));
                            }
                            Err(err) => {
                                let _ = tx.send(EngineOut::DeviceError(err));
                                let _ = tx.send(EngineOut::FinalText {
                                    session_id,
                                    text: String::new(),
                                });
                            }
                        }
                    }
                    EngineMsg::Stop { session_id } => {
                        if let Some((cur_id, mut session)) = active.take()
                            && cur_id == session_id
                        {
                            // Drain any remaining captured audio before finishing.
                            let n = consumer.pop_into(&mut read_buf);
                            if n > 0
                                && let Ok(pcm16k) = resampler.push(&read_buf[..n])
                                && !pcm16k.is_empty()
                            {
                                for ev in session.push(&pcm16k) {
                                    if let EngineEvent::Commit(words) = ev {
                                        let text = join_words(&words);
                                        if !text.is_empty() {
                                            let _ = tx
                                                .send(EngineOut::PauseCommit { session_id, text });
                                        }
                                    }
                                }
                            }
                            let text = finish_session_text(session);
                            let _ = tx.send(EngineOut::FinalText { session_id, text });
                        }
                    }
                    EngineMsg::Cancel { session_id } => {
                        if active.as_ref().is_some_and(|(id, _)| *id == session_id) {
                            active = None;
                        }
                    }
                    EngineMsg::Shutdown => return,
                }
            }

            let n = consumer.pop_into(&mut read_buf);
            if n > 0 {
                if let Ok(pcm16k) = resampler.push(&read_buf[..n])
                    && !pcm16k.is_empty()
                {
                    if let Some((session_id, ref mut session)) = active {
                        let chunk_peak = pcm16k.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
                        let chunk_rms = (pcm16k.iter().map(|&s| (s * s) as f64).sum::<f64>()
                            / pcm16k.len() as f64)
                            .sqrt() as f32;
                        if let Some(level) = meter.push(&pcm16k)
                            && level > 0.05
                        {
                            let _ = tx.send(EngineOut::SpeechActivity { session_id });
                        }
                        if chunk_peak > 0.99 {
                            eprintln!(
                                "[babbles] s{session_id} audio clip warning: rms={chunk_rms:.3} peak={chunk_peak:.3} dropped={}",
                                consumer.dropped_samples()
                            );
                        }
                        for ev in session.push(&pcm16k) {
                            if let EngineEvent::Commit(words) = ev {
                                let text = join_words(&words);
                                if !text.is_empty() {
                                    eprintln!(
                                        "[babbles] s{session_id} commit: {} words, {} chars, rms={chunk_rms:.3}, peak={chunk_peak:.3}, dropped={}",
                                        words.len(),
                                        text.chars().count(),
                                        consumer.dropped_samples()
                                    );
                                    let _ = tx.send(EngineOut::PauseCommit { session_id, text });
                                }
                            }
                        }
                    } else {
                        preroll.push(&pcm16k);
                    }
                }
            } else {
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

#[cfg(windows)]
fn finish_session_text(session: EngineSession<'_>) -> String {
    let mut parts = Vec::new();
    for ev in session.finish() {
        if let EngineEvent::Commit(words) = ev {
            let text = join_words(&words);
            if !text.is_empty() {
                parts.push(text);
            }
        }
    }
    parts.join(" ")
}
