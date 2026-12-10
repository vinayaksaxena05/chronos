use std::time::Duration;

use chrono::{NaiveDate, NaiveDateTime};
use chronos::clock::{ClockData, ClockEngine, DateFormat, FormatOptions, TICK_SLACK};

fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32, ms: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(y, mo, d)
        .and_then(|date| date.and_hms_milli_opt(h, mi, s, ms))
        .expect("valid test datetime")
}

fn engine_without_seconds() -> ClockEngine {
    ClockEngine::new(FormatOptions {
        show_seconds: false,
        ..FormatOptions::default()
    })
}

#[test]
fn clock_data_is_empty_before_first_update() {
    let data = ClockData::default();
    assert_eq!(data.time_text(), "");
    assert_eq!(data.date_text(), None);
}

#[test]
fn first_update_fills_time_and_date() {
    let engine = ClockEngine::default();
    let mut data = ClockData::default();
    assert!(engine.update(at(2026, 12, 11, 1, 24, 35, 0), &mut data));
    assert_eq!(data.time_text(), "01:24:35");
    assert_eq!(data.date_text(), Some("Friday, 11 December 2026"));
}

#[test]
fn update_within_the_same_second_changes_nothing() {
    let engine = ClockEngine::default();
    let mut data = ClockData::default();
    engine.update(at(2026, 12, 11, 1, 24, 35, 100), &mut data);
    assert!(!engine.update(at(2026, 12, 11, 1, 24, 35, 900), &mut data));
    assert_eq!(data.time_text(), "01:24:35");
}

#[test]
fn update_in_the_next_second_changes_the_time() {
    let engine = ClockEngine::default();
    let mut data = ClockData::default();
    engine.update(at(2026, 12, 11, 1, 24, 35, 900), &mut data);
    assert!(engine.update(at(2026, 12, 11, 1, 24, 36, 10), &mut data));
    assert_eq!(data.time_text(), "01:24:36");
}

#[test]
fn without_seconds_only_minute_changes_count() {
    let engine = engine_without_seconds();
    let mut data = ClockData::default();
    engine.update(at(2026, 12, 11, 12, 0, 5, 0), &mut data);
    assert_eq!(data.time_text(), "12:00");
    assert!(!engine.update(at(2026, 12, 11, 12, 0, 59, 999), &mut data));
    assert!(engine.update(at(2026, 12, 11, 12, 1, 0, 0), &mut data));
    assert_eq!(data.time_text(), "12:01");
}

#[test]
fn midnight_rollover_updates_the_date() {
    let engine = ClockEngine::default();
    let mut data = ClockData::default();
    engine.update(at(2026, 12, 31, 23, 59, 59, 0), &mut data);
    assert_eq!(data.date_text(), Some("Thursday, 31 December 2026"));

    engine.update(at(2027, 1, 1, 0, 0, 0, 20), &mut data);
    assert_eq!(data.time_text(), "00:00:00");
    assert_eq!(data.date_text(), Some("Friday, 1 January 2027"));
}

#[test]
fn leap_year_rolls_over_into_february_29() {
    let engine = ClockEngine::default();
    let mut data = ClockData::default();
    engine.update(at(2028, 2, 28, 23, 59, 59, 0), &mut data);
    engine.update(at(2028, 2, 29, 0, 0, 0, 0), &mut data);
    assert_eq!(data.date_text(), Some("Tuesday, 29 February 2028"));
}

#[test]
fn non_leap_year_rolls_over_into_march() {
    let engine = ClockEngine::default();
    let mut data = ClockData::default();
    engine.update(at(2027, 2, 28, 23, 59, 59, 0), &mut data);
    engine.update(at(2027, 3, 1, 0, 0, 0, 0), &mut data);
    assert_eq!(data.date_text(), Some("Monday, 1 March 2027"));
}

