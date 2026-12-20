//! Out-of-the-box preferences: `01:24:35` in white Arial over a grey date, on
//! a dark, slightly translucent background.

use crate::clock::DateFormat;

use super::model::{
    AppearanceSettings, BehaviourSettings, ClockSettings, DesktopSettings, DockPosition,
    HorizontalAlign, LayoutSettings, MediaPanelMode, Rgb, TypographySettings, VerticalAlign,
};

impl Default for DesktopSettings {
    /// Desktop mode by default: Chronos is a desktop widget, in the top-right
    /// corner of the primary monitor. It falls back to window mode, visibly,
    /// only where the desktop can't host it.
    fn default() -> Self {
        Self {
            desktop_mode: true,
            dock_position: DockPosition::TopRight,
            monitor: None,
            margin_x: 32.0,
            margin_y: 32.0,
            custom_x: 0.0,
            custom_y: 0.0,
            snap_to_edges: true,
            show_media: true,
            media_panel: MediaPanelMode::Hover,
        }
    }
}

/// Installed on every Windows 10/11 machine, and its digits are all the same
/// width, so the time doesn't shift sideways as it ticks.
pub const DEFAULT_FONT: &str = "Arial";

/// Toggles click-through. Rarely used by other applications.
pub const DEFAULT_CLICK_THROUGH_HOTKEY: &str = "Ctrl+Alt+C";

impl Default for BehaviourSettings {
    /// A desktop widget: borderless, above other windows, staying where it
    /// was put. Click-through starts off so a new user can always reach it.
    fn default() -> Self {
        Self {
            always_on_top: true,
            borderless: true,
            click_through: false,
            remember_position: true,
            fixed_size: false,
            click_through_hotkey: DEFAULT_CLICK_THROUGH_HOTKEY.to_owned(),
        }
    }
}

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
            media_opacity: 0.90,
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
            window_x: None,
            window_y: None,
        }
    }
}
