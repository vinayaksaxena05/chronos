//! Behaviour section of the settings window: how the clock window sits on the
//! desktop, click-through and its hotkey, and launching at sign-in.

use eframe::egui;

use chronos::settings::{BehaviourSettings, Hotkey};

use crate::platform::StartupState;

const GRID_SPACING: [f32; 2] = [24.0, 8.0];

/// Read-only facts the Behaviour section shows.
pub struct BehaviourInfo<'a> {
    /// Launch-at-sign-in state from the registry; `None` until first read.
    pub startup: Option<&'a Result<StartupState, String>>,
    /// Why the tray icon couldn't be created, if it couldn't.
    pub tray_error: Option<&'a str>,
    /// Why the hotkey couldn't be registered, if it couldn't.
    pub hotkey_error: Option<&'a str>,
    /// Whether click-through is actually on right now.
    pub click_through_active: bool,
}

/// Returns `Some(enabled)` when the user switches launching at sign-in.
/// `desktop_active`: the clock is on the desktop, where the window options
/// don't apply (it's never on top and never takes clicks).
pub fn behaviour_section(
    ui: &mut egui::Ui,
    behaviour: &mut BehaviourSettings,
    info: &BehaviourInfo<'_>,
    hotkey_draft: &mut Option<String>,
    desktop_active: bool,
) -> Option<bool> {
    let mut set_startup = None;

    if desktop_active {
        ui.weak(
            "The clock is on the desktop, so it's never on top of applications and never takes \
             clicks. The window options below apply in window mode (Desktop tab).",
        );
        ui.add_space(6.0);
    }

    egui::Grid::new("behaviour_grid")
        .num_columns(2)
        .spacing(GRID_SPACING)
        .show(ui, |ui| {
            ui.label("Window");
            ui.add_enabled_ui(!desktop_active, |ui| {
                ui.vertical(|ui| {
                    ui.checkbox(&mut behaviour.always_on_top, "Always on top");
                    ui.checkbox(&mut behaviour.borderless, "Borderless")
                        .on_hover_text(
                            "No title bar or frame. Drag the clock to move it, its edges to resize it.",
                        );
                    ui.checkbox(&mut behaviour.fixed_size, "Fixed size");
                    ui.checkbox(&mut behaviour.remember_position, "Remember position");
                });
            });
            ui.end_row();

            ui.label("Click-through");
            ui.add_enabled_ui(!desktop_active, |ui| {
                ui.vertical(|ui| {
                    click_through_controls(ui, behaviour, info, hotkey_draft);
                });
            });
            ui.end_row();

            ui.label("Startup");
            ui.vertical(|ui| {
                set_startup = startup_controls(ui, info.startup);
            });
            ui.end_row();
        });

    set_startup
}

fn click_through_controls(
    ui: &mut egui::Ui,
    behaviour: &mut BehaviourSettings,
    info: &BehaviourInfo<'_>,
    hotkey_draft: &mut Option<String>,
) {
    let tray_ok = info.tray_error.is_none();
    ui.add_enabled_ui(tray_ok, |ui| {
        ui.checkbox(
            &mut behaviour.click_through,
            "Clicks pass through the clock",
        );
    });
    if let Some(error) = info.tray_error {
        warn(
            ui,
            &format!(
                "Unavailable: the tray icon couldn't be created ({error}), and without it there'd \
             be no way to turn click-through off again."
            ),
        );
    } else if behaviour.click_through && info.click_through_active {
        ui.weak("Turn it off from the tray icon's menu or with the hotkey below.");
    }

    ui.horizontal(|ui| {
        ui.label("Hotkey");
        let draft = hotkey_draft.get_or_insert_with(|| behaviour.click_through_hotkey.clone());
        let response = ui.add(
            egui::TextEdit::singleline(draft)
                .hint_text("e.g. Ctrl+Alt+C")
                .desired_width(120.0),
        );
        let text = draft.trim();
        if text.is_empty() {
            if response.changed() {
                behaviour.click_through_hotkey.clear();
            }
            ui.weak("none");
        } else {
            match text.parse::<Hotkey>() {
                Ok(hotkey) => {
                    if response.changed() {
                        behaviour.click_through_hotkey = hotkey.to_string();
                    }
                }
                Err(error) => warn(ui, &error.to_string()),
            }
        }
    });
    if let Some(error) = info.hotkey_error {
        warn(ui, error);
    }
}

fn startup_controls(
    ui: &mut egui::Ui,
    startup: Option<&Result<StartupState, String>>,
) -> Option<bool> {
    let state = match startup {
        Some(Ok(state)) => *state,
        Some(Err(error)) => {
            warn(ui, error);
            return None;
        }
        None => {
            ui.weak("Checking…");
            return None;
        }
    };

    let mut enabled = matches!(state, StartupState::On { .. });
    let changed = ui
        .checkbox(&mut enabled, "Start Chronos when I sign in to Windows")
        .changed();
    match state {
        StartupState::DisabledInTaskManager => {
            ui.weak("Turned off in Task Manager's Startup apps. Ticking the box turns it back on.");
        }
        StartupState::On { current: false } => {
            warn(
                ui,
                "Registered for another copy of Chronos. Untick and tick again to use this one.",
            );
        }
        StartupState::Off | StartupState::On { current: true } => {}
    }
    changed.then_some(enabled)
}

fn warn(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).color(ui.visuals().warn_fg_color)).wrap());
}
