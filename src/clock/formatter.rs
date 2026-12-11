//! Time and date formatting.
//!
//! Formatting is done by hand rather than with chrono's strftime so there is no
//! pattern parsing on every tick and no runtime format-string errors to handle.
//! Text is written into caller-owned `String`s so buffers are reused between
//! ticks instead of reallocated. Names are English only.

use std::fmt::Write as _;

use chrono::{Datelike, NaiveDate, NaiveTime, Timelike};

const WEEKDAY_NAMES: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// How the date line is laid out (the optional weekday prefix is separate).
///
/// In the config file each format is written as a pattern a person can read,
/// e.g. `date_format = "dd/mm/yyyy"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum DateFormat {
    /// `11 December 2026`
    #[default]
    #[serde(rename = "d month yyyy")]
    Long,
    /// `11/12/2026`
    #[serde(rename = "dd/mm/yyyy")]
    DayMonthYearSlash,
    /// `11-12-2026`
    #[serde(rename = "dd-mm-yyyy")]
    DayMonthYearDash,
    /// `2026-12-11`
    #[serde(rename = "yyyy-mm-dd")]
    Iso,
}

impl DateFormat {
    /// All formats, in the order a settings UI should list them.
    pub const ALL: [DateFormat; 4] = [
        DateFormat::Long,
        DateFormat::DayMonthYearSlash,
        DateFormat::DayMonthYearDash,
        DateFormat::Iso,
    ];
}

/// The clock's formatting preferences. Small and `Copy`, so it can be compared
/// cheaply to detect when previously formatted text is stale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatOptions {
    pub use_24_hour: bool,
    pub show_seconds: bool,
    pub show_date: bool,
    /// Prefix the date with the weekday, e.g. `Friday, 11 December 2026`.
    pub show_weekday: bool,
    pub date_format: DateFormat,
}

impl Default for FormatOptions {
    /// `01:24:35` over `Friday, 11 December 2026`.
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

/// Writes `time` into `buf`, replacing its contents.
///
/// 24-hour: `13:05:09` / `13:05`. 12-hour: `1:05:09 PM` / `1:05 PM`, with
/// midnight as `12:00 AM` and noon as `12:00 PM`.
pub fn write_time(buf: &mut String, time: NaiveTime, options: &FormatOptions) {
    buf.clear();
    let (minute, second) = (time.minute(), time.second());

    if options.use_24_hour {
        push(buf, format_args!("{:02}:{minute:02}", time.hour()));
    } else {
        let (_, hour12) = time.hour12();
        push(buf, format_args!("{hour12}:{minute:02}"));
    }

    if options.show_seconds {
        push(buf, format_args!(":{second:02}"));
    }

    if !options.use_24_hour {
        let (is_pm, _) = time.hour12();
        buf.push_str(if is_pm { " PM" } else { " AM" });
    }
}

/// Writes `date` into `buf`, replacing its contents. Ignores `show_date`;
/// deciding whether to show the date at all is the engine's job.
pub fn write_date(buf: &mut String, date: NaiveDate, options: &FormatOptions) {
    buf.clear();
    let (day, month, year) = (date.day(), date.month(), date.year());

    if options.show_weekday {
        let weekday = WEEKDAY_NAMES[date.weekday().num_days_from_monday() as usize];
        push(buf, format_args!("{weekday}, "));
    }

    match options.date_format {
        DateFormat::Long => {
            let month_name = MONTH_NAMES[date.month0() as usize];
            push(buf, format_args!("{day} {month_name} {year}"));
        }
        DateFormat::DayMonthYearSlash => push(buf, format_args!("{day:02}/{month:02}/{year}")),
        DateFormat::DayMonthYearDash => push(buf, format_args!("{day:02}-{month:02}-{year}")),
        DateFormat::Iso => push(buf, format_args!("{year:04}-{month:02}-{day:02}")),
    }
}

/// Appends formatted text to `buf`.
fn push(buf: &mut String, args: std::fmt::Arguments<'_>) {
    // `String`'s `fmt::Write` implementation never returns an error, and the
    // arguments above are plain integers and string slices, so this cannot fail.
    let _ = buf.write_fmt(args);
}
