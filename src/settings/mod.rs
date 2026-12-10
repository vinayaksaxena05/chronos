//! User preferences: the typed model, its defaults and its validation rules.
//!
//! Persistence (TOML load/save) arrives in Phase 4 as `manager.rs`.

mod defaults;
mod model;
mod validation;

pub use defaults::DEFAULT_FONT;
pub use model::{
    AppearanceSettings, ClockSettings, HorizontalAlign, LayoutSettings, ParseColorError, Rgb,
    Settings, TypographySettings, VerticalAlign,
};
pub use validation::{
    DATE_SIZE_RANGE, FONT_WEIGHT_RANGE, OPACITY_RANGE, SCALE_RANGE, TIME_SIZE_RANGE,
    ValidationIssue, WINDOW_HEIGHT_RANGE, WINDOW_WIDTH_RANGE,
};
