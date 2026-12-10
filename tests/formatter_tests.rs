use chrono::{NaiveDate, NaiveTime};
use chronos::clock::{DateFormat, FormatOptions, write_date, write_time};

fn time(h: u32, m: u32, s: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, m, s).expect("valid test time")
}

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).expect("valid test date")
}

fn format_time(t: NaiveTime, use_24_hour: bool, show_seconds: bool) -> String {
    let options = FormatOptions {
        use_24_hour,
        show_seconds,
        ..FormatOptions::default()
    };
    let mut buf = String::new();
    write_time(&mut buf, t, &options);
    buf
}

fn format_date(d: NaiveDate, date_format: DateFormat, show_weekday: bool) -> String {
    let options = FormatOptions {
        date_format,
        show_weekday,
        ..FormatOptions::default()
    };
    let mut buf = String::new();
    write_date(&mut buf, d, &options);
    buf
}

#[test]
fn default_options_match_the_specified_display() {
    let options = FormatOptions::default();
    let mut t = String::new();
    let mut d = String::new();
    write_time(&mut t, time(1, 24, 35), &options);
    write_date(&mut d, date(2026, 12, 11), &options);
    assert_eq!(t, "01:24:35");
    assert_eq!(d, "Friday, 11 December 2026");
}

#[test]
fn twenty_four_hour_is_zero_padded() {
    assert_eq!(format_time(time(0, 0, 0), true, true), "00:00:00");
    assert_eq!(format_time(time(9, 5, 7), true, true), "09:05:07");
    assert_eq!(format_time(time(23, 59, 59), true, true), "23:59:59");
}

#[test]
fn twenty_four_hour_without_seconds() {
    assert_eq!(format_time(time(13, 5, 59), true, false), "13:05");
}

#[test]
fn twelve_hour_handles_midnight_noon_and_afternoon() {
    assert_eq!(format_time(time(0, 0, 0), false, true), "12:00:00 AM");
    assert_eq!(format_time(time(0, 30, 15), false, true), "12:30:15 AM");
    assert_eq!(format_time(time(1, 24, 35), false, true), "1:24:35 AM");
    assert_eq!(format_time(time(12, 0, 0), false, true), "12:00:00 PM");
    assert_eq!(format_time(time(13, 5, 9), false, true), "1:05:09 PM");
    assert_eq!(format_time(time(23, 59, 59), false, true), "11:59:59 PM");
}

#[test]
fn twelve_hour_without_seconds() {
    assert_eq!(format_time(time(18, 45, 30), false, false), "6:45 PM");
}

#[test]
fn every_date_format_with_and_without_weekday() {
    let d = date(2026, 12, 11);
    let cases = [
        (DateFormat::Long, "11 December 2026"),
        (DateFormat::DayMonthYearSlash, "11/12/2026"),
        (DateFormat::DayMonthYearDash, "11-12-2026"),
        (DateFormat::Iso, "2026-12-11"),
    ];
    for (format, expected) in cases {
        assert_eq!(format_date(d, format, false), expected, "{format:?}");
        assert_eq!(
            format_date(d, format, true),
            format!("Friday, {expected}"),
            "{format:?} with weekday"
        );
    }
}

#[test]
fn date_format_list_covers_every_variant() {
    assert_eq!(DateFormat::ALL.len(), 4);
}

#[test]
fn single_digit_days_and_months() {
    let d = date(2027, 3, 1);
    assert_eq!(
        format_date(d, DateFormat::Long, true),
        "Monday, 1 March 2027"
    );
    assert_eq!(
        format_date(d, DateFormat::DayMonthYearSlash, false),
        "01/03/2027"
    );
    assert_eq!(format_date(d, DateFormat::Iso, false), "2027-03-01");
}

#[test]
fn leap_day_is_formatted() {
    let d = date(2028, 2, 29);
    assert_eq!(
        format_date(d, DateFormat::Long, true),
        "Tuesday, 29 February 2028"
    );
    assert_eq!(format_date(d, DateFormat::Iso, false), "2028-02-29");
}

#[test]
fn buffers_are_overwritten_not_appended() {
    let options = FormatOptions::default();
    let mut buf = String::from("stale text that is longer than a time");
    write_time(&mut buf, time(12, 0, 0), &options);
    assert_eq!(buf, "12:00:00");
    write_date(&mut buf, date(2026, 1, 1), &options);
    assert_eq!(buf, "Thursday, 1 January 2026");
}
