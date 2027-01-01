//! OS-specific hotkeys, text insertion, focus checking, and clipboard.
//!
//! All `unsafe` code is confined to this crate with `SAFETY:` comments.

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
