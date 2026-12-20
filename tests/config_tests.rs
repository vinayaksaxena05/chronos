use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chronos::clock::DateFormat;
use chronos::settings::{
    CONFIG_VERSION, ConfigSource, ConfigStore, HorizontalAlign, Rgb, Settings, VerticalAlign, load,
    parse, save, to_toml,
};
use chronos::utils::paths;

/// A fresh, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("chronos-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn config(&self) -> PathBuf {
        self.0.join("Chronos").join("config.toml")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn parse_ok(text: &str) -> (Settings, Vec<String>) {
    parse(text).expect("valid TOML")
}

fn customised() -> Settings {
    let mut s = Settings::default();
    s.clock.use_24_hour = false;
    s.clock.show_seconds = false;
    s.clock.date_format = DateFormat::DayMonthYearSlash;
    s.typography.time_font = "Segoe UI Variable Display".to_owned();
    s.typography.time_size = 72.5;
    s.typography.time_weight = 700;
    s.appearance.time_color = Rgb::new(0x12, 0xAB, 0xEF);
    s.appearance.window_opacity = 0.35;
    s.layout.horizontal_align = HorizontalAlign::Left;
    s.layout.vertical_align = VerticalAlign::Bottom;
    s.layout.window_width = 480.0;
    s
}

// --- Format ---------------------------------------------------------------

