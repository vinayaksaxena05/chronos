//! Loading and saving `config.toml`.
//!
//! Loading never fails: a missing file gives the defaults, a malformed file is
//! set aside as `config.toml.broken` and the defaults are used, and an invalid
//! individual value falls back to its own default while every other value is
//! kept. Saving writes a temporary file and renames it over the old one, so a
//! crash mid-save can't leave a half-written config. Saves are debounced by
//! `ConfigStore` so a burst of edits causes one write.

use std::fmt;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::model::{
    AppearanceSettings, BehaviourSettings, ClockSettings, DesktopSettings, LayoutSettings,
    Settings, TypographySettings,
};

/// Version of the config file layout. Bump it when a setting is renamed or
/// changes meaning, and add a migration in `check_version`.
pub const CONFIG_VERSION: u32 = 1;

/// How long after the last change the settings are written to disk.
pub const SAVE_DELAY: Duration = Duration::from_secs(1);

const HEADER: &str = "\
# Chronos settings.
# Written by the settings window (right-click the clock, then Settings...).
# You can also edit this file while Chronos is closed: a missing value uses its
# default, and an invalid value is reset to its default when Chronos starts.

";

/// Where the settings came from at startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    /// There is no config file yet; the defaults are used.
    Missing,
    /// Read from the config file. Some values may have been repaired; see
    /// `LoadReport::issues`.
    File,
    /// The file exists but couldn't be used, so the defaults are used. A file
    /// that isn't valid TOML is renamed to `backup` so the user's edits aren't
    /// lost when the settings are next saved.
    Unusable {
        reason: String,
        backup: Option<PathBuf>,
    },
}

#[derive(Debug, Clone)]
pub struct LoadReport {
    pub settings: Settings,
    pub source: ConfigSource,
    /// Values that were ignored or repaired, in words a user can act on.
    pub issues: Vec<String>,
}

/// The config file couldn't be parsed at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigParseError(String);

impl fmt::Display for ConfigParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigParseError {}

/// Reads the settings from `path`. Never fails; see `ConfigSource`.
pub fn load(path: &Path) -> LoadReport {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return LoadReport {
                settings: Settings::default(),
                source: ConfigSource::Missing,
                issues: Vec::new(),
            };
        }
        Err(error) => {
            return LoadReport {
                settings: Settings::default(),
                source: ConfigSource::Unusable {
                    reason: format!("could not read {}: {error}", path.display()),
                    backup: None,
                },
                issues: Vec::new(),
            };
        }
    };

    match parse(&text) {
        Ok((settings, issues)) => LoadReport {
            settings,
            source: ConfigSource::File,
            issues,
        },
        Err(error) => LoadReport {
            settings: Settings::default(),
            source: ConfigSource::Unusable {
                reason: format!("{} is not valid TOML: {error}", path.display()),
                backup: set_aside(path),
            },
            issues: Vec::new(),
        },
    }
}

/// Parses config file text. Unknown and invalid values are reported in the
/// returned issues and replaced by defaults; only text that isn't TOML at all
/// is an error.
pub fn parse(text: &str) -> Result<(Settings, Vec<String>), ConfigParseError> {
    let mut user: toml::Table =
        toml::from_str(text).map_err(|error| ConfigParseError(error.message().to_owned()))?;
    let mut issues = Vec::new();
    check_version(user.remove("config_version"), &mut issues);

    let defaults = settings_table(&Settings::default())?;
    let known = settings_table(&with_every_optional_value())?;
    let mut merged = defaults.clone();

    for (section, value) in user {
        let Some(toml::Value::Table(known_section)) = known.get(&section) else {
            issues.push(format!("unknown section [{section}] ignored"));
            continue;
        };
        let toml::Value::Table(user_section) = value else {
            issues.push(format!("[{section}] must be a table; using its defaults"));
            continue;
        };
        for (key, value) in user_section {
            if !known_section.contains_key(&key) {
                issues.push(format!("unknown setting {section}.{key} ignored"));
                continue;
            }
            let Some(toml::Value::Table(merged_section)) = merged.get_mut(&section) else {
                continue;
            };
            // Try each value on its own against the defaults, so one bad value
            // can't take the rest of the file down with it.
            match accepts(&defaults, &section, &key, &value) {
                Ok(()) => {
                    merged_section.insert(key, value);
                }
                Err(reason) => {
                    issues.push(format!("{section}.{key}: {reason}; using the default"));
                }
            }
        }
    }

    let mut settings: Settings = toml::Value::Table(merged)
        .try_into()
        .map_err(|error: toml::de::Error| ConfigParseError(error.message().to_owned()))?;
    issues.extend(settings.validate().iter().map(ToString::to_string));
    Ok((settings, issues))
}

/// The settings as config file text, with a short explanatory header.
pub fn to_toml(settings: &Settings) -> Result<String, toml::ser::Error> {
    /// Field order here is the order in the file.
    #[derive(Serialize)]
    struct ConfigFile<'a> {
        config_version: u32,
        clock: &'a ClockSettings,
        typography: &'a TypographySettings,
        appearance: &'a AppearanceSettings,
        layout: &'a LayoutSettings,
        behaviour: &'a BehaviourSettings,
        desktop: &'a DesktopSettings,
    }

    let body = toml::to_string(&ConfigFile {
        config_version: CONFIG_VERSION,
        clock: &settings.clock,
        typography: &settings.typography,
        appearance: &settings.appearance,
        layout: &settings.layout,
        behaviour: &settings.behaviour,
        desktop: &settings.desktop,
    })?;
    Ok(format!("{HEADER}{body}"))
}

