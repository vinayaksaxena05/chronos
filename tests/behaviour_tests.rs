use chronos::settings::{
    DEFAULT_CLICK_THROUGH_HOTKEY, Hotkey, HotkeyKey, Settings, WINDOW_POSITION_LIMIT, parse,
    to_toml,
};

// --- Hotkeys ----------------------------------------------------------------

fn hotkey(text: &str) -> Hotkey {
    text.parse()
        .unwrap_or_else(|error| panic!("{text}: {error}"))
}

#[test]
fn hotkeys_parse_modifiers_and_key() {
    let h = hotkey("Ctrl+Alt+C");
    assert!(h.ctrl && h.alt && !h.shift && !h.win);
    assert_eq!(h.key, HotkeyKey::Letter('C'));
}

#[test]
fn hotkeys_are_case_and_space_insensitive_with_aliases() {
    assert_eq!(hotkey("control + shift + k"), hotkey("Ctrl+Shift+K"));
    assert_eq!(hotkey("super+alt+7"), hotkey("Win+Alt+7"));
}

#[test]
fn hotkeys_accept_digits_and_function_keys() {
    assert_eq!(hotkey("Ctrl+5").key, HotkeyKey::Digit(5));
    assert_eq!(hotkey("Alt+F9").key, HotkeyKey::Function(9));
    assert_eq!(hotkey("Win+F24").key, HotkeyKey::Function(24));
}

#[test]
fn hotkeys_display_in_canonical_form() {
    assert_eq!(hotkey("shift + ctrl + f12").to_string(), "Ctrl+Shift+F12");
    assert_eq!(hotkey("alt+win+x").to_string(), "Alt+Win+X");
}

#[test]
fn hotkeys_without_ctrl_alt_or_win_are_rejected() {
    // Would swallow ordinary typing.
    for text in ["C", "Shift+C", "F5"] {
        assert!(text.parse::<Hotkey>().is_err(), "{text} should be rejected");
    }
}

#[test]
fn malformed_hotkeys_are_rejected() {
    for text in [
        "",
        "Ctrl+",
        "Ctrl+Alt",
        "Ctrl+A+B",
        "Ctrl+F25",
        "Ctrl+F0",
        "Ctrl+Space",
        "Ctrl++C",
    ] {
        assert!(
            text.parse::<Hotkey>().is_err(),
            "{text:?} should be rejected"
        );
    }
}

// --- Behaviour settings -----------------------------------------------------

#[test]
fn behaviour_defaults_suit_a_desktop_widget() {
    let b = Settings::default().behaviour;
    assert!(b.always_on_top);
    assert!(b.borderless);
    assert!(
        !b.click_through,
        "a new user must always be able to reach the clock"
    );
    assert!(b.remember_position);
    assert!(!b.fixed_size);
    assert_eq!(b.click_through_hotkey, DEFAULT_CLICK_THROUGH_HOTKEY);
    assert!(DEFAULT_CLICK_THROUGH_HOTKEY.parse::<Hotkey>().is_ok());
}

#[test]
fn valid_hotkey_setting_is_normalised_silently() {
    let mut s = Settings::default();
    s.behaviour.click_through_hotkey = " alt + ctrl + k ".to_owned();
    assert!(s.validate().is_empty());
    assert_eq!(s.behaviour.click_through_hotkey, "Ctrl+Alt+K");
}

#[test]
fn empty_hotkey_setting_means_no_hotkey() {
    let mut s = Settings::default();
    s.behaviour.click_through_hotkey = "   ".to_owned();
    assert!(s.validate().is_empty());
    assert_eq!(s.behaviour.click_through_hotkey, "");
}

#[test]
fn invalid_hotkey_setting_falls_back_to_the_default() {
    let mut s = Settings::default();
    s.behaviour.click_through_hotkey = "Shift+Q".to_owned();
    let issues = s.validate();
    assert_eq!(issues.len(), 1);
    assert_eq!(
        s.behaviour.click_through_hotkey,
        DEFAULT_CLICK_THROUGH_HOTKEY
    );
}

#[test]
fn implausible_window_positions_are_forgotten() {
    let mut s = Settings::default();
    s.layout.window_x = Some(f32::NAN);
    s.layout.window_y = Some(WINDOW_POSITION_LIMIT * 2.0);
    assert_eq!(s.validate().len(), 2);
    assert_eq!((s.layout.window_x, s.layout.window_y), (None, None));
}

#[test]
fn negative_positions_on_a_left_monitor_are_kept() {
    let mut s = Settings::default();
    s.layout.window_x = Some(-1500.0);
    s.layout.window_y = Some(200.0);
    assert!(s.validate().is_empty());
    assert_eq!(s.layout.window_x, Some(-1500.0));
}

// --- Config file ------------------------------------------------------------

#[test]
fn behaviour_and_position_round_trip_through_the_config_file() {
    let mut s = Settings::default();
    s.behaviour.always_on_top = false;
    s.behaviour.click_through = true;
    s.behaviour.fixed_size = true;
    s.behaviour.click_through_hotkey = "Ctrl+Shift+F9".to_owned();
    s.layout.window_x = Some(-1200.5);
    s.layout.window_y = Some(40.0);

    let text = to_toml(&s).expect("serialize");
    assert!(text.contains("[behaviour]"), "{text}");
    assert!(text.contains("window_x = -1200.5"), "{text}");

    let (loaded, issues) = parse(&text).expect("parse");
    assert_eq!(loaded, s);
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn unset_position_is_left_out_of_the_file() {
    let text = to_toml(&Settings::default()).expect("serialize");
    assert!(!text.contains("window_x"), "{text}");
    assert!(!text.contains("window_y"), "{text}");
}

#[test]
fn phase_4_config_without_behaviour_still_loads() {
    // A file written before [behaviour] and window positions existed.
    let (settings, issues) =
        parse("config_version = 1\n\n[layout]\nwindow_width = 400.0\n").expect("parse");
    assert_eq!(settings.layout.window_width, 400.0);
    assert_eq!(settings.behaviour, Settings::default().behaviour);
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn bad_behaviour_values_fall_back_individually() {
    let (settings, issues) = parse(
        "[behaviour]\nalways_on_top = false\nborderless = \"yes\"\nclick_through_hotkey = \"Q\"\n",
    )
    .expect("parse");
    assert!(!settings.behaviour.always_on_top);
    assert!(settings.behaviour.borderless, "invalid value -> default");
    assert_eq!(
        settings.behaviour.click_through_hotkey,
        DEFAULT_CLICK_THROUGH_HOTKEY
    );
    assert_eq!(issues.len(), 2, "{issues:?}");
}
