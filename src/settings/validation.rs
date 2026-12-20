//! Limits for every numeric setting, and repair of out-of-range values.
//!
//! The settings window uses these same ranges for its sliders, so it cannot
//! produce invalid values; validation is the safety net for values that come
//! from elsewhere (the config file in Phase 4).

use std::fmt;
use std::ops::RangeInclusive;

use super::defaults::{DEFAULT_CLICK_THROUGH_HOTKEY, DEFAULT_FONT};
use super::hotkey::Hotkey;
use super::model::{BehaviourSettings, Settings, TypographySettings};

pub const TIME_SIZE_RANGE: RangeInclusive<f32> = 8.0..=300.0;
pub const DATE_SIZE_RANGE: RangeInclusive<f32> = 6.0..=150.0;
pub const FONT_WEIGHT_RANGE: RangeInclusive<u16> = 100..=900;
pub const OPACITY_RANGE: RangeInclusive<f32> = 0.0..=1.0;
pub const SCALE_RANGE: RangeInclusive<f32> = 0.25..=4.0;
pub const WINDOW_WIDTH_RANGE: RangeInclusive<f32> = 160.0..=8192.0;
pub const WINDOW_HEIGHT_RANGE: RangeInclusive<f32> = 60.0..=8192.0;
/// Window positions further than this from the origin can't be on any real
/// desktop; they come from a damaged or hand-edited file.
pub const WINDOW_POSITION_LIMIT: f32 = 100_000.0;
/// Gap between a docked desktop clock and the work area's edges.
pub const DOCK_MARGIN_RANGE: RangeInclusive<f32> = 0.0..=400.0;
/// Longer than any real font family name; guards against garbage input.
const MAX_FONT_NAME_LEN: usize = 128;

/// One value that was out of range and has been repaired.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidationIssue {
    pub field: &'static str,
    pub problem: String,
}

impl fmt::Display for ValidationIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.problem)
    }
}

impl Settings {
    /// Repairs any out-of-range or malformed value in place: numbers are
    /// clamped into range, non-finite numbers and unusable font names are
    /// replaced with defaults. Returns what was repaired, so callers can log
    /// it. Valid settings are left untouched and produce no issues.
    pub fn validate(&mut self) -> Vec<ValidationIssue> {
        let mut issues = Vec::new();
        let defaults = Settings::default();

        let t = &mut self.typography;
        let dt = &defaults.typography;
        clamp_f32(
            &mut t.time_size,
            TIME_SIZE_RANGE,
            dt.time_size,
            "typography.time_size",
            &mut issues,
        );
        clamp_f32(
            &mut t.date_size,
            DATE_SIZE_RANGE,
            dt.date_size,
            "typography.date_size",
            &mut issues,
        );
        clamp_weight(&mut t.time_weight, "typography.time_weight", &mut issues);
        clamp_weight(&mut t.date_weight, "typography.date_weight", &mut issues);
        repair_font_names(t, &mut issues);

        let a = &mut self.appearance;
        let da = &defaults.appearance;
        clamp_f32(
            &mut a.window_opacity,
            OPACITY_RANGE,
            da.window_opacity,
            "appearance.window_opacity",
            &mut issues,
        );
        clamp_f32(
            &mut a.time_opacity,
            OPACITY_RANGE,
            da.time_opacity,
            "appearance.time_opacity",
            &mut issues,
        );
        clamp_f32(
            &mut a.date_opacity,
            OPACITY_RANGE,
            da.date_opacity,
            "appearance.date_opacity",
            &mut issues,
        );
        clamp_f32(
            &mut a.media_opacity,
            OPACITY_RANGE,
            da.media_opacity,
            "appearance.media_opacity",
            &mut issues,
        );

        let l = &mut self.layout;
        let dl = &defaults.layout;
        clamp_f32(
            &mut l.scale,
            SCALE_RANGE,
            dl.scale,
            "layout.scale",
            &mut issues,
        );
        clamp_f32(
            &mut l.window_width,
            WINDOW_WIDTH_RANGE,
            dl.window_width,
            "layout.window_width",
            &mut issues,
        );
        clamp_f32(
            &mut l.window_height,
            WINDOW_HEIGHT_RANGE,
            dl.window_height,
            "layout.window_height",
            &mut issues,
        );
        check_position(&mut l.window_x, "layout.window_x", &mut issues);
        check_position(&mut l.window_y, "layout.window_y", &mut issues);

        repair_hotkey(&mut self.behaviour, &mut issues);

        let d = &mut self.desktop;
        let dd = &defaults.desktop;
        clamp_f32(
            &mut d.margin_x,
            DOCK_MARGIN_RANGE,
            dd.margin_x,
            "desktop.margin_x",
            &mut issues,
        );
        clamp_f32(
            &mut d.margin_y,
            DOCK_MARGIN_RANGE,
            dd.margin_y,
            "desktop.margin_y",
            &mut issues,
        );
        let custom_range = -WINDOW_POSITION_LIMIT..=WINDOW_POSITION_LIMIT;
        clamp_f32(
            &mut d.custom_x,
            custom_range.clone(),
            0.0,
            "desktop.custom_x",
            &mut issues,
        );
        clamp_f32(
            &mut d.custom_y,
            custom_range,
            0.0,
            "desktop.custom_y",
            &mut issues,
        );
        // An empty name can only mean "no particular monitor".
        if d.monitor
            .as_deref()
            .is_some_and(|name| name.trim().is_empty())
        {
            d.monitor = None;
        }

        issues
    }
}

