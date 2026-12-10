use chronos::clock::ClockData;

/// Centralised application state, owned and mutated only by the application
/// controller (`ChronosApp`).
///
/// Subsystems receive the parts they need by reference rather than holding
/// their own copies. Fields are added as subsystems land: `settings`
/// (Phase 3) and `dirty` (Phase 4).
#[derive(Debug, Default)]
pub struct AppState {
    /// Display-ready clock text, written by the clock engine and read by the
    /// renderer.
    pub clock_data: ClockData,
    /// Whether the settings window is open. The settings viewport (a second
    /// OS window) is only created while this is true, so a closed settings
    /// window costs nothing.
    pub settings_open: bool,
}
