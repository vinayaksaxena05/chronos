use chronos::clock::{DateFormat, FormatOptions};
use chronos::settings::{
    DEFAULT_FONT, HorizontalAlign, Rgb, Settings, TIME_SIZE_RANGE, VerticalAlign,
};

#[test]
fn defaults_match_the_work_order() {
    let s = Settings::default();

    assert!(s.clock.use_24_hour);
    assert!(s.clock.show_seconds);
    assert!(s.clock.show_date);
    assert!(s.clock.show_weekday);
    assert_eq!(s.clock.date_format, DateFormat::Long);

    assert_eq!(s.typography.time_font, "Arial");
    assert_eq!(s.typography.date_font, "Arial");
    assert_eq!(s.typography.time_size, 64.0);
    assert_eq!(s.typography.date_size, 18.0);
    assert_eq!(s.typography.time_weight, 400);

    assert_eq!(s.appearance.time_color.to_string(), "#FFFFFF");
    assert_eq!(s.appearance.date_color.to_string(), "#AAAAAA");
    assert_eq!(s.appearance.background_color.to_string(), "#10151F");
    assert_eq!(s.appearance.window_opacity, 0.90);
    assert_eq!(s.appearance.time_opacity, 1.0);
    assert_eq!(s.appearance.date_opacity, 0.75);

    assert_eq!(s.layout.horizontal_align, HorizontalAlign::Center);
    assert_eq!(s.layout.vertical_align, VerticalAlign::Center);
    assert_eq!(s.layout.window_width, 320.0);
    assert_eq!(s.layout.window_height, 110.0);
}

#[test]
fn clock_settings_map_to_engine_options() {
    let s = Settings::default();
    assert_eq!(s.clock.format_options(), FormatOptions::default());
}

#[test]
fn default_settings_are_already_valid() {
    let mut s = Settings::default();
    assert!(s.validate().is_empty());
    assert_eq!(s, Settings::default());
}

#[test]
fn colours_parse_from_hex_with_or_without_hash() {
    assert_eq!(Rgb::from_hex("#10151F"), Ok(Rgb::new(0x10, 0x15, 0x1F)));
    assert_eq!(Rgb::from_hex("aabbcc"), Ok(Rgb::new(0xAA, 0xBB, 0xCC)));
    assert_eq!(Rgb::from_hex("  #FFFFFF "), Ok(Rgb::new(255, 255, 255)));
}

#[test]
fn colours_format_as_uppercase_hex() {
    assert_eq!(Rgb::new(0x0a, 0xbc, 0xde).to_string(), "#0ABCDE");
}

#[test]
fn colours_round_trip_through_hex() {
    let colour = Rgb::new(1, 128, 254);
    assert_eq!(colour.to_string().parse::<Rgb>(), Ok(colour));
}

#[test]
fn malformed_colours_are_rejected() {
    for bad in ["", "#", "#FFF", "#FFFFFFF", "#GGGGGG", "red", "#12 456"] {
        assert!(Rgb::from_hex(bad).is_err(), "{bad:?} should not parse");
    }
}

#[test]
fn out_of_range_numbers_are_clamped() {
    let mut s = Settings::default();
    s.typography.time_size = 10_000.0;
    s.typography.date_size = 1.0;
    s.appearance.window_opacity = 1.5;
    s.appearance.date_opacity = -0.2;
    s.layout.scale = 100.0;
    s.layout.window_width = 10.0;

    let issues = s.validate();

    assert_eq!(s.typography.time_size, *TIME_SIZE_RANGE.end());
    assert_eq!(s.typography.date_size, 6.0);
    assert_eq!(s.appearance.window_opacity, 1.0);
    assert_eq!(s.appearance.date_opacity, 0.0);
    assert_eq!(s.layout.scale, 4.0);
    assert_eq!(s.layout.window_width, 160.0);
    assert_eq!(issues.len(), 6);
}

#[test]
fn non_finite_numbers_fall_back_to_defaults() {
    let mut s = Settings::default();
    s.typography.time_size = f32::NAN;
    s.appearance.time_opacity = f32::INFINITY;

    let issues = s.validate();

    assert_eq!(s.typography.time_size, 64.0);
    assert_eq!(s.appearance.time_opacity, 1.0);
    assert_eq!(issues.len(), 2);
}

#[test]
fn font_weights_are_clamped_to_100_through_900() {
    let mut s = Settings::default();
    s.typography.time_weight = 0;
    s.typography.date_weight = 1000;
    s.validate();
    assert_eq!(s.typography.time_weight, 100);
    assert_eq!(s.typography.date_weight, 900);
}

#[test]
fn unusable_font_names_fall_back_to_the_default_font() {
    let mut s = Settings::default();
    s.typography.time_font = "   ".to_owned();
    s.typography.date_font = "x".repeat(500);

    let issues = s.validate();

    assert_eq!(s.typography.time_font, DEFAULT_FONT);
    assert_eq!(s.typography.date_font, DEFAULT_FONT);
    assert_eq!(issues.len(), 2);
}

#[test]
fn font_names_are_trimmed_silently() {
    let mut s = Settings::default();
    s.typography.time_font = "  Segoe UI ".to_owned();
    assert!(s.validate().is_empty());
    assert_eq!(s.typography.time_font, "Segoe UI");
}

#[test]
fn validation_issues_name_the_field() {
    let mut s = Settings::default();
    s.layout.window_height = 1.0;
    let issues = s.validate();
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].field, "layout.window_height");
    assert!(issues[0].to_string().starts_with("layout.window_height: "));
}
