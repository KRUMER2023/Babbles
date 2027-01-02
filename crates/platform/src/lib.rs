//! OS-specific hotkeys, text insertion, focus checking, clipboard, and overlay/tray.
//!
//! All `unsafe` code is confined to this crate with `SAFETY:` comments.

#[cfg(windows)]
pub mod overlay;
#[cfg(windows)]
pub mod settings_ui;
#[cfg(windows)]
pub mod settings_web;
pub mod shortcut;
#[cfg(windows)]
pub mod win;

pub use shortcut::{Modifiers, Shortcut};

/// Global hotkey events emitted by the platform hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyEvent {
    PttDown,
    PttUp,
    ToggleDown,
    CommandDown,
    Esc,
}

/// Outcome of attempting to insert finalized text at the target cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InsertResult {
    Inserted,
    FocusChanged,
    TargetElevated,
    Failed(String),
}