/// Writes `settings` to `path`, creating its folder if needed. The text goes
/// to a temporary file first and is then renamed over `path`, so the config
/// is never left half-written.
pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    let text = to_toml(settings).map_err(io::Error::other)?;
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }

    let temporary = path.with_extension("toml.tmp");
    let written = fs::File::create(&temporary).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.sync_all()
    });
    let result = written.and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        // Best effort: don't leave the temporary file behind. The original
        // error is the one worth reporting.
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Debounced saving: call `mark_changed` on every edit and `save_if_due` every
/// frame, and the settings are written once, `delay` after the last edit.
#[derive(Debug)]
pub struct ConfigStore {
    path: Option<PathBuf>,
    delay: Duration,
    pending_since: Option<Instant>,
    last_error: Option<String>,
}

impl ConfigStore {
    /// `path` is `None` when no config location could be found; changes are
    /// then kept for this run only.
    pub fn new(path: Option<PathBuf>, delay: Duration) -> Self {
        Self {
            path,
            delay,
            pending_since: None,
            last_error: None,
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The most recent save failure, cleared by the next successful save.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn is_pending(&self) -> bool {
        self.pending_since.is_some()
    }

    /// Records an edit. Each edit restarts the delay, so dragging a slider
    /// for several seconds still produces a single save.
    pub fn mark_changed(&mut self, now: Instant) {
        self.pending_since = Some(now);
    }

    /// How long until a pending save is due; `None` when nothing is pending.
    pub fn time_until_save(&self, now: Instant) -> Option<Duration> {
        self.pending_since
            .map(|since| (since + self.delay).saturating_duration_since(now))
    }

    /// Saves if a pending save is due. Returns whether a save was attempted.
    pub fn save_if_due(&mut self, settings: &Settings, now: Instant) -> bool {
        if self.time_until_save(now) == Some(Duration::ZERO) {
            self.save_now(settings);
            true
        } else {
            false
        }
    }

    /// Saves immediately if anything is pending, e.g. when the app exits.
    pub fn flush(&mut self, settings: &Settings) {
        if self.is_pending() {
            self.save_now(settings);
        }
    }

    /// Saves immediately. A failure is logged and kept in `last_error`; it is
    /// not retried until the next edit, so a read-only folder can't cause a
    /// write attempt every frame. Returns whether the save succeeded.
    pub fn save_now(&mut self, settings: &Settings) -> bool {
        self.pending_since = None;
        let Some(path) = &self.path else {
            return false;
        };
        match save(path, settings) {
            Ok(()) => {
                log::info!("settings saved to {}", path.display());
                self.last_error = None;
                true
            }
            Err(error) => {
                let message = format!("could not save settings to {}: {error}", path.display());
                log::error!("{message}");
                self.last_error = Some(message);
                false
            }
        }
    }
}

fn check_version(value: Option<toml::Value>, issues: &mut Vec<String>) {
    let current = i64::from(CONFIG_VERSION);
    match value {
        // A hand-written file without a version is read as the current one.
        None => {}
        Some(toml::Value::Integer(version)) if version == current => {}
        Some(toml::Value::Integer(version)) if version > current => issues.push(format!(
            "config_version {version} is from a newer Chronos (this one reads version \
             {CONFIG_VERSION}); settings it doesn't know are ignored"
        )),
        // Future layout changes add their migrations here, e.g. renaming a
        // key from version 1 before the values are read.
        Some(other) => issues.push(format!(
            "config_version {other} is not a version this Chronos knows; reading it as version \
             {CONFIG_VERSION}"
        )),
    }
}

/// `settings` as a TOML table. For the defaults this is the base every loaded
/// file is merged into, so every key a file leaves out keeps its default.
fn settings_table(settings: &Settings) -> Result<toml::Table, ConfigParseError> {
    match toml::Value::try_from(settings) {
        Ok(toml::Value::Table(table)) => Ok(table),
        Ok(_) => Err(ConfigParseError(
            "settings did not serialize to a table".to_owned(),
        )),
        Err(error) => Err(ConfigParseError(format!(
            "settings could not be serialized: {error}"
        ))),
    }
}

/// Settings with every optional value present. Optional values are left out
/// of the file when unset, so the defaults alone don't list every key a file
/// may contain; this does.
fn with_every_optional_value() -> Settings {
    let mut settings = Settings::default();
    settings.layout.window_x = Some(0.0);
    settings.layout.window_y = Some(0.0);
    settings.desktop.monitor = Some(String::new());
    settings
}

/// Whether `value` is acceptable for `section.key`, checked on its own
/// against otherwise-default settings.
fn accepts(
    defaults: &toml::Table,
    section: &str,
    key: &str,
    value: &toml::Value,
) -> Result<(), String> {
    let mut candidate = defaults.clone();
    if let Some(toml::Value::Table(table)) = candidate.get_mut(section) {
        table.insert(key.to_owned(), value.clone());
    }
    toml::Value::Table(candidate)
        .try_into::<Settings>()
        .map(drop)
        .map_err(|error| plain_words(error.message()))
}

/// Replaces Rust type names in serde's messages with words a user knows,
/// e.g. "expected f32" becomes "expected a number".
fn plain_words(message: &str) -> String {
    [
        ("expected f32", "expected a number"),
        ("expected u16", "expected a whole number"),
        ("expected a boolean", "expected true or false"),
    ]
    .iter()
    .fold(message.to_owned(), |text, (rust, plain)| {
        text.replace(rust, plain)
    })
}

/// Renames a config file that couldn't be parsed to `config.toml.broken`.
fn set_aside(path: &Path) -> Option<PathBuf> {
    let backup = path.with_extension("toml.broken");
    match fs::rename(path, &backup) {
        Ok(()) => Some(backup),
        Err(error) => {
            log::warn!(
                "could not set aside unreadable config {}: {error}",
                path.display()
            );
            None
        }
    }
}
