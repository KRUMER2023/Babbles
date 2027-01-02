//! Platform-independent text replacements and user-defined command matching.
//!
//! No Windows or Tauri dependencies are allowed in this crate.

pub mod command;
pub mod replace;

pub use command::{CommandAction, CommandRule, is_safe_url, match_command, normalize_phrase};
pub use replace::{ReplacementRule, apply_replacements};
