//! The main clock face: the time with the date underneath, aligned inside the
//! window, in the user's fonts, sizes and colours.
//!
//! If the text at its configured size doesn't fit the window, the whole block
//! is shrunk uniformly so nothing is clipped or overlaps.

use std::sync::Arc;

use eframe::egui::{self, FontId, Galley, Rect, pos2, vec2};

use chronos::clock::ClockData;
use chronos::settings::Settings;

use super::appearance;
use super::font_manager::FontManager;

/// Space kept clear around the text, in points.
const MARGIN: f32 = 8.0;
/// Gap between the time and date lines, as a fraction of the date size.
const LINE_GAP_FACTOR: f32 = 0.15;
/// Smallest size text is ever shrunk to.
const MIN_FIT_SIZE: f32 = 4.0;
/// Grow back only when there is this much spare room, so proportional fonts
/// whose width varies slightly from second to second don't make the text
/// size flicker.
const GROW_HYSTERESIS: f32 = 1.05;

/// Remembers the current shrink-to-fit factor between frames.
#[derive(Debug)]
pub struct ClockView {
    fit: f32,
}

impl Default for ClockView {
    fn default() -> Self {
        Self { fit: 1.0 }
    }
}

struct Lines {
    time: Arc<Galley>,
    date: Option<Arc<Galley>>,
    gap: f32,
}

impl Lines {
    fn size(&self) -> egui::Vec2 {
        let time = self.time.size();
        match &self.date {
            Some(date) => vec2(time.x.max(date.size().x), time.y + self.gap + date.size().y),
            None => time,
        }
    }
}

impl ClockView {
    /// Paints the background and the clock text into `rect`.
    pub fn show(
        &mut self,
        ui: &egui::Ui,
        rect: Rect,
        data: &ClockData,
        settings: &Settings,
        fonts: &FontManager,
    ) {
        let painter = ui.painter();
        painter.rect_filled(rect, 0.0, appearance::background(&settings.appearance));

        let area = rect.shrink(MARGIN);
        if area.width() <= 0.0 || area.height() <= 0.0 {
            return;
        }

        let natural = self.layout(ui, data, settings, fonts, 1.0);
        let wanted = fit_factor(natural.size(), area.size());
        if wanted < self.fit || wanted > self.fit * GROW_HYSTERESIS {
            self.fit = wanted;
        }
        let lines = if self.fit < 1.0 {
            self.layout(ui, data, settings, fonts, self.fit)
        } else {
            natural
        };

        let layout = &settings.layout;
        let block = lines.size();
        let block_rect = appearance::vertical(layout.vertical_align)
            .align_size_within_range(block.y, area.y_range());
        let halign = appearance::horizontal(layout.horizontal_align);

        let mut y = block_rect.min;
        let time_height = lines.time.size().y;
        let time_x = halign.align_size_within_range(lines.time.size().x, area.x_range());
        let appearance = &settings.appearance;
        painter.galley(
            pos2(time_x.min, y),
            lines.time,
            appearance::time_color(appearance),
        );
        y += time_height + lines.gap;

        if let Some(date) = lines.date {
            let date_x = halign.align_size_within_range(date.size().x, area.x_range());
            painter.galley(
                pos2(date_x.min, y),
                date,
                appearance::date_color(appearance),
            );
        }
    }

    fn layout(
        &self,
        ui: &egui::Ui,
        data: &ClockData,
        settings: &Settings,
        fonts: &FontManager,
        fit: f32,
    ) -> Lines {
        let scale = settings.layout.scale * fit;
        let time_size = quantize(settings.typography.time_size * scale);
        let date_size = quantize(settings.typography.date_size * scale);
        let painter = ui.painter();

        let time = painter.layout_no_wrap(
            data.time_text().to_owned(),
            FontId::new(time_size, fonts.time_family().clone()),
            appearance::time_color(&settings.appearance),
        );
        let date = data.date_text().map(|text| {
            painter.layout_no_wrap(
                text.to_owned(),
                FontId::new(date_size, fonts.date_family().clone()),
                appearance::date_color(&settings.appearance),
            )
        });

        Lines {
            time,
            date,
            gap: date_size * LINE_GAP_FACTOR,
        }
    }
}

/// How much a block of `content` size must shrink to fit in `available`;
/// 1.0 when it already fits.
fn fit_factor(content: egui::Vec2, available: egui::Vec2) -> f32 {
    if content.x <= 0.0 || content.y <= 0.0 {
        return 1.0;
    }
    (available.x / content.x)
        .min(available.y / content.y)
        .min(1.0)
}

/// Whole-point font sizes, so live resizing reuses a few glyph sizes in the
/// font atlas instead of rasterising a new size every frame.
fn quantize(size: f32) -> f32 {
    size.floor().max(MIN_FIT_SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_that_fits_is_not_scaled() {
        assert_eq!(fit_factor(vec2(100.0, 50.0), vec2(200.0, 100.0)), 1.0);
    }

    #[test]
    fn content_shrinks_by_the_tighter_dimension() {
        assert_eq!(fit_factor(vec2(400.0, 50.0), vec2(200.0, 100.0)), 0.5);
        assert_eq!(fit_factor(vec2(100.0, 400.0), vec2(200.0, 100.0)), 0.25);
    }

    #[test]
    fn empty_content_is_not_scaled() {
        assert_eq!(fit_factor(vec2(0.0, 0.0), vec2(200.0, 100.0)), 1.0);
    }

    #[test]
    fn sizes_are_whole_points_with_a_floor() {
        assert_eq!(quantize(63.7), 63.0);
        assert_eq!(quantize(0.5), MIN_FIT_SIZE);
    }
}