#[test]
fn same_time_on_a_different_day_still_updates() {
    // e.g. the machine slept for exactly 24 hours.
    let engine = ClockEngine::default();
    let mut data = ClockData::default();
    engine.update(at(2026, 12, 11, 8, 0, 0, 0), &mut data);
    assert!(engine.update(at(2026, 12, 12, 8, 0, 0, 0), &mut data));
    assert_eq!(data.date_text(), Some("Saturday, 12 December 2026"));
}

#[test]
fn clock_moving_backwards_is_shown_immediately() {
    let engine = ClockEngine::default();
    let mut data = ClockData::default();
    engine.update(at(2026, 12, 11, 10, 0, 0, 0), &mut data);
    assert!(engine.update(at(2026, 12, 11, 9, 0, 0, 0), &mut data));
    assert_eq!(data.time_text(), "09:00:00");
}

#[test]
fn hiding_the_date_clears_it() {
    let mut engine = ClockEngine::default();
    let mut data = ClockData::default();
    let now = at(2026, 12, 11, 1, 24, 35, 0);
    engine.update(now, &mut data);

    engine.set_options(FormatOptions {
        show_date: false,
        ..FormatOptions::default()
    });
    assert!(engine.update(now, &mut data));
    assert_eq!(data.date_text(), None);
    assert_eq!(data.time_text(), "01:24:35");
}

#[test]
fn changing_options_reformats_within_the_same_second() {
    let mut engine = ClockEngine::default();
    let mut data = ClockData::default();
    let now = at(2026, 12, 11, 13, 5, 9, 0);
    engine.update(now, &mut data);

    engine.set_options(FormatOptions {
        use_24_hour: false,
        date_format: DateFormat::Iso,
        show_weekday: false,
        ..FormatOptions::default()
    });
    assert!(engine.update(now, &mut data));
    assert_eq!(data.time_text(), "1:05:09 PM");
    assert_eq!(data.date_text(), Some("2026-12-11"));
}

#[test]
fn next_update_with_seconds_is_the_next_whole_second() {
    let engine = ClockEngine::default();
    assert_eq!(
        engine.next_update_in(at(2026, 12, 11, 1, 24, 35, 250)),
        Duration::from_millis(750) + TICK_SLACK
    );
    assert_eq!(
        engine.next_update_in(at(2026, 12, 11, 1, 24, 35, 0)),
        Duration::from_secs(1) + TICK_SLACK
    );
}

#[test]
fn next_update_without_seconds_is_the_next_whole_minute() {
    let engine = engine_without_seconds();
    assert_eq!(
        engine.next_update_in(at(2026, 12, 11, 12, 0, 30, 250)),
        Duration::from_millis(29_750) + TICK_SLACK
    );
    assert_eq!(
        engine.next_update_in(at(2026, 12, 11, 23, 59, 59, 999)),
        Duration::from_millis(1) + TICK_SLACK
    );
}

#[test]
fn next_update_is_never_longer_than_one_display_unit() {
    let with_seconds = ClockEngine::default();
    let without_seconds = engine_without_seconds();
    for ms in [0, 1, 500, 999] {
        let now = at(2026, 12, 11, 12, 0, 0, ms);
        assert!(with_seconds.next_update_in(now) <= Duration::from_secs(1) + TICK_SLACK);
        assert!(without_seconds.next_update_in(now) <= Duration::from_secs(60) + TICK_SLACK);
    }
}

#[test]
fn leap_second_does_not_underflow_the_schedule() {
    // chrono represents a leap second as nanosecond >= 1_000_000_000.
    let leap = NaiveDate::from_ymd_opt(2016, 12, 31)
        .and_then(|d| d.and_hms_milli_opt(23, 59, 59, 1_500))
        .expect("valid leap second");
    let engine = ClockEngine::default();
    let delay = engine.next_update_in(leap);
    assert!(delay > Duration::ZERO && delay <= Duration::from_secs(1) + TICK_SLACK);
}
