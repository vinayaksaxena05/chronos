use std::time::Duration;

use chrono::{NaiveDateTime, Timelike};

use super::{ClockData, FormatOptions, formatter};

/// Extra delay added to every scheduled update so the repaint lands just
/// *after* the second/minute boundary rather than a hair before it, which
/// would show the old value and need a second wake-up. 20 ms is longer than
/// the default 15.6 ms Windows timer resolution and too short to notice.
pub const TICK_SLACK: Duration = Duration::from_millis(20);

const NANOS_PER_SECOND: u64 = 1_000_000_000;

/// Reads the current local wall-clock time from the system clock.
///
/// The system clock is the source of truth: it is read fresh on each update,
/// so sleep/resume, time-zone changes and manual adjustments are reflected
/// immediately.
pub fn local_now() -> NaiveDateTime {
    chrono::Local::now().naive_local()
}

/// Turns wall-clock time into display text and decides when to update next.
///
/// The engine is stateless apart from its options; the formatted output lives
/// in `ClockData`, owned by the application state. It works on local
/// `NaiveDateTime` values passed in by the caller, which keeps it deterministic
/// and testable (see `local_now` for the real clock).
#[derive(Debug, Clone, Default)]
pub struct ClockEngine {
    options: FormatOptions,
}

impl ClockEngine {
    pub fn new(options: FormatOptions) -> Self {
        Self { options }
    }

    pub fn options(&self) -> &FormatOptions {
        &self.options
    }

    /// Replaces the formatting options. The next `update` reformats
    /// everything, because `ClockData` records which options it was built with.
    pub fn set_options(&mut self, options: FormatOptions) {
        self.options = options;
    }

    /// Brings `data` up to date for `now`. Only reformats what changed: the
    /// time when the displayed second (or minute) changes, the date when the
    /// calendar day changes, and both when the options change.
    ///
    /// Returns whether any displayed text changed.
    pub fn update(&self, now: NaiveDateTime, data: &mut ClockData) -> bool {
        let options_changed = data.formatted_with != Some(self.options);
        let mut changed = false;

        let time_key = self.display_key(now);
        if options_changed || data.shown_time != Some(time_key) {
            formatter::write_time(&mut data.time_text, now.time(), &self.options);
            data.shown_time = Some(time_key);
            changed = true;
        }

        let date = now.date();
        if !self.options.show_date {
            if data.shown_date.is_some() || !data.date_text.is_empty() {
                data.date_text.clear();
                data.shown_date = None;
                changed = true;
            }
        } else if options_changed || data.shown_date != Some(date) {
            formatter::write_date(&mut data.date_text, date, &self.options);
            data.shown_date = Some(date);
            changed = true;
        }

        data.formatted_with = Some(self.options);
        changed
    }

    /// How long until the displayed text next changes: the next whole second
    /// when seconds are shown, otherwise the next whole minute (which also
    /// covers midnight rollover). Includes `TICK_SLACK`.
    ///
    /// This is a relative delay recomputed from the wall clock at every
    /// update, so a clock adjustment or resume from sleep is corrected at the
    /// next tick rather than accumulating drift.
    pub fn next_update_in(&self, now: NaiveDateTime) -> Duration {
        // `nanosecond()` exceeds 999_999_999 only during a leap second.
        let nanos_into_second = u64::from(now.nanosecond()).min(NANOS_PER_SECOND - 1);
        let until_next_second = Duration::from_nanos(NANOS_PER_SECOND - nanos_into_second);

        let until_change = if self.options.show_seconds {
            until_next_second
        } else {
            let whole_seconds_left = u64::from(59 - now.second().min(59));
            until_next_second + Duration::from_secs(whole_seconds_left)
        };

        until_change + TICK_SLACK
    }

    /// The displayed instant at display resolution, used to detect when the
    /// time text needs reformatting.
    fn display_key(&self, now: NaiveDateTime) -> (chrono::NaiveDate, u32) {
        let seconds = if self.options.show_seconds {
            now.second()
        } else {
            0
        };
        let seconds_of_day = now.hour() * 3600 + now.minute() * 60 + seconds;
        (now.date(), seconds_of_day)
    }
}