/// A position that is not a plausible desktop coordinate is forgotten, so
/// Windows places the window instead.
fn check_position(value: &mut Option<f32>, field: &'static str, issues: &mut Vec<ValidationIssue>) {
    if let Some(original) = *value
        && !(original.is_finite() && original.abs() <= WINDOW_POSITION_LIMIT)
    {
        *value = None;
        issues.push(ValidationIssue {
            field,
            problem: format!("{original} is not a usable position; Windows will place the window"),
        });
    }
}

/// An unparseable hotkey falls back to the default; a valid one is rewritten
/// in canonical form (`ctrl + alt + c` becomes `Ctrl+Alt+C`). Empty means no
/// hotkey and is left alone.
fn repair_hotkey(behaviour: &mut BehaviourSettings, issues: &mut Vec<ValidationIssue>) {
    let text = behaviour.click_through_hotkey.trim();
    if text.is_empty() {
        behaviour.click_through_hotkey.clear();
        return;
    }
    match text.parse::<Hotkey>() {
        Ok(hotkey) => behaviour.click_through_hotkey = hotkey.to_string(),
        Err(error) => {
            issues.push(ValidationIssue {
                field: "behaviour.click_through_hotkey",
                problem: format!("{error}; using {DEFAULT_CLICK_THROUGH_HOTKEY}"),
            });
            behaviour.click_through_hotkey = DEFAULT_CLICK_THROUGH_HOTKEY.to_owned();
        }
    }
}

fn clamp_f32(
    value: &mut f32,
    range: RangeInclusive<f32>,
    default: f32,
    field: &'static str,
    issues: &mut Vec<ValidationIssue>,
) {
    let original = *value;
    if !original.is_finite() {
        *value = default;
        issues.push(ValidationIssue {
            field,
            problem: format!("{original} is not a number, using default {default}"),
        });
    } else if !range.contains(&original) {
        *value = original.clamp(*range.start(), *range.end());
        issues.push(ValidationIssue {
            field,
            problem: format!(
                "{original} is outside {}..={}, using {}",
                range.start(),
                range.end(),
                *value
            ),
        });
    }
}

fn clamp_weight(value: &mut u16, field: &'static str, issues: &mut Vec<ValidationIssue>) {
    let original = *value;
    if !FONT_WEIGHT_RANGE.contains(&original) {
        *value = original.clamp(*FONT_WEIGHT_RANGE.start(), *FONT_WEIGHT_RANGE.end());
        issues.push(ValidationIssue {
            field,
            problem: format!("weight {original} is outside 100..=900, using {}", *value),
        });
    }
}

fn repair_font_names(typography: &mut TypographySettings, issues: &mut Vec<ValidationIssue>) {
    for (name, field) in [
        (&mut typography.time_font, "typography.time_font"),
        (&mut typography.date_font, "typography.date_font"),
    ] {
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.len() > MAX_FONT_NAME_LEN {
            issues.push(ValidationIssue {
                field,
                problem: format!("unusable font name {name:?}, using {DEFAULT_FONT}"),
            });
            *name = DEFAULT_FONT.to_owned();
        } else if trimmed.len() != name.len() {
            *name = trimmed.to_owned();
        }
    }
}
