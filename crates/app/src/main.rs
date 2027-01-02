#![cfg_attr(windows, windows_subsystem = "windows")]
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

use babbles_actions::{
    CommandAction, CommandRule, ReplacementRule, apply_replacements, match_command,
};
use babbles_audio::{CaptureStream, LevelMeter, MonoResampler, PreRollBuffer, list_input_devices};
use babbles_core::{
    Config, ControllerCommand, ControllerEvent, LoadOutcome, PillVisual, SessionController,
    load_config, save_config_atomic,
};
use babbles_engine::{EngineEvent, EngineModels, EngineSession, join_words};
use babbles_platform::HotkeyEvent;
use babbles_platform::Shortcut;

#[cfg(windows)]
use babbles_platform::InsertResult;
#[cfg(windows)]
use babbles_platform::overlay::{PillOverlay, PillState, UiAction};
#[cfg(windows)]
use babbles_platform::win::{WindowsHotkey, foreground_window, insert_text};

enum EngineMsg {
    Start { session_id: u64 },
    Stop { session_id: u64 },
    Cancel { session_id: u64 },
    SetPaused(bool),
    Shutdown,
}

enum EngineOut {
    SpeechActivity {
        session_id: u64,
        level: f32,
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
fn run_windows(mut cfg: Config, model_path: PathBuf, vad_path: PathBuf) {
    babbles_platform::win::set_console_visible(cfg.ui.show_terminal);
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

    let (pill, ui_rx) = PillOverlay::spawn(cfg.ui.reduced_motion, cfg.ui.show_pill)
        .expect("failed to start floating pill overlay");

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
                let res = insert_text(&text, target_hwnd, true);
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

    let mut replacements = build_replacements(&cfg);
    let mut commands = build_commands(&cfg);

    let mut ctrl = SessionController::new(cfg.toggle.silence_timeout_s * 1000);
    let mut paused = false;
    let mut command_mode = false;
    let mut command_buffer: Vec<String> = Vec::new();
    let mut pill_reset_at: Option<Instant> = None;
    let mut last_target_hwnd = 0_u64;
    let mut settings_handle: Option<babbles_platform::settings_web::SettingsHandle> = None;
    eprintln!(
        "[babbles] running with pill & tray. Hold {} (PTT), press {} (Toggle), {} (Command), Esc (Cancel).",
        cfg.hotkeys.push_to_talk, cfg.hotkeys.toggle, cfg.hotkeys.command
    );

    loop {
        hotkey.set_session_active(ctrl.is_active());

        if let Some(when) = pill_reset_at
            && Instant::now() >= when
        {
            pill.set_state(PillState::Idle);
            pill.set_level(0.0);
            pill_reset_at = None;
        }

        let mut clear_settings = false;
        if let Some(handle) = settings_handle.as_ref() {
            match handle.rx.try_recv() {
                Ok(new_cfg) => {
                    if let Err(e) = save_config_atomic(&config_path(), &new_cfg) {
                        eprintln!("[babbles] failed to save settings: {e}");
                    } else {
                        cfg = new_cfg;
                        replacements = build_replacements(&cfg);
                        commands = build_commands(&cfg);
                        pill.set_show_pill(cfg.ui.show_pill);
                        pill.set_reduced_motion(cfg.ui.reduced_motion);
                        babbles_platform::win::set_console_visible(cfg.ui.show_terminal);
                        eprintln!(
                            "[babbles] settings saved ({} replacements, {} custom commands)",
                            replacements.len(),
                            commands.len()
                        );
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    clear_settings = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if clear_settings {
            settings_handle = None;
        }

        while let Ok(action) = ui_rx.try_recv() {
            match action {
                UiAction::OpenSettings => {
                    eprintln!("[babbles] opening modern settings UI");
                    if settings_handle.is_none() {
                        settings_handle = Some(babbles_platform::settings_web::open_settings_web(
                            cfg.clone(),
                            list_input_devices(),
                        ));
                    }
                }
                UiAction::ToggleListen if !paused => {
                    let target = if ctrl.is_active() {
                        last_target_hwnd
                    } else {
                        foreground_window()
                    };
                    let cmds = ctrl.handle(ControllerEvent::TogglePressed {
                        now_ms: now_ms(),
                        target_window: target,
                        is_repeat: false,
                    });
                    dispatch_commands(cmds, &eng_tx, &ins_tx, &pill, &mut pill_reset_at);
                }
                UiAction::Cancel => {
                    let cmds = ctrl.handle(ControllerEvent::EscPressed);
                    dispatch_commands(cmds, &eng_tx, &ins_tx, &pill, &mut pill_reset_at);
                }
                UiAction::CopyLast => {
                    if let Some(text) = ctrl.last_dictation() {
                        let _ = babbles_platform::win::copy_to_clipboard(text);
                        eprintln!("[babbles] copied last dictation to clipboard");
                    }
                    pill.set_state(PillState::Success);
                    pill_reset_at = Some(Instant::now() + Duration::from_millis(900));
                }
                UiAction::TogglePause => {
                    paused = !paused;
                    pill.set_paused(paused);
                    let _ = eng_tx.send(EngineMsg::SetPaused(paused));
                    if paused {
                        let cmds = ctrl.handle(ControllerEvent::EscPressed);
                        dispatch_commands(cmds, &eng_tx, &ins_tx, &pill, &mut pill_reset_at);
                        eprintln!("[babbles] paused (mic released)");
                    } else {
                        eprintln!("[babbles] resumed");
                    }
                }
                UiAction::ToggleShowPill => {
                    cfg.ui.show_pill = !cfg.ui.show_pill;
                    pill.set_show_pill(cfg.ui.show_pill);
                    let _ = save_config_atomic(&config_path(), &cfg);
                    eprintln!("[babbles] show_pill={}", cfg.ui.show_pill);
                }
                UiAction::ToggleReducedMotion => {
                    cfg.ui.reduced_motion = !cfg.ui.reduced_motion;
                    pill.set_reduced_motion(cfg.ui.reduced_motion);
                    let _ = save_config_atomic(&config_path(), &cfg);
                    eprintln!("[babbles] reduced_motion={}", cfg.ui.reduced_motion);
                }
                UiAction::Quit => {
                    if let Some(handle) = settings_handle.take() {
                        handle.close();
                    }
                    let _ = eng_tx.send(EngineMsg::Shutdown);
                    return;
                }
                _ => {}
            }
        }

        while let Ok(ev) = hk_rx.try_recv() {
            if paused {
                continue;
            }
            let cmds = match ev {
                HotkeyEvent::PttDown => {
                    last_target_hwnd = foreground_window();
                    ctrl.handle(ControllerEvent::PttDown {
                        now_ms: now_ms(),
                        target_window: last_target_hwnd,
                        is_repeat: false,
                    })
                }
                HotkeyEvent::PttUp => ctrl.handle(ControllerEvent::PttUp { now_ms: now_ms() }),
                HotkeyEvent::ToggleDown => {
                    last_target_hwnd = foreground_window();
                    ctrl.handle(ControllerEvent::TogglePressed {
                        now_ms: now_ms(),
                        target_window: last_target_hwnd,
                        is_repeat: false,
                    })
                }
                HotkeyEvent::Esc => {
                    command_mode = false;
                    command_buffer.clear();
                    ctrl.handle(ControllerEvent::EscPressed)
                }
                HotkeyEvent::CommandDown => {
                    if !command_mode {
                        command_mode = true;
                        command_buffer.clear();
                    }
                    last_target_hwnd = foreground_window();
                    ctrl.handle(ControllerEvent::TogglePressed {
                        now_ms: now_ms(),
                        target_window: last_target_hwnd,
                        is_repeat: false,
                    })
                }
            };
            dispatch_commands(cmds, &eng_tx, &ins_tx, &pill, &mut pill_reset_at);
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
                EngineOut::SpeechActivity { session_id, level } => {
                    pill.set_level(level);
                    if level > 0.05 {
                        pill.set_state(PillState::Recording);
                        ctrl.handle(ControllerEvent::SpeechActivity {
                            session_id,
                            now_ms: now_ms(),
                        })
                    } else {
                        Vec::new()
                    }
                }
                EngineOut::PauseCommit { session_id, text } => {
                    if command_mode {
                        if !text.is_empty() {
                            command_buffer.push(text);
                        }
                        Vec::new()
                    } else {
                        ctrl.handle(ControllerEvent::PauseCommit { session_id, text })
                    }
                }
                EngineOut::FinalText { session_id, text } => {
                    eprintln!(
                        "[babbles] s{session_id} finalized ({} chars)",
                        text.chars().count()
                    );
                    if command_mode {
                        command_mode = false;
                        if !text.is_empty() {
                            command_buffer.push(text);
                        }
                        let full_utterance = command_buffer.join(" ");
                        command_buffer.clear();
                        // Cancel active controller state without typing the command text.
                        let _ = ctrl.handle(ControllerEvent::EscPressed);
                        if let Some(action) = match_command(&full_utterance, &commands) {
                            let res = match action {
                                CommandAction::OpenApp { path } => {
                                    babbles_platform::win::open_app(path)
                                }
                                CommandAction::OpenUrl { url } => {
                                    babbles_platform::win::open_url(url)
                                }
                                CommandAction::Keys { shortcut } => {
                                    babbles_platform::win::press_shortcut(shortcut)
                                }
                            };
                            match res {
                                Ok(()) => {
                                    eprintln!("[babbles] command executed");
                                    pill.set_state(PillState::Success);
                                    pill_reset_at =
                                        Some(Instant::now() + Duration::from_millis(900));
                                }
                                Err(err) => {
                                    eprintln!("[babbles] command failed: {err}");
                                    pill.set_state(PillState::Failure);
                                    pill_reset_at = Some(Instant::now() + Duration::from_secs(2));
                                }
                            }
                        } else {
                            eprintln!("[babbles] unknown command");
                            pill.set_state(PillState::Failure);
                            pill_reset_at = Some(Instant::now() + Duration::from_secs(2));
                        }
                        Vec::new()
                    } else {
                        let replaced = apply_replacements(&text, &replacements);
                        ctrl.handle(ControllerEvent::FinalText {
                            session_id,
                            text: replaced,
                        })
                    }
                }
                EngineOut::DeviceError(err) => {
                    eprintln!("[babbles] audio error: {err}");
                    pill.set_state(PillState::Failure);
                    pill_reset_at = Some(Instant::now() + Duration::from_secs(3));
                    Vec::new()
                }
            };
            dispatch_commands(cmds, &eng_tx, &ins_tx, &pill, &mut pill_reset_at);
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
            dispatch_commands(cmds, &eng_tx, &ins_tx, &pill, &mut pill_reset_at);
        }

        let cmds = ctrl.handle(ControllerEvent::Tick { now_ms: now_ms() });
        dispatch_commands(cmds, &eng_tx, &ins_tx, &pill, &mut pill_reset_at);

        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(windows)]
fn dispatch_commands(
    cmds: Vec<ControllerCommand>,
    eng_tx: &mpsc::Sender<EngineMsg>,
    ins_tx: &mpsc::Sender<(u64, String, u64)>,
    pill: &PillOverlay,
    pill_reset_at: &mut Option<Instant>,
) {
    for cmd in cmds {
        match cmd {
            ControllerCommand::StartEngineSession { session_id, mode } => {
                eprintln!("[babbles] s{session_id} start ({mode:?})");
                *pill_reset_at = None;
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
            ControllerCommand::ShowPill { state } => match state {
                PillVisual::ListeningSilent => {
                    *pill_reset_at = None;
                    pill.set_state(PillState::Silent);
                }
                PillVisual::Finalizing => {
                    *pill_reset_at = None;
                    pill.set_state(PillState::Processing);
                }
                PillVisual::Inserted => {
                    pill.set_state(PillState::Success);
                    *pill_reset_at = Some(Instant::now() + Duration::from_millis(1100));
                }
                PillVisual::NothingHeard | PillVisual::CopyAvailable => {
                    pill.set_state(PillState::Failure);
                    *pill_reset_at = Some(Instant::now() + Duration::from_secs(3));
                }
            },
            ControllerCommand::HidePill => {
                *pill_reset_at = None;
                pill.set_state(PillState::Idle);
                pill.set_level(0.0);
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
        'stream: loop {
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
                    EngineMsg::SetPaused(is_paused) => {
                        if is_paused {
                            // Drop outer capture stream so mic is completely released while paused.
                            drop(capture);
                            loop {
                                match rx.recv() {
                                    Ok(EngineMsg::SetPaused(false)) => break,
                                    Ok(EngineMsg::Shutdown) | Err(_) => return,
                                    _ => {}
                                }
                            }
                            break 'stream;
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
                        if let Some(level) = meter.push(&pcm16k) {
                            let _ = tx.send(EngineOut::SpeechActivity { session_id, level });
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
fn build_replacements(cfg: &Config) -> Vec<ReplacementRule> {
    cfg.replacements
        .iter()
        .map(|r| ReplacementRule {
            find: r.find.clone(),
            replace: r.replace.clone(),
        })
        .collect()
}

#[cfg(windows)]
fn build_commands(cfg: &Config) -> Vec<CommandRule> {
    cfg.commands
        .iter()
        .filter_map(|c| {
            let action = match c.action.as_str() {
                "open_app" => CommandAction::OpenApp {
                    path: c.target.clone(),
                },
                "open_url" => CommandAction::OpenUrl {
                    url: c.target.clone(),
                },
                "keys" => CommandAction::Keys {
                    shortcut: c.target.clone(),
                },
                _ => return None,
            };
            Some(CommandRule {
                phrase: c.phrase.clone(),
                action,
            })
        })
        .collect()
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
