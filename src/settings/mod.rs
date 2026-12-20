//! User preferences: the typed model, its defaults, its validation rules and
//! its persistence in `config.toml`.

mod defaults;
mod docking;
mod hotkey;
mod manager;
mod model;
mod validation;

pub use defaults::{DEFAULT_CLICK_THROUGH_HOTKEY, DEFAULT_FONT};
pub use docking::{Area, dock_origin, snap};
pub use hotkey::{Hotkey, HotkeyKey, ParseHotkeyError};
pub use manager::{
    CONFIG_VERSION, ConfigParseError, ConfigSource, ConfigStore, LoadReport, SAVE_DELAY, load,
    parse, save, to_toml,
};
pub use model::{
    AppearanceSettings, BehaviourSettings, ClockSettings, DesktopSettings, DockPosition,
    HorizontalAlign, LayoutSettings, MediaPanelMode, ParseColorError, Rgb, Settings,
    TypographySettings, VerticalAlign,
};
pub use validation::{
    DATE_SIZE_RANGE, DOCK_MARGIN_RANGE, FONT_WEIGHT_RANGE, OPACITY_RANGE, SCALE_RANGE,
    TIME_SIZE_RANGE, ValidationIssue, WINDOW_HEIGHT_RANGE, WINDOW_POSITION_LIMIT,
    WINDOW_WIDTH_RANGE,
};
