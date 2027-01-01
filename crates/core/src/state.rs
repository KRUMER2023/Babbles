//! Platform-independent session state machine for push-to-talk and toggle dictation.

/// Minimum duration for a push-to-talk press to be accepted.
pub const MIN_PTT_PRESS_MS: u64 = 200;

/// Default toggle-mode silence timeout in seconds.
pub const DEFAULT_TOGGLE_SILENCE_TIMEOUT_MS: u64 = 60_000;

/// Active capture mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    PushToTalk,
    Toggle,
}

/// High-level controller state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionState {
    Idle,
    Listening {
        session_id: u64,
        mode: Mode,
        started_ms: u64,
        last_speech_ms: u64,
    },
    Finalizing {
        session_id: u64,
    },
    Inserting {
        session_id: u64,
    },
}

/// Inputs driving the state machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControllerEvent {
    PttDown {
        now_ms: u64,
        target_window: u64,
        is_repeat: bool,
    },
    PttUp {
        now_ms: u64,
    },
    TogglePressed {
        now_ms: u64,
        target_window: u64,
        is_repeat: bool,
    },
    EscPressed,
    FocusChanged {
        new_window: u64,
    },
    SpeechActivity {
        session_id: u64,
        now_ms: u64,
    },
    PauseCommit {
        session_id: u64,
        text: String,
    },
    FinalText {
        session_id: u64,
        text: String,
    },
    InsertFinished {
        session_id: u64,
        success: bool,
    },
    Tick {
        now_ms: u64,
    },
}

/// Side-effect commands returned to the runtime shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControllerCommand {
    StartEngineSession {
        session_id: u64,
        mode: Mode,
    },
    StopEngineSession {
        session_id: u64,
    },
    CancelEngineSession {
        session_id: u64,
    },
    InsertText {
        session_id: u64,
        text: String,
        target_window: u64,
    },
    KeepForCopy {
        text: String,
    },
    ShowPill {
        state: PillVisual,
    },
    HidePill,
    NotifyNothingHeard,
}

/// Visual state reported to the recording pill overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PillVisual {
    ListeningSilent,
    Finalizing,
    Inserted,
    NothingHeard,
    CopyAvailable,
}

/// Deterministic dictation session controller.
pub struct SessionController {
    state: SessionState,
    next_session_id: u64,
    target_window: u64,
    buffered_text: String,
    last_dictation: Option<String>,
    toggle_silence_timeout_ms: u64,
}

impl Default for SessionController {
    fn default() -> Self {
        Self::new(DEFAULT_TOGGLE_SILENCE_TIMEOUT_MS)
    }
}

impl SessionController {
    pub fn new(toggle_silence_timeout_ms: u64) -> Self {
        Self {
            state: SessionState::Idle,
            next_session_id: 1,
            target_window: 0,
            buffered_text: String::new(),
            last_dictation: None,
            toggle_silence_timeout_ms,
        }
    }

    pub fn state(&self) -> SessionState {
        self.state
    }

    pub fn last_dictation(&self) -> Option<&str> {
        self.last_dictation.as_deref()
    }

    pub fn is_active(&self) -> bool {
        !matches!(self.state, SessionState::Idle)
    }

