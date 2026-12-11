use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::clock::{DateFormat, FormatOptions};

/// All user preferences, grouped the same way as the settings window and the
/// config file's `[clock]`, `[typography]`, `[appearance]` and `[layout]`
/// tables. Window behaviour settings arrive in Phase 5.
/// Each group's defaults are in `defaults.rs`.
///
/// Every group is `#[serde(default)]`, so a config file that leaves a value
/// out gets the default for that value instead of failing to load.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub clock: ClockSettings,
    pub typography: TypographySettings,
    pub appearance: AppearanceSettings,
    pub layout: LayoutSettings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClockSettings {
    pub use_24_hour: bool,
    pub show_seconds: bool,
    pub show_date: bool,
    pub show_weekday: bool,
    pub date_format: DateFormat,
}

impl ClockSettings {
    /// The clock engine's view of these preferences.
    pub fn format_options(&self) -> FormatOptions {
        FormatOptions {
            use_24_hour: self.use_24_hour,
            show_seconds: self.show_seconds,
            show_date: self.show_date,
            show_weekday: self.show_weekday,
            date_format: self.date_format,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TypographySettings {
    /// Installed font family name, e.g. `Arial`. Falls back to the built-in
    /// font when not installed.
    pub time_font: String,
    pub date_font: String,
    /// Font sizes in points, before `LayoutSettings::scale`.
    #[serde(serialize_with = "tidy_f32")]
    pub time_size: f32,
    #[serde(serialize_with = "tidy_f32")]
    pub date_size: f32,
    /// CSS-style weights: 100 (thin) to 900 (black), 400 is regular.
    pub time_weight: u16,
    pub date_weight: u16,
}

/// Colours are stored without alpha; each element has its own opacity so a
/// transparent background never makes the text transparent too.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceSettings {
    pub time_color: Rgb,
    pub date_color: Rgb,
    pub background_color: Rgb,
    /// 0.0 (fully transparent) to 1.0 (opaque).
    #[serde(serialize_with = "tidy_f32")]
    pub window_opacity: f32,
    #[serde(serialize_with = "tidy_f32")]
    pub time_opacity: f32,
    #[serde(serialize_with = "tidy_f32")]
    pub date_opacity: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutSettings {
    pub horizontal_align: HorizontalAlign,
    pub vertical_align: VerticalAlign,
    /// Multiplies both font sizes.
    #[serde(serialize_with = "tidy_f32")]
    pub scale: f32,
    /// Clock window inner size in logical points.
    #[serde(serialize_with = "tidy_f32")]
    pub window_width: f32,
    #[serde(serialize_with = "tidy_f32")]
    pub window_height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HorizontalAlign {
    Left,
    #[default]
    Center,
    Right,
}

impl HorizontalAlign {
    pub const ALL: [HorizontalAlign; 3] = [Self::Left, Self::Center, Self::Right];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VerticalAlign {
    Top,
    #[default]
    Center,
    Bottom,
}

impl VerticalAlign {
    pub const ALL: [VerticalAlign; 3] = [Self::Top, Self::Center, Self::Bottom];
}

/// TOML numbers are 64-bit, and widening an `f32` such as `0.9` gives
/// `0.8999999761581421`. Writing the `f32`'s own shortest decimal form keeps
/// the config file readable (`0.9`).
fn tidy_f32<S: Serializer>(value: &f32, serializer: S) -> Result<S::Ok, S::Error> {
    let shortest: f64 = value.to_string().parse().unwrap_or(f64::from(*value));
    serializer.serialize_f64(shortest)
}

/// An sRGB colour, written as `#RRGGBB` in the config file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Parses `#RRGGBB` or `RRGGBB` (case-insensitive).
    pub fn from_hex(text: &str) -> Result<Self, ParseColorError> {
        let hex = text.trim();
        let hex = hex.strip_prefix('#').unwrap_or(hex);
        if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(ParseColorError {
                input: text.to_owned(),
            });
        }
        let channel = |i: usize| {
            u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| ParseColorError {
                input: text.to_owned(),
            })
        };
        Ok(Self::new(channel(0)?, channel(2)?, channel(4)?))
    }

    pub fn to_array(self) -> [u8; 3] {
        [self.r, self.g, self.b]
    }

    pub fn from_array([r, g, b]: [u8; 3]) -> Self {
        Self::new(r, g, b)
    }
}

impl fmt::Display for Rgb {
    /// Formats as `#RRGGBB`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

impl FromStr for Rgb {
    type Err = ParseColorError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_hex(s)
    }
}

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Rgb::from_hex(&text).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseColorError {
    pub input: String,
}

impl fmt::Display for ParseColorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid colour {:?}, expected #RRGGBB", self.input)
    }
}

impl std::error::Error for ParseColorError {}
