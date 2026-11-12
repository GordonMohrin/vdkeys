//! Hotkeys as text like "Win+Shift+3".

use std::fmt;

pub const MOD_WIN: u8 = 1;
pub const MOD_SHIFT: u8 = 2;
pub const MOD_CTRL: u8 = 4;
pub const MOD_ALT: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub mods: u8,
    pub vk: u8,
}

/// Named keys besides 0–9, A–Z, F1–F24 and Num0–Num9.
const NAMES: &[(&str, u8)] = &[
    ("Backspace", 0x08),
    ("Tab", 0x09),
    ("Enter", 0x0D),
    ("Pause", 0x13),
    ("Esc", 0x1B),
    ("Space", 0x20),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("End", 0x23),
    ("Home", 0x24),
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("PrintScreen", 0x2C),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("NumMultiply", 0x6A),
    ("NumPlus", 0x6B),
    ("NumMinus", 0x6D),
    ("NumDecimal", 0x6E),
    ("NumDivide", 0x6F),
    ("Plus", 0xBB),
    ("Comma", 0xBC),
    ("Minus", 0xBD),
    ("Period", 0xBE),
];

impl Hotkey {
    pub fn parse(s: &str) -> Result<Hotkey, String> {
        let mut mods = 0;
        let mut vk = None;
        for part in s.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "win" => mods |= MOD_WIN,
                "shift" => mods |= MOD_SHIFT,
                "ctrl" | "control" => mods |= MOD_CTRL,
                "alt" => mods |= MOD_ALT,
                key => {
                    if vk.is_some() {
                        return Err(format!("\"{s}\": more than one key"));
                    }
                    vk = Some(key_code(key).ok_or_else(|| format!("\"{s}\": unknown key \"{part}\""))?);
                }
            }
        }
        let vk = vk.ok_or_else(|| format!("\"{s}\": no key given"))?;
        let hotkey = Hotkey { mods, vk };
        hotkey.validate().map_err(|e| format!("\"{s}\": {e}"))?;
        Ok(hotkey)
    }

    /// Without Win, Ctrl or Alt the hotkey would swallow normal typing.
    pub fn validate(&self) -> Result<(), String> {
        if is_modifier(self.vk as u32) {
            return Err("needs a key other than Win, Shift, Ctrl and Alt".into());
        }
        if self.mods & (MOD_WIN | MOD_CTRL | MOD_ALT) == 0 {
            return Err("needs at least Win, Ctrl or Alt".into());
        }
        if is_reserved(self.mods, self.vk) {
            return Err("is reserved by Windows".into());
        }
        Ok(())
    }
}

/// Combinations Windows itself needs (window switching, Start menu,
/// Task Manager). vdkeys must never register or swallow them.
pub fn is_reserved(mods: u8, vk: u8) -> bool {
    const VK_TAB: u8 = 0x09;
    const VK_ESC: u8 = 0x1B;
    let m = mods & !MOD_SHIFT;
    (vk == VK_TAB && m == MOD_ALT) || (vk == VK_ESC && (m == MOD_ALT || m == MOD_CTRL))
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for (bit, name) in [(MOD_WIN, "Win"), (MOD_CTRL, "Ctrl"), (MOD_ALT, "Alt"), (MOD_SHIFT, "Shift")] {
            if self.mods & bit != 0 {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(&key_name(self.vk))
    }
}

/// Win, Shift, Ctrl, Alt (left/right/generic).
pub fn is_modifier(vk: u32) -> bool {
    matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

fn key_name(vk: u8) -> String {
    match vk {
        b'0'..=b'9' | b'A'..=b'Z' => (vk as char).to_string(),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        _ => NAMES
            .iter()
            .find(|(_, code)| *code == vk)
            .map_or_else(|| format!("VK_{vk:02X}"), |(name, _)| name.to_string()),
    }
}

fn key_code(key: &str) -> Option<u8> {
    let b = key.as_bytes();
    if b.len() == 1 && (b[0].is_ascii_digit() || b[0].is_ascii_lowercase()) {
        return Some(b[0].to_ascii_uppercase());
    }
    if let Some(n) = key.strip_prefix("num").and_then(|n| n.parse::<u8>().ok()) {
        return (n <= 9).then_some(0x60 + n);
    }
    if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
        return (1..=24).contains(&n).then(|| 0x6F + n);
    }
    if let Some(hex) = key.strip_prefix("vk_") {
        return u8::from_str_radix(hex, 16).ok().filter(|&v| v != 0);
    }
    NAMES.iter().find(|(name, _)| name.eq_ignore_ascii_case(key)).map(|(_, code)| *code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        assert_eq!(Hotkey::parse("Win+1"), Ok(Hotkey { mods: MOD_WIN, vk: b'1' }));
        assert_eq!(Hotkey::parse(" win + SHIFT + p "), Ok(Hotkey { mods: MOD_WIN | MOD_SHIFT, vk: b'P' }));
        assert_eq!(Hotkey::parse("Ctrl+Alt+F12").unwrap().vk, 0x7B);
        assert_eq!(Hotkey::parse("control+Num7").unwrap().vk, 0x67);
        assert_eq!(Hotkey::parse("Win+left").unwrap().vk, 0x25);
        assert_eq!(Hotkey::parse("Alt+VK_DE").unwrap().vk, 0xDE);
        assert!(Hotkey::parse("1").is_err());
        assert!(Hotkey::parse("Shift+1").is_err());
        assert!(Hotkey::parse("Win+1+2").is_err());
        assert!(Hotkey::parse("Win+Hyper").is_err());
        assert!(Hotkey::parse("Win+F25").is_err());
        assert!(Hotkey::parse("Win+Shift").is_err());
    }

    #[test]
    fn reserved_are_rejected() {
        for s in ["Alt+Tab", "Alt+Shift+Tab", "Ctrl+Esc", "Ctrl+Shift+Esc", "Alt+Esc"] {
            assert!(Hotkey::parse(s).and_then(|h| h.validate()).is_err(), "{s}");
        }
        assert!(Hotkey::parse("Win+Tab").unwrap().validate().is_ok());
    }

    #[test]
    fn round_trips() {
        for s in ["Win+Shift+3", "Win+Ctrl+Alt+Shift+F5", "Alt+Num0", "Win+PageDown", "Ctrl+VK_DE"] {
            let h = Hotkey::parse(s).unwrap();
            assert_eq!(h.to_string(), s);
            assert_eq!(Hotkey::parse(&h.to_string()), Ok(h));
        }
    }
}