    pub fn handle(&mut self, ev: ControllerEvent) -> Vec<ControllerCommand> {
        match ev {
            ControllerEvent::PttDown {
                now_ms,
                target_window,
                is_repeat,
            } => {
                if is_repeat || !matches!(self.state, SessionState::Idle) {
                    return Vec::new();
                }
                let session_id = self.alloc_session();
                self.target_window = target_window;
                self.buffered_text.clear();
                self.state = SessionState::Listening {
                    session_id,
                    mode: Mode::PushToTalk,
                    started_ms: now_ms,
                    last_speech_ms: now_ms,
                };
                vec![
                    ControllerCommand::StartEngineSession {
                        session_id,
                        mode: Mode::PushToTalk,
                    },
                    ControllerCommand::ShowPill {
                        state: PillVisual::ListeningSilent,
                    },
                ]
            }
            ControllerEvent::PttUp { now_ms } => {
                let SessionState::Listening {
                    session_id,
                    mode: Mode::PushToTalk,
                    started_ms,
                    ..
                } = self.state
                else {
                    return Vec::new();
                };
                if now_ms.saturating_sub(started_ms) < MIN_PTT_PRESS_MS {
                    self.reset_idle();
                    return vec![
                        ControllerCommand::CancelEngineSession { session_id },
                        ControllerCommand::HidePill,
                    ];
                }
                self.state = SessionState::Finalizing { session_id };
                vec![
                    ControllerCommand::StopEngineSession { session_id },
                    ControllerCommand::ShowPill {
                        state: PillVisual::Finalizing,
                    },
                ]
            }
            ControllerEvent::TogglePressed {
                now_ms,
                target_window,
                is_repeat,
            } => {
                if is_repeat {
                    return Vec::new();
                }
                match self.state {
                    SessionState::Idle => {
                        let session_id = self.alloc_session();
                        self.target_window = target_window;
                        self.buffered_text.clear();
                        self.state = SessionState::Listening {
                            session_id,
                            mode: Mode::Toggle,
                            started_ms: now_ms,
                            last_speech_ms: now_ms,
                        };
                        vec![
                            ControllerCommand::StartEngineSession {
                                session_id,
                                mode: Mode::Toggle,
                            },
                            ControllerCommand::ShowPill {
                                state: PillVisual::ListeningSilent,
                            },
                        ]
                    }
                    SessionState::Listening {
                        session_id,
                        mode: Mode::Toggle,
                        ..
                    } => {
                        self.state = SessionState::Finalizing { session_id };
                        vec![
                            ControllerCommand::StopEngineSession { session_id },
                            ControllerCommand::ShowPill {
                                state: PillVisual::Finalizing,
                            },
                        ]
                    }
                    _ => Vec::new(),
                }
            }
            ControllerEvent::EscPressed => match self.state {
                SessionState::Idle => Vec::new(),
                SessionState::Listening { session_id, .. }
                | SessionState::Finalizing { session_id }
                | SessionState::Inserting { session_id } => {
                    self.reset_idle();
                    vec![
                        ControllerCommand::CancelEngineSession { session_id },
                        ControllerCommand::HidePill,
                    ]
                }
            },
            ControllerEvent::FocusChanged { new_window } => {
                let SessionState::Listening {
                    session_id,
                    mode: Mode::Toggle,
                    ..
                } = self.state
                else {
                    return Vec::new();
                };
                if new_window == self.target_window {
                    return Vec::new();
                }
                let saved = std::mem::take(&mut self.buffered_text);
                self.reset_idle();
                let mut cmds = vec![ControllerCommand::CancelEngineSession { session_id }];
                if saved.is_empty() {
                    cmds.push(ControllerCommand::HidePill);
                } else {
                    self.last_dictation = Some(saved.clone());
                    cmds.push(ControllerCommand::KeepForCopy { text: saved });
                    cmds.push(ControllerCommand::ShowPill {
                        state: PillVisual::CopyAvailable,
                    });
                }
                cmds
            }
            ControllerEvent::SpeechActivity { session_id, now_ms } => {
                if let SessionState::Listening {
                    session_id: cur,
                    last_speech_ms,
                    ..
                } = &mut self.state
                    && *cur == session_id
                {
                    *last_speech_ms = now_ms;
                }
                Vec::new()
            }
            ControllerEvent::PauseCommit { session_id, text } => {
                let SessionState::Listening {
                    session_id: cur,
                    mode,
                    ..
                } = self.state
                else {
                    return Vec::new();
                };
                if cur != session_id || text.is_empty() {
                    return Vec::new();
                }
                match mode {
                    Mode::PushToTalk => {
                        append_spaced(&mut self.buffered_text, &text);
                        Vec::new()
                    }
                    Mode::Toggle => {
                        self.last_dictation = Some(text.clone());
                        vec![ControllerCommand::InsertText {
                            session_id,
                            text,
                            target_window: self.target_window,
                        }]
                    }
                }
            }
            ControllerEvent::FinalText { session_id, text } => {
                let SessionState::Finalizing { session_id: cur } = self.state else {
                    return Vec::new();
                };
                if cur != session_id {
                    return Vec::new();
                }
                let mut combined = std::mem::take(&mut self.buffered_text);
                if !text.is_empty() {
                    append_spaced(&mut combined, &text);
                }
                if combined.is_empty() {
                    self.reset_idle();
                    return vec![
                        ControllerCommand::NotifyNothingHeard,
                        ControllerCommand::ShowPill {
                            state: PillVisual::NothingHeard,
                        },
                    ];
                }
                self.last_dictation = Some(combined.clone());
                self.state = SessionState::Inserting { session_id };
                vec![ControllerCommand::InsertText {
                    session_id,
                    text: combined,
                    target_window: self.target_window,
                }]
            }
            ControllerEvent::InsertFinished {
                session_id,
                success,
            } => {
                let SessionState::Inserting { session_id: cur } = self.state else {
                    return Vec::new();
                };
                if cur != session_id {
                    return Vec::new();
                }
                self.reset_idle();
                if success {
                    vec![ControllerCommand::ShowPill {
                        state: PillVisual::Inserted,
                    }]
                } else {
                    let text = self.last_dictation.clone().unwrap_or_default();
                    vec![
                        ControllerCommand::KeepForCopy { text },
                        ControllerCommand::ShowPill {
                            state: PillVisual::CopyAvailable,
                        },
                    ]
                }
            }
            ControllerEvent::Tick { now_ms } => {
                let SessionState::Listening {
                    session_id,
                    mode: Mode::Toggle,
                    last_speech_ms,
                    ..
                } = self.state
                else {
                    return Vec::new();
                };
                if now_ms.saturating_sub(last_speech_ms) >= self.toggle_silence_timeout_ms {
                    self.state = SessionState::Finalizing { session_id };
                    vec![
                        ControllerCommand::StopEngineSession { session_id },
                        ControllerCommand::ShowPill {
                            state: PillVisual::Finalizing,
                        },
                    ]
                } else {
                    Vec::new()
                }
            }
        }
    }

