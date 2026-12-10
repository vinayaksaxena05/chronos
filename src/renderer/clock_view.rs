//! The main clock face: the time, with the date underneath in smaller type,
//! centred as a block in the available space.
//!
//! Sizes and colours are fixed in Phase 2. Phase 3 replaces them with
//! user-configurable appearance settings.

use eframe::egui::{self, FontId, pos2};

use chronos::clock::ClockData;

/// Monospace keeps every digit the same width, so the time doesn't shift
/// sideways each second.
const TIME_FONT_SIZE: f32 = 48.0;
const DATE_FONT_SIZE: f32 = 16.0;
/// Vertical gap between the time and date lines, in points.
const LINE_GAP: f32 = 2.0;

/// Paints the clock into `ui`'s available rectangle.
pub fn show(ui: &egui::Ui, data: &ClockData) {
    let rect = ui.max_rect();
    let painter = ui.painter();
    let time_color = ui.visuals().strong_text_color();
    let date_color = ui.visuals().weak_text_color();

    let time = painter.layout_no_wrap(
        data.time_text().to_owned(),
        FontId::monospace(TIME_FONT_SIZE),
        time_color,
    );
    let date = data.date_text().map(|text| {
        painter.layout_no_wrap(
            text.to_owned(),
            FontId::proportional(DATE_FONT_SIZE),
            date_color,
        )
    });

    let block_height = time.size().y + date.as_ref().map_or(0.0, |date| LINE_GAP + date.size().y);
    let center_x = rect.center().x;
    let mut y = rect.center().y - block_height / 2.0;

    let time_height = time.size().y;
    painter.galley(pos2(center_x - time.size().x / 2.0, y), time, time_color);
    y += time_height + LINE_GAP;

    if let Some(date) = date {
        painter.galley(pos2(center_x - date.size().x / 2.0, y), date, date_color);
    }
}
