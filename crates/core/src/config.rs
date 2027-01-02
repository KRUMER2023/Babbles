//! TOML configuration types with atomic save and corrupt-file backup/fallback.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub hotkeys: HotkeysConfig,
    pub audio: AudioConfig,
    pub engine: EngineConfig,
    pub toggle: ToggleConfig,
    pub glossary: GlossaryConfig,
    pub ui: UiConfig,
    pub replacements: Vec<ReplacementEntry>,
    pub commands: Vec<CommandEntry>,
}

/// Whole-word, case-insensitive text replacement entry in TOML config.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplacementEntry {
    pub find: String,
    pub replace: String,
}

/// User-defined voice command entry in TOML config.
/// `action` is one of `"open_app"`, `"open_url"`, or `"keys"`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandEntry {
    pub phrase: String,
    pub action: String,
    pub target: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    /// When true, the recording pill uses a single steady level bar instead of animated bars.
    pub reduced_motion: bool,
    /// When false, the floating recording pill window is hidden (tray & hotkeys still work).
    pub show_pill: bool,
    /// When true, allocates/shows the log console terminal window.
    pub show_terminal: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            reduced_motion: false,
            show_pill: true,
            show_terminal: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeysConfig {
    pub push_to_talk: String,
    pub toggle: String,
    pub command: String,
}

impl Default for HotkeysConfig {
    fn default() -> Self {
        Self {
            push_to_talk: "Ctrl+Space".to_string(),
            toggle: "Ctrl+Alt+Space".to_string(),
            command: "Ctrl+Shift+Space".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    pub device: String,
    pub preroll_ms: u32,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            device: "default".to_string(),
            preroll_ms: 300,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineConfig {
    pub model: String,
    pub threads: usize,
    pub beam: usize,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            model: "en-ru-uk".to_string(),
            threads: 2,
            beam: 4,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToggleConfig {
    pub silence_timeout_s: u64,
}

impl Default for ToggleConfig {
    fn default() -> Self {
        Self {
            silence_timeout_s: 60,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlossaryConfig {
    pub phrases: Vec<String>,
}

/// Result of loading config from disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadOutcome {
    /// Loaded cleanly from an existing file.
    Loaded(Config),
    /// File did not exist; defaults returned.
    Missing(Config),
    /// File was invalid TOML; preserved at `<path>.bak` and defaults returned.
    RecoveredDefaults { config: Config, backup_path: String },
}

/// Load TOML config from `path`. Never crashes on invalid files.
pub fn load_config(path: &Path) -> Result<LoadOutcome, String> {
    if !path.exists() {
        return Ok(LoadOutcome::Missing(Config::default()));
    }
    let raw = fs::read_to_string(path).map_err(|e| format!("failed to read config: {e}"))?;
    match toml::from_str::<Config>(&raw) {
        Ok(cfg) => Ok(LoadOutcome::Loaded(cfg)),
        Err(_) => {
            let backup_path = format!("{}.bak", path.display());
            fs::copy(path, &backup_path).map_err(|e| format!("failed to backup config: {e}"))?;
            Ok(LoadOutcome::RecoveredDefaults {
                config: Config::default(),
                backup_path,
            })
        }
    }
}

/// Atomically write config to `path` via a temp file + rename.
pub fn save_config_atomic(path: &Path, config: &Config) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("failed to create config dir: {e}"))?;
    }
    let text =
        toml::to_string_pretty(config).map_err(|e| format!("failed to encode config: {e}"))?;
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, text).map_err(|e| format!("failed to write temp config: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| format!("failed to replace config: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_path(name: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir().join(format!("babbles_cfg_{name}_{nanos}.toml"))
    }

    #[test]
    fn missing_file_returns_defaults() {
        let path = temp_path("missing");
        assert_eq!(
            load_config(&path).expect("ok"),
            LoadOutcome::Missing(Config::default())
        );
    }

    #[test]
    fn atomic_save_and_reload_roundtrip() {
        let path = temp_path("roundtrip");
        let mut cfg = Config::default();
        cfg.engine.threads = 4;
        cfg.glossary.phrases = vec!["TinyASR".to_string()];

        save_config_atomic(&path, &cfg).expect("save ok");
        assert_eq!(
            load_config(&path).expect("load ok"),
            LoadOutcome::Loaded(cfg)
        );
        let _ = fs::remove_file(path);
    }

    #[test]
    fn corrupt_file_is_backed_up_and_falls_back() {
        let path = temp_path("corrupt");
        fs::write(&path, "not valid = [toml").expect("write ok");
        match load_config(&path).expect("recover ok") {
            LoadOutcome::RecoveredDefaults {
                config,
                backup_path,
            } => {
                assert_eq!(config, Config::default());
                assert!(Path::new(&backup_path).exists());
                let _ = fs::remove_file(backup_path);
            }
            other => panic!("expected RecoveredDefaults, got {other:?}"),
        }
        let _ = fs::remove_file(path);
    }
}
