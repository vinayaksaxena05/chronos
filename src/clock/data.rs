use chrono::NaiveDate;

use super::FormatOptions;

/// Display-ready clock text, produced by `ClockEngine` and read by the renderer.
///
/// Besides the text, it remembers what it was formatted from, so the engine can
/// skip work when nothing visible has changed. The `String` buffers are reused
/// from tick to tick, so steady-state updates do not allocate.
#[derive(Debug, Default, Clone)]
pub struct ClockData {
    pub(super) time_text: String,
    pub(super) date_text: String,
    /// The displayed instant at display resolution: date plus seconds of the
    /// day, truncated to the minute when seconds are hidden.
    pub(super) shown_time: Option<(NaiveDate, u32)>,
    pub(super) shown_date: Option<NaiveDate>,
    pub(super) formatted_with: Option<FormatOptions>,
}

impl ClockData {
    /// The formatted time, e.g. `01:24:35`. Empty before the first update.
    pub fn time_text(&self) -> &str {
        &self.time_text
    }

    /// The formatted date, or `None` when the date is hidden (or before the
    /// first update).
    pub fn date_text(&self) -> Option<&str> {
        (!self.date_text.is_empty()).then_some(self.date_text.as_str())
    }
}
