//! Platform-independent hotkey parsing and exact modifier matching.

/// Modifier flags tracked by the keyboard hook.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// True when Right Alt (AltGr) is pressed; never matches `Ctrl+Alt`.
    pub alt_gr: bool,
}

/// Parsed keyboard shortcut (modifiers + virtual key code).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub vk: u32,
}

impl Shortcut {
    /// Parse strings like `"Ctrl+Space"`, `"Ctrl+Alt+Space"`, `"Ctrl+Shift+Space"`.
    pub fn parse(spec: &str) -> Result<Self, String> {
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut vk = None;

        for part in spec.split('+').map(str::trim).filter(|p| !p.is_empty()) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "alt" => alt = true,
                "shift" => shift = true,
                "space" => vk = Some(0x20),
                "esc" | "escape" => vk = Some(0x1B),
                single if single.len() == 1 => {
                    let b = single.as_bytes()[0].to_ascii_uppercase();
                    if b.is_ascii_alphanumeric() {
                        vk = Some(b as u32);
                    } else {
                        return Err(format!("unsupported key in shortcut: {part}"));
                    }
                }
                other => return Err(format!("unsupported key in shortcut: {other}")),
            }
        }

        let vk = vk.ok_or_else(|| format!("shortcut missing key: {spec}"))?;
        Ok(Self {
            ctrl,
            alt,
            shift,
            vk,
        })
    }

    /// Match modifiers exactly. AltGr never matches `Ctrl+Alt`.
    pub fn matches(&self, vk: u32, mods: Modifiers) -> bool {
        if vk != self.vk {
            return false;
        }
        if self.ctrl && self.alt && mods.alt_gr {
            return false;
        }
        self.ctrl == mods.ctrl && self.alt == mods.alt && self.shift == mods.shift
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_modifier_matching_prevents_overlap() {
        let ptt = Shortcut::parse("Ctrl+Space").expect("parse");
        let toggle = Shortcut::parse("Ctrl+Alt+Space").expect("parse");

        let ctrl_alt = Modifiers {
            ctrl: true,
            alt: true,
            shift: false,
            alt_gr: false,
        };
        assert!(!ptt.matches(0x20, ctrl_alt));
        assert!(toggle.matches(0x20, ctrl_alt));
    }

    #[test]
    fn alt_gr_does_not_match_ctrl_alt() {
        let toggle = Shortcut::parse("Ctrl+Alt+Space").expect("parse");
        let alt_gr = Modifiers {
            ctrl: true,
            alt: true,
            shift: false,
            alt_gr: true,
        };
        assert!(!toggle.matches(0x20, alt_gr));
    }
}
