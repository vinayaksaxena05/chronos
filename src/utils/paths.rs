//! Where Chronos keeps its files.

use std::env;
use std::path::PathBuf;

/// Folder name under the roaming application data folder.
pub const APP_FOLDER: &str = "Chronos";
pub const CONFIG_FILE_NAME: &str = "config.toml";
/// Overrides the config file location, e.g. to try settings without touching
/// the real ones: `$env:CHRONOS_CONFIG = "D:\test\config.toml"`.
pub const CONFIG_PATH_ENV: &str = "CHRONOS_CONFIG";

/// `%APPDATA%\Chronos\config.toml`, unless `CHRONOS_CONFIG` names another
/// file. `None` if Windows reports no application data folder, in which case
/// Chronos runs with settings that last for the current session only.
pub fn config_file() -> Option<PathBuf> {
    if let Some(path) = env::var_os(CONFIG_PATH_ENV).filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(path));
    }
    // `config_dir` is FOLDERID_RoamingAppData (%APPDATA%) on Windows.
    directories::BaseDirs::new()
        .map(|dirs| dirs.config_dir().join(APP_FOLDER).join(CONFIG_FILE_NAME))
}
