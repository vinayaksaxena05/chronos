use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::clock::{DateFormat, FormatOptions};

/// All user preferences, grouped the same way as the settings window and the
/// config file's `[clock]`, `[typography]`, `[appearance]`, `[layout]`,
/// `[behaviour]` and `[desktop]` tables. Each group's defaults are in
/// `defaults.rs`.
///
/// Every group is `#[serde(default)]`, so a config file that leaves a value
/// out gets the default for that value instead of failing to load. That also
/// keeps older config files compatible as settings are added.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub clock: ClockSettings,
    pub typography: TypographySettings,
    pub appearance: AppearanceSettings,
    pub layout: LayoutSettings,
    pub behaviour: BehaviourSettings,
    pub desktop: DesktopSettings,
}

/// Desktop-layer integration (work order Revision 2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopSettings {
    /// Draw the clock on the desktop itself: over the wallpaper, under the
    /// icons, behind every application, with a fully transparent background.
    /// When off (or when the desktop can't host it), Chronos uses window mode:
    /// the floating window configured by `[behaviour]`.
    pub desktop_mode: bool,
    /// Where on the monitor's work area (the screen minus the taskbar) the
    /// clock sits.
    pub dock_position: DockPosition,
    /// The monitor, by its Windows device name (e.g. `\\.\DISPLAY2`). `None`
    /// means the primary monitor. Kept while that monitor is disconnected,
    /// so the clock returns to it when it's plugged back in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
    /// Gap from the work area's edges, in logical pixels (scaled by the
    /// monitor's DPI).
    pub margin_x: f32,
    pub margin_y: f32,
    /// For `DockPosition::Custom`: the clock's top-left, relative to the
    /// work area's top-left, in logical pixels.
    pub custom_x: f32,
    pub custom_y: f32,
    /// After repositioning, dock to the nearest position when the clock is
    /// dropped close to it.
    pub snap_to_edges: bool,
    /// Show what's playing beside the clock, from Windows' media sessions.
    /// Off: Chronos doesn't read them at all.
    pub show_media: bool,
    /// When the media panel (what's playing) shows: on hovering the music
    /// note beside the clock, or always.
    pub media_panel: MediaPanelMode,
}

/// When the media panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MediaPanelMode {
    /// Opens while the pointer rests on the music note.
    #[default]
    Hover,
    /// Stays open whenever something is playing or paused.
    Always,
}

/// A docking position on a monitor's work area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DockPosition {
    TopLeft,
    TopCenter,
    #[default]
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
    /// Wherever the user dragged it (`custom_x`, `custom_y`).
    Custom,
}

impl DockPosition {
    /// The nine anchored positions, row by row from the top-left.
    pub const ANCHORS: [DockPosition; 9] = [
        Self::TopLeft,
        Self::TopCenter,
        Self::TopRight,
        Self::CenterLeft,
        Self::Center,
        Self::CenterRight,
        Self::BottomLeft,
        Self::BottomCenter,
        Self::BottomRight,
    ];

    /// Horizontal and vertical placement as fractions (0 = start, 0.5 =
    /// centre, 1 = end); `None` for `Custom`.
    pub fn fractions(self) -> Option<(f32, f32)> {
        let (column, row) = match self {
            Self::TopLeft => (0.0, 0.0),
            Self::TopCenter => (0.5, 0.0),
            Self::TopRight => (1.0, 0.0),
            Self::CenterLeft => (0.0, 0.5),
            Self::Center => (0.5, 0.5),
            Self::CenterRight => (1.0, 0.5),
            Self::BottomLeft => (0.0, 1.0),
            Self::BottomCenter => (0.5, 1.0),
            Self::BottomRight => (1.0, 1.0),
            Self::Custom => return None,
        };
        Some((column, row))
    }
}

/// How the clock window behaves in window mode (`desktop_mode = false`).
///
/// Launching at sign-in is not stored here: the Windows registry is the source
/// of truth for it, so turning it off in Task Manager is respected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BehaviourSettings {
    pub always_on_top: bool,
    /// No title bar or frame; drag anywhere on the clock to move it.
    pub borderless: bool,
    /// Mouse clicks pass through the clock to whatever is behind it. Turned
    /// off from the tray icon or `click_through_hotkey`.
    pub click_through: bool,
    /// Reopen where the window was last placed.
    pub remember_position: bool,
    /// Lock the window size so it can't be resized by dragging its edges.
    pub fixed_size: bool,
    /// Global shortcut that toggles click-through, e.g. `Ctrl+Alt+C`. Empty
    /// disables it.
    pub click_through_hotkey: String,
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
    /// The media panel's background (it uses `background_color`).
    #[serde(serialize_with = "tidy_f32")]
    pub media_opacity: f32,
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
    /// Clock window position (top-left of the frame) in logical points.
    /// `None` until the window has been moved, or when
    /// `BehaviourSettings::remember_position` is off; Windows then places it.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "tidy_option_f32"
    )]
    pub window_x: Option<f32>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "tidy_option_f32"
    )]
    pub window_y: Option<f32>,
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

/// `tidy_f32` for optional values. `None` is skipped by
/// `skip_serializing_if`, since TOML has no null.
fn tidy_option_f32<S: Serializer>(value: &Option<f32>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => tidy_f32(value, serializer),
        None => serializer.serialize_none(),
    }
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
