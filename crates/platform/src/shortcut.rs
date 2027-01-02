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
                "enter" | "return" => vk = Some(0x0D),
                "tab" => vk = Some(0x09),
                "backspace" | "bksp" => vk = Some(0x08),
                "delete" | "del" => vk = Some(0x2E),
                "insert" | "ins" => vk = Some(0x2D),
                "home" => vk = Some(0x24),
                "end" => vk = Some(0x23),
                "pageup" | "pgup" => vk = Some(0x21),
                "pagedown" | "pgdn" => vk = Some(0x22),
                "prtsc" | "printscreen" | "snapshot" => vk = Some(0x2C),
                "left" => vk = Some(0x25),
                "up" => vk = Some(0x26),
                "right" => vk = Some(0x27),
                "down" => vk = Some(0x28),
                "f1" => vk = Some(0x70),
                "f2" => vk = Some(0x71),
                "f3" => vk = Some(0x72),
                "f4" => vk = Some(0x73),
                "f5" => vk = Some(0x74),
                "f6" => vk = Some(0x75),
                "f7" => vk = Some(0x76),
                "f8" => vk = Some(0x77),
                "f9" => vk = Some(0x78),
                "f10" => vk = Some(0x79),
                "f11" => vk = Some(0x7A),
                "f12" => vk = Some(0x7B),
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

    #[test]
    fn parses_extended_keys() {
        assert_eq!(Shortcut::parse("PrtSc").expect("prtsc").vk, 0x2C);
        assert_eq!(Shortcut::parse("Alt+Tab").expect("alt+tab").vk, 0x09);
        assert_eq!(Shortcut::parse("Enter").expect("enter").vk, 0x0D);
        assert_eq!(Shortcut::parse("Backspace").expect("bksp").vk, 0x08);
        assert_eq!(Shortcut::parse("Ctrl+F5").expect("f5").vk, 0x74);
        assert_eq!(Shortcut::parse("Shift+Delete").expect("del").vk, 0x2E);
        assert_eq!(Shortcut::parse("Left").expect("left").vk, 0x25);
    }
}
