/// Centralised application state, owned and mutated only by the application
/// controller (`ChronosApp`).
///
/// Subsystems receive the parts they need by reference rather than holding
/// their own copies. Fields are added as subsystems land:
/// `clock_data` (Phase 2), `settings` (Phase 3) and `dirty` (Phase 4).
#[derive(Debug, Default)]
pub struct AppState {
    /// Whether the settings window is open. The settings viewport (a second
    /// OS window) is only created while this is true, so a closed settings
    /// window costs nothing.
    pub settings_open: bool,
}
