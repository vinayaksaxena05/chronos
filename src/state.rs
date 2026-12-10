use chronos::clock::ClockData;
use chronos::settings::Settings;

use crate::ui::settings_window::SettingsUiState;

/// Centralised application state, owned and mutated only by the application
/// controller (`ChronosApp`).
///
/// Subsystems receive the parts they need by reference rather than holding
/// their own copies. A `dirty` flag for debounced saving arrives in Phase 4.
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
}
