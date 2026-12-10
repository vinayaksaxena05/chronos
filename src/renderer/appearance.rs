//! Converts appearance and layout settings into egui drawing values.

use eframe::egui::{Align, Color32};

use chronos::settings::{AppearanceSettings, HorizontalAlign, Rgb, VerticalAlign};

/// `colour` at `opacity` (0.0–1.0). Each element gets its own alpha, so a
/// transparent background never fades the text with it.
pub fn with_opacity(colour: Rgb, opacity: f32) -> Color32 {
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(colour.r, colour.g, colour.b, alpha)
}

pub fn background(appearance: &AppearanceSettings) -> Color32 {
    with_opacity(appearance.background_color, appearance.window_opacity)
}

pub fn time_color(appearance: &AppearanceSettings) -> Color32 {
    with_opacity(appearance.time_color, appearance.time_opacity)
}

pub fn date_color(appearance: &AppearanceSettings) -> Color32 {
    with_opacity(appearance.date_color, appearance.date_opacity)
}

pub fn horizontal(align: HorizontalAlign) -> Align {
    match align {
        HorizontalAlign::Left => Align::Min,
        HorizontalAlign::Center => Align::Center,
        HorizontalAlign::Right => Align::Max,
    }
}

pub fn vertical(align: VerticalAlign) -> Align {
    match align {
        VerticalAlign::Top => Align::Min,
        VerticalAlign::Center => Align::Center,
        VerticalAlign::Bottom => Align::Max,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opacity_maps_to_alpha_without_touching_colour() {
        let white = Rgb::new(255, 255, 255);
        assert_eq!(with_opacity(white, 1.0).a(), 255);
        assert_eq!(with_opacity(white, 0.0).a(), 0);
        assert_eq!(with_opacity(white, 0.5).a(), 128);
        assert_eq!(
            with_opacity(white, 1.0),
            Color32::from_rgb(255, 255, 255),
            "full opacity is the plain colour"
        );
    }

    #[test]
    fn out_of_range_opacity_is_clamped() {
        let red = Rgb::new(255, 0, 0);
        assert_eq!(with_opacity(red, 2.0).a(), 255);
        assert_eq!(with_opacity(red, -1.0).a(), 0);
    }

    #[test]
    fn transparent_background_keeps_text_opaque() {
        let appearance = AppearanceSettings {
            window_opacity: 0.0,
            ..AppearanceSettings::default()
        };
        assert_eq!(background(&appearance).a(), 0);
        assert_eq!(time_color(&appearance).a(), 255);
    }
}