#[test]
fn default_settings_round_trip_without_issues() {
    let text = to_toml(&Settings::default()).expect("serialize");
    let (settings, issues) = parse_ok(&text);
    assert_eq!(settings, Settings::default());
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn customised_settings_round_trip() {
    let text = to_toml(&customised()).expect("serialize");
    let (settings, issues) = parse_ok(&text);
    assert_eq!(settings, customised());
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn file_is_readable_by_people() {
    let text = to_toml(&Settings::default()).expect("serialize");
    assert!(text.starts_with("# Chronos settings."));
    for expected in [
        &format!("config_version = {CONFIG_VERSION}") as &str,
        "[clock]",
        "[typography]",
        "[appearance]",
        "[layout]",
        "date_format = \"d month yyyy\"",
        "time_font = \"Arial\"",
        "time_color = \"#FFFFFF\"",
        "window_opacity = 0.9",
        "date_opacity = 0.75",
        "media_opacity = 0.9",
        "horizontal_align = \"center\"",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
    assert!(!text.contains("0.899999"), "f32 noise in:\n{text}");
}

#[test]
fn every_date_format_has_a_readable_name() {
    for (name, format) in [
        ("d month yyyy", DateFormat::Long),
        ("dd/mm/yyyy", DateFormat::DayMonthYearSlash),
        ("dd-mm-yyyy", DateFormat::DayMonthYearDash),
        ("yyyy-mm-dd", DateFormat::Iso),
    ] {
        let (settings, issues) = parse_ok(&format!("[clock]\ndate_format = \"{name}\"\n"));
        assert_eq!(settings.clock.date_format, format);
        assert!(issues.is_empty(), "{issues:?}");
    }
}

// --- Partial and invalid files --------------------------------------------

#[test]
fn empty_file_gives_defaults() {
    let (settings, issues) = parse_ok("");
    assert_eq!(settings, Settings::default());
    assert!(issues.is_empty());
}

#[test]
fn missing_values_keep_their_defaults() {
    let (settings, issues) =
        parse_ok("[clock]\nshow_seconds = false\n\n[appearance]\nbackground_color = \"#000000\"\n");
    assert!(!settings.clock.show_seconds);
    assert_eq!(settings.appearance.background_color, Rgb::new(0, 0, 0));
    assert!(settings.clock.use_24_hour, "untouched value keeps default");
    assert_eq!(settings.typography, Settings::default().typography);
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn one_invalid_value_does_not_discard_the_others() {
    let (settings, issues) = parse_ok(
        "[clock]\nshow_seconds = false\n\n\
         [typography]\ntime_size = \"big\"\ntime_font = \"Consolas\"\n\n\
         [appearance]\ntime_color = \"#ZZZZZZ\"\n",
    );
    let defaults = Settings::default();

    assert!(!settings.clock.show_seconds);
    assert_eq!(settings.typography.time_font, "Consolas");
    assert_eq!(settings.typography.time_size, defaults.typography.time_size);
    assert_eq!(
        settings.appearance.time_color,
        defaults.appearance.time_color
    );

    assert_eq!(issues.len(), 2, "{issues:?}");
    assert!(issues.iter().any(|i| i.starts_with("typography.time_size")));
    assert!(
        issues
            .iter()
            .any(|i| i.starts_with("appearance.time_color"))
    );
}

#[test]
fn issues_avoid_rust_type_names() {
    let (_, issues) = parse_ok(
        "[typography]\ntime_size = \"big\"\ntime_weight = \"bold\"\n\n[clock]\nshow_date = \"yes\"\n",
    );
    assert_eq!(issues.len(), 3, "{issues:?}");
    let all = issues.join("\n");
    assert!(all.contains("expected a number"), "{all}");
    assert!(all.contains("expected a whole number"), "{all}");
    assert!(all.contains("expected true or false"), "{all}");
    for jargon in ["f32", "u16"] {
        assert!(!all.contains(jargon), "{all}");
    }
}

#[test]
fn whole_numbers_are_accepted_for_decimal_settings() {
    let (settings, issues) = parse_ok("[typography]\ntime_size = 72\n");
    assert_eq!(settings.typography.time_size, 72.0);
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn unknown_enum_values_fall_back_to_the_default() {
    let (settings, issues) = parse_ok("[layout]\nhorizontal_align = \"middle\"\n");
    assert_eq!(settings.layout.horizontal_align, HorizontalAlign::Center);
    assert_eq!(issues.len(), 1, "{issues:?}");
}

#[test]
fn unknown_settings_and_sections_are_reported() {
    let (settings, issues) = parse_ok("[clock]\nblink = true\n\n[sound]\nchime = true\n");
    assert_eq!(settings, Settings::default());
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert!(issues.iter().any(|i| i.contains("clock.blink")));
    assert!(issues.iter().any(|i| i.contains("[sound]")));
}

#[test]
fn a_section_that_is_not_a_table_is_reported() {
    let (settings, issues) = parse_ok("clock = 5\n");
    assert_eq!(settings, Settings::default());
    assert_eq!(issues.len(), 1, "{issues:?}");
}

#[test]
fn out_of_range_values_are_clamped_and_reported() {
    let (settings, issues) =
        parse_ok("[appearance]\nwindow_opacity = 3.0\n\n[typography]\ntime_weight = 1200\n");
    assert_eq!(settings.appearance.window_opacity, 1.0);
    assert_eq!(settings.typography.time_weight, 900);
    assert_eq!(issues.len(), 2, "{issues:?}");
}

#[test]
fn text_that_is_not_toml_is_an_error() {
    assert!(parse("[clock\nshow_seconds = ").is_err());
    assert!(parse("this is not toml").is_err());
}

// --- Versions ---------------------------------------------------------------

#[test]
fn current_version_and_unversioned_files_load_silently() {
    assert!(
        parse_ok(&format!("config_version = {CONFIG_VERSION}\n"))
            .1
            .is_empty()
    );
    assert!(parse_ok("[clock]\nshow_date = true\n").1.is_empty());
}

#[test]
fn newer_version_is_read_and_reported() {
    let (settings, issues) = parse_ok("config_version = 99\n\n[clock]\nshow_seconds = false\n");
    assert!(!settings.clock.show_seconds, "known values still apply");
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].contains("newer"));
}

#[test]
fn invalid_version_is_reported() {
    assert_eq!(parse_ok("config_version = \"one\"\n").1.len(), 1);
    assert_eq!(parse_ok("config_version = 0\n").1.len(), 1);
}

// --- Files ------------------------------------------------------------------

#[test]
fn missing_file_gives_defaults_and_creates_nothing() {
    let dir = TempDir::new("missing");
    let report = load(&dir.config());
    assert_eq!(report.source, ConfigSource::Missing);
    assert_eq!(report.settings, Settings::default());
    assert!(!dir.config().exists());
}

#[test]
fn save_creates_the_folder_and_loads_back() {
    let dir = TempDir::new("save");
    save(&dir.config(), &customised()).expect("save");

    let report = load(&dir.config());
    assert_eq!(report.source, ConfigSource::File);
    assert_eq!(report.settings, customised());
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    assert!(
        !dir.config().with_extension("toml.tmp").exists(),
        "temporary file left behind"
    );
}

#[test]
fn saving_replaces_the_previous_file() {
    let dir = TempDir::new("replace");
    save(&dir.config(), &customised()).expect("first save");
    save(&dir.config(), &Settings::default()).expect("second save");
    assert_eq!(load(&dir.config()).settings, Settings::default());
}

#[test]
fn malformed_file_is_set_aside_not_lost() {
    let dir = TempDir::new("malformed");
    let path = dir.config();
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    let broken = "[clock\nshow_seconds = maybe\n";
    fs::write(&path, broken).expect("write");

    let report = load(&path);

    assert_eq!(report.settings, Settings::default());
    let ConfigSource::Unusable { backup, .. } = report.source else {
        panic!("expected Unusable, got {:?}", report.source);
    };
    let backup = backup.expect("backup path");
    assert!(!path.exists(), "broken file should be renamed");
    assert_eq!(fs::read_to_string(backup).expect("read backup"), broken);
}

// --- Debounced saving -------------------------------------------------------

#[test]
fn store_saves_once_after_the_last_change() {
    let dir = TempDir::new("debounce");
    let delay = Duration::from_secs(1);
    let mut store = ConfigStore::new(Some(dir.config()), delay);
    let settings = customised();
    let t0 = Instant::now();

    assert_eq!(store.time_until_save(t0), None, "nothing pending yet");

    store.mark_changed(t0);
    assert_eq!(store.time_until_save(t0), Some(delay));
    assert!(!store.save_if_due(&settings, t0 + Duration::from_millis(500)));

    // A second edit restarts the delay.
    store.mark_changed(t0 + Duration::from_millis(500));
    assert!(!store.save_if_due(&settings, t0 + Duration::from_millis(1200)));
    assert!(!dir.config().exists());

    assert!(store.save_if_due(&settings, t0 + Duration::from_millis(1500)));
    assert!(!store.is_pending());
    assert_eq!(load(&dir.config()).settings, settings);
    assert_eq!(store.last_error(), None);
}

#[test]
fn flush_saves_only_pending_changes() {
    let dir = TempDir::new("flush");
    let mut store = ConfigStore::new(Some(dir.config()), Duration::from_secs(60));

    store.flush(&Settings::default());
    assert!(!dir.config().exists(), "nothing was pending");

    store.mark_changed(Instant::now());
    store.flush(&customised());
    assert_eq!(load(&dir.config()).settings, customised());
}

#[test]
fn store_without_a_path_keeps_settings_in_memory_only() {
    let mut store = ConfigStore::new(None, Duration::ZERO);
    store.mark_changed(Instant::now());
    assert!(!store.save_now(&Settings::default()));
    assert!(!store.is_pending());
    assert_eq!(store.last_error(), None);
}

#[test]
fn save_failure_is_reported_and_not_retried_every_frame() {
    let dir = TempDir::new("failure");
    // A file where the config folder should be makes the save fail.
    let blocker = dir.0.join("Chronos");
    fs::write(&blocker, "not a folder").expect("write blocker");

    let mut store = ConfigStore::new(Some(dir.config()), Duration::ZERO);
    store.mark_changed(Instant::now());
    assert!(store.save_if_due(&Settings::default(), Instant::now()));

    assert!(store.last_error().is_some());
    assert!(!store.is_pending(), "a failed save waits for the next edit");
}

// --- Location ---------------------------------------------------------------

#[test]
fn default_location_is_chronos_config_toml() {
    if std::env::var_os(paths::CONFIG_PATH_ENV).is_some() {
        return; // Overridden on this machine; nothing to check.
    }
    let path = paths::config_file().expect("an application data folder");
    assert!(path.ends_with("Chronos/config.toml"), "{}", path.display());
}

#[test]
fn desktop_placement_round_trips_including_the_monitor() {
    let mut s = Settings::default();
    s.desktop.dock_position = chronos::settings::DockPosition::Custom;
    s.desktop.monitor = Some(r"\\.\DISPLAY2".to_owned());
    s.desktop.margin_x = 12.0;
    s.desktop.custom_x = 300.0;
    s.desktop.custom_y = 450.0;
    s.desktop.snap_to_edges = false;

    let text = to_toml(&s).expect("serialize");
    let (loaded, issues) = parse_ok(&text);
    assert_eq!(loaded, s);
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn media_settings_round_trip_and_older_files_still_load() {
    let mut s = Settings::default();
    s.desktop.show_media = false;
    s.desktop.media_panel = chronos::settings::MediaPanelMode::Always;
    s.appearance.media_opacity = 0.4;
    let text = to_toml(&s).expect("serialize");
    assert!(text.contains("media_panel = \"always\""), "{text}");
    let (loaded, issues) = parse_ok(&text);
    assert_eq!(loaded, s);
    assert!(issues.is_empty(), "{issues:?}");

    // A v1.0.2 file: media_opacity, but no show_media or media_panel yet.
    let (old, issues) =
        parse_ok("[appearance]\nmedia_opacity = 0.5\n\n[desktop]\nmargin_x = 10.0\n");
    assert!(old.desktop.show_media);
    assert_eq!(
        old.desktop.media_panel,
        chronos::settings::MediaPanelMode::Hover
    );
    assert_eq!(old.appearance.media_opacity, 0.5);
    assert!(issues.is_empty(), "{issues:?}");

    // A typo resets only that value.
    let (typo, issues) = parse_ok("[desktop]\nmedia_panel = \"sometimes\"\nshow_media = false\n");
    assert_eq!(
        typo.desktop.media_panel,
        chronos::settings::MediaPanelMode::Hover
    );
    assert!(!typo.desktop.show_media);
    assert!(!issues.is_empty());
}
