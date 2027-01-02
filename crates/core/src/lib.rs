//! Platform-independent session state machine, messages, and config types.
//!
//! No Windows or Tauri dependencies are allowed in this crate.

pub mod config;
pub mod state;

pub use config::{
    CommandEntry, Config, LoadOutcome, ReplacementEntry, load_config, save_config_atomic,
};
pub use state::{
    ControllerCommand, ControllerEvent, DEFAULT_TOGGLE_SILENCE_TIMEOUT_MS, MIN_PTT_PRESS_MS, Mode,
    PillVisual, SessionController, SessionState,
};
