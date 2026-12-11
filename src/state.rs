use chronos::clock::ClockData;
use chronos::settings::Settings;

use crate::ui::settings_window::SettingsUiState;

/// Centralised application state, owned and mutated only by the application
/// controller (`ChronosApp`).
///
/// Subsystems receive the parts they need by reference rather than holding
/// their own copies. Whether settings have unsaved changes (the work order's
/// `dirty` flag) is tracked by the controller's `ConfigStore`, together with
/// when they changed, which the debounced save needs.
#[derive(Debug, Default)]
pub struct AppState {
    /// The user's preferences. Edited by the settings window, applied by the
    /// controller.
    pub settings: Settings,
    /// Display-ready clock text, written by the clock engine and read by the
    /// renderer.
    pub clock_data: ClockData,
    /// Whether the settings window is open. The settings viewport (a second
    /// OS window) is only created while this is true, so a closed settings
    /// window costs nothing.
    pub settings_open: bool,
    /// Selected tab and search text of the settings window.
    pub settings_ui: SettingsUiState,
    /// Problems found in the config file at startup, shown in the settings
    /// window so they're visible even without a console.
    pub config_notes: Vec<String>,
}
