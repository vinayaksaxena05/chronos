//! Out-of-the-box preferences: `01:24:35` in white Arial over a grey date, on
//! a dark, slightly translucent background.

use crate::clock::DateFormat;

use super::model::{
    AppearanceSettings, ClockSettings, HorizontalAlign, LayoutSettings, Rgb, TypographySettings,
    VerticalAlign,
};

/// Installed on every Windows 10/11 machine, and its digits are all the same
/// width, so the time doesn't shift sideways as it ticks.
pub const DEFAULT_FONT: &str = "Arial";

impl Default for ClockSettings {
    fn default() -> Self {
        Self {
            use_24_hour: true,
            show_seconds: true,
            show_date: true,
            show_weekday: true,
            date_format: DateFormat::Long,
        }
    }
}

impl Default for TypographySettings {
    fn default() -> Self {
        Self {
            time_font: DEFAULT_FONT.to_owned(),
            date_font: DEFAULT_FONT.to_owned(),
            time_size: 64.0,
            date_size: 18.0,
            time_weight: 400,
            date_weight: 400,
        }
    }
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            time_color: Rgb::new(0xFF, 0xFF, 0xFF),
            date_color: Rgb::new(0xAA, 0xAA, 0xAA),
            background_color: Rgb::new(0x10, 0x15, 0x1F),
            window_opacity: 0.90,
            time_opacity: 1.0,
            date_opacity: 0.75,
        }
    }
}

impl Default for LayoutSettings {
    fn default() -> Self {
        Self {
            horizontal_align: HorizontalAlign::Center,
            vertical_align: VerticalAlign::Center,
            scale: 1.0,
            window_width: 320.0,
            window_height: 110.0,
        }
    }
}
