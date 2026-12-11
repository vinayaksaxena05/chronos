//! Global keyboard shortcuts, written as text such as `Ctrl+Alt+C`.
//!
//! This is only the platform-independent description; the Windows layer
//! turns it into a `RegisterHotKey` call.

use std::fmt;
use std::str::FromStr;

/// A key combination with at least one of Ctrl, Alt or Win, so a global
/// shortcut can never swallow ordinary typing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub key: HotkeyKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyKey {
    /// `A`–`Z`, stored uppercase.
    Letter(char),
    /// `0`–`9`.
    Digit(u8),
    /// `F1`–`F24`.
    Function(u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseHotkeyError(String);

impl fmt::Display for ParseHotkeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParseHotkeyError {}

impl FromStr for Hotkey {
    type Err = ParseHotkeyError;

    /// Parses `Ctrl+Alt+C`, `ctrl + shift + f9`, `Win+Alt+7` and the like.
    /// Modifier names are case-insensitive; `Control` and `Super` are also
    /// accepted.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = |reason: &str| ParseHotkeyError(format!("{text:?}: {reason}"));
        let mut hotkey = Hotkey {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            key: HotkeyKey::Letter('A'),
        };
        let mut key = None;

        for part in text.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "" => return Err(error("empty part; use e.g. Ctrl+Alt+C")),
                "ctrl" | "control" => hotkey.ctrl = true,
                "alt" => hotkey.alt = true,
                "shift" => hotkey.shift = true,
                "win" | "super" => hotkey.win = true,
                other => {
                    if key.is_some() {
                        return Err(error("only one key besides Ctrl, Alt, Shift and Win"));
                    }
                    key = Some(
                        parse_key(other)
                            .ok_or_else(|| error("the key must be A-Z, 0-9 or F1-F24"))?,
                    );
                }
            }
        }

        hotkey.key = key.ok_or_else(|| error("missing a key, e.g. Ctrl+Alt+C"))?;
        if !(hotkey.ctrl || hotkey.alt || hotkey.win) {
            return Err(error(
                "needs Ctrl, Alt or Win so it can't clash with typing",
            ));
        }
        Ok(hotkey)
    }
}

fn parse_key(name: &str) -> Option<HotkeyKey> {
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphabetic() => {
            Some(HotkeyKey::Letter(c.to_ascii_uppercase()))
        }
        (Some(c), None) if c.is_ascii_digit() => Some(HotkeyKey::Digit(c as u8 - b'0')),
        (Some('f'), Some(_)) => match name[1..].parse::<u8>() {
            Ok(n @ 1..=24) => Some(HotkeyKey::Function(n)),
            _ => None,
        },
        _ => None,
    }
}

impl fmt::Display for Hotkey {
    /// Canonical form, e.g. `Ctrl+Alt+C`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (held, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
            (self.win, "Win+"),
        ] {
            if held {
                f.write_str(name)?;
            }
        }
        match self.key {
            HotkeyKey::Letter(c) => write!(f, "{c}"),
            HotkeyKey::Digit(d) => write!(f, "{d}"),
            HotkeyKey::Function(n) => write!(f, "F{n}"),
        }
    }
}