    fn alloc_session(&mut self) -> u64 {
        let id = self.next_session_id;
        self.next_session_id += 1;
        id
    }

    fn reset_idle(&mut self) {
        self.state = SessionState::Idle;
        self.buffered_text.clear();
    }
}

fn append_spaced(dst: &mut String, text: &str) {
    if !dst.is_empty() {
        dst.push(' ');
    }
    dst.push_str(text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_ptt_press_under_200ms_is_discarded() {
        let mut ctrl = SessionController::default();
        let _ = ctrl.handle(ControllerEvent::PttDown {
            now_ms: 100,
            target_window: 1,
            is_repeat: false,
        });
        let cmds = ctrl.handle(ControllerEvent::PttUp { now_ms: 250 });
        assert_eq!(ctrl.state(), SessionState::Idle);
        assert!(matches!(
            cmds[0],
            ControllerCommand::CancelEngineSession { .. }
        ));
    }

    #[test]
    fn ptt_buffers_commits_and_inserts_on_final() {
        let mut ctrl = SessionController::default();
        let _ = ctrl.handle(ControllerEvent::PttDown {
            now_ms: 0,
            target_window: 42,
            is_repeat: false,
        });
        assert!(
            ctrl.handle(ControllerEvent::PauseCommit {
                session_id: 1,
                text: "Hello".to_string(),
            })
            .is_empty()
        );
        let _ = ctrl.handle(ControllerEvent::PttUp { now_ms: 500 });
        let cmds = ctrl.handle(ControllerEvent::FinalText {
            session_id: 1,
            text: "world.".to_string(),
        });
        assert_eq!(
            cmds,
            vec![ControllerCommand::InsertText {
                session_id: 1,
                text: "Hello world.".to_string(),
                target_window: 42,
            }]
        );
        let done = ctrl.handle(ControllerEvent::InsertFinished {
            session_id: 1,
            success: true,
        });
        assert_eq!(
            done,
            vec![ControllerCommand::ShowPill {
                state: PillVisual::Inserted
            }]
        );
        assert_eq!(ctrl.last_dictation(), Some("Hello world."));
    }

    #[test]
    fn toggle_ignores_ptt_and_times_out_after_60s_silence() {
        let mut ctrl = SessionController::default();
        let _ = ctrl.handle(ControllerEvent::TogglePressed {
            now_ms: 1000,
            target_window: 7,
            is_repeat: false,
        });
        assert!(
            ctrl.handle(ControllerEvent::PttDown {
                now_ms: 1500,
                target_window: 7,
                is_repeat: false,
            })
            .is_empty()
        );
        let cmds = ctrl.handle(ControllerEvent::Tick { now_ms: 61_000 });
        assert!(matches!(
            cmds[0],
            ControllerCommand::StopEngineSession { session_id: 1 }
        ));
    }

    #[test]
    fn esc_cancels_and_drops_late_session_events() {
        let mut ctrl = SessionController::default();
        let _ = ctrl.handle(ControllerEvent::PttDown {
            now_ms: 0,
            target_window: 9,
            is_repeat: false,
        });
        let cmds = ctrl.handle(ControllerEvent::EscPressed);
        assert_eq!(ctrl.state(), SessionState::Idle);
        assert!(matches!(
            cmds[0],
            ControllerCommand::CancelEngineSession { session_id: 1 }
        ));
        assert!(
            ctrl.handle(ControllerEvent::FinalText {
                session_id: 1,
                text: "stale".to_string(),
            })
            .is_empty()
        );
    }

    #[test]
    fn failed_insert_keeps_text_for_copy() {
        let mut ctrl = SessionController::default();
        let _ = ctrl.handle(ControllerEvent::PttDown {
            now_ms: 0,
            target_window: 1,
            is_repeat: false,
        });
        let _ = ctrl.handle(ControllerEvent::PttUp { now_ms: 400 });
        let _ = ctrl.handle(ControllerEvent::FinalText {
            session_id: 1,
            text: "Keep me".to_string(),
        });
        let cmds = ctrl.handle(ControllerEvent::InsertFinished {
            session_id: 1,
            success: false,
        });
        assert_eq!(
            cmds,
            vec![
                ControllerCommand::KeepForCopy {
                    text: "Keep me".to_string()
                },
                ControllerCommand::ShowPill {
                    state: PillVisual::CopyAvailable
                },
            ]
        );
    }
}
