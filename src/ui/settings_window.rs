//! The settings window, shown as a separate OS window (an egui viewport) that
//! exists only while open.
//!
//! It edits `Settings` in place. Every change is visible immediately on the
//! clock itself, which serves as the live preview. Behaviour settings arrive
//! in Phase 5.

use std::path::Path;

use eframe::egui;

use chronos::clock::DateFormat;
use chronos::settings::{ClockSettings, Settings};

use super::appearance_panel;
use crate::renderer::font_manager::FontManager;

const SETTINGS_SIZE: [f32; 2] = [440.0, 400.0];
/// Gap between the clock and the settings window, in points.
const WINDOW_GAP: f32 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    General,
    Typography,
    Appearance,
    Layout,
    About,
}

impl SettingsTab {
    const ALL: [SettingsTab; 5] = [
        Self::General,
        Self::Typography,
        Self::Appearance,
        Self::Layout,
        Self::About,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Typography => "Typography",
            Self::Appearance => "Appearance",
            Self::Layout => "Layout",
            Self::About => "About",
        }
    }
}

/// UI-only state of the settings window, kept between frames.
#[derive(Debug, Default)]
pub struct SettingsUiState {
    tab: SettingsTab,
    font_filter: String,
    /// Where the window opened, chosen beside the clock so the clock stays
    /// visible as a live preview. Cleared on close, so it reopens beside the
    /// clock even if the clock has moved.
    position: Option<egui::Pos2>,
}

/// What happened in the settings window this frame.
#[derive(Debug, Default, Clone, Copy)]
pub struct SettingsEvent {
    /// Some setting was edited; the controller should apply and save it.
    pub changed: bool,
    /// The user closed the window.
    pub closed: bool,
    /// The user asked to see the config file in the file manager.
    pub open_config_folder: bool,
}

/// Read-only facts about settings persistence, shown on the About tab.
pub struct ConfigInfo<'a> {
    /// Where settings are saved, or `None` when they can't be saved.
    pub path: Option<&'a Path>,
    pub save_error: Option<&'a str>,
    /// Problems found in the config file at startup.
    pub notes: &'a [String],
}

/// Shows the settings window for this frame.
///
/// An immediate viewport is used so the window can edit application state
/// directly. It is torn down completely when the controller stops calling this.
pub fn show(
    ctx: &egui::Context,
    ui_state: &mut SettingsUiState,
    settings: &mut Settings,
    fonts: &mut FontManager,
    config: &ConfigInfo<'_>,
) -> SettingsEvent {
    let viewport_id = egui::ViewportId::from_hash_of("chronos_settings");
    let position = *ui_state
        .position
        .get_or_insert_with(|| position_beside_clock(ctx));
    let builder = egui::ViewportBuilder::default()
        .with_title("Chronos Settings")
        .with_inner_size(SETTINGS_SIZE)
        .with_min_inner_size([360.0, 280.0])
        .with_position(position);

    // Settings are small (two short strings), so a per-frame copy while the
    // window is open is the simplest reliable way to detect any edit.
    let before = settings.clone();
    let mut closed = false;
    let mut open_config_folder = false;

    ctx.show_viewport_immediate(viewport_id, builder, |ui, _class| {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                for tab in SettingsTab::ALL {
                    ui.selectable_value(&mut ui_state.tab, tab, tab.label());
                }
            });
            ui.separator();

            egui::ScrollArea::vertical().show(ui, |ui| match ui_state.tab {
                SettingsTab::General => general_section(ui, &mut settings.clock),
                SettingsTab::Typography => appearance_panel::typography_section(
                    ui,
                    &mut settings.typography,
                    fonts,
                    &mut ui_state.font_filter,
                ),
                SettingsTab::Appearance => {
                    appearance_panel::appearance_section(ui, &mut settings.appearance);
                }
                SettingsTab::Layout => appearance_panel::layout_section(ui, &mut settings.layout),
                SettingsTab::About => {
                    open_config_folder = about_section(ui, settings, config);
                }
            });
        });

        if ui.ctx().input(|i| i.viewport().close_requested()) {
            closed = true;
        }
    });

    if closed {
        ui_state.position = None;
    }
    SettingsEvent {
        changed: *settings != before,
        closed,
        open_config_folder,
    }
}

/// To the right of the clock window, or to its left when there isn't room
/// on the clock's monitor.
fn position_beside_clock(ctx: &egui::Context) -> egui::Pos2 {
    let (clock, monitor) = ctx.input_for(egui::ViewportId::ROOT, |i| {
        (i.viewport().outer_rect, i.viewport().monitor_size)
    });
    let Some(clock) = clock else {
        return egui::pos2(100.0, 100.0);
    };

    let top = clock.top().max(0.0);
    let right_x = clock.right() + WINDOW_GAP;
    let fits_right = monitor.is_none_or(|monitor| right_x + SETTINGS_SIZE[0] <= monitor.x);
    let left_x = clock.left() - WINDOW_GAP - SETTINGS_SIZE[0];
    if fits_right || left_x < 0.0 {
        egui::pos2(right_x, top)
    } else {
        egui::pos2(left_x, top)
    }
}

fn general_section(ui: &mut egui::Ui, clock: &mut ClockSettings) {
    egui::Grid::new("general_grid")
        .num_columns(2)
        .spacing([24.0, 8.0])
        .show(ui, |ui| {
            ui.label("Time");
            ui.vertical(|ui| {
                ui.checkbox(&mut clock.use_24_hour, "24-hour clock");
                ui.checkbox(&mut clock.show_seconds, "Show seconds");
            });
            ui.end_row();

            ui.label("Date");
            ui.vertical(|ui| {
                ui.checkbox(&mut clock.show_date, "Show date");
                ui.add_enabled_ui(clock.show_date, |ui| {
                    ui.checkbox(&mut clock.show_weekday, "Show weekday");
                    egui::ComboBox::from_id_salt("date_format")
                        .selected_text(date_format_label(clock.date_format))
                        .show_ui(ui, |ui| {
                            for format in DateFormat::ALL {
                                ui.selectable_value(
                                    &mut clock.date_format,
                                    format,
                                    date_format_label(format),
                                );
                            }
                        });
                });
            });
            ui.end_row();
        });
}

fn date_format_label(format: DateFormat) -> &'static str {
    match format {
        DateFormat::Long => "11 December 2026",
        DateFormat::DayMonthYearSlash => "11/12/2026",
        DateFormat::DayMonthYearDash => "11-12-2026",
        DateFormat::Iso => "2026-12-11 (ISO 8601)",
    }
}

/// Returns whether the user asked to open the config folder.
fn about_section(ui: &mut egui::Ui, settings: &mut Settings, config: &ConfigInfo<'_>) -> bool {
    let mut open_folder = false;
    egui::Grid::new("about_grid")
        .num_columns(2)
        .spacing([24.0, 6.0])
        .show(ui, |ui| {
            ui.label("Application");
            ui.label(crate::app::APP_NAME);
            ui.end_row();

            ui.label("Version");
            ui.label(env!("CARGO_PKG_VERSION"));
            ui.end_row();

            ui.label("License");
            ui.label(license_text());
            ui.end_row();

            ui.label("Settings file");
            match config.path {
                Some(path) => {
                    ui.vertical(|ui| {
                        ui.add(egui::Label::new(path.display().to_string()).wrap());
                        open_folder = ui.button("Open folder").clicked();
                    });
                }
                None => {
                    ui.weak("None: settings last for this session only");
                }
            }
            ui.end_row();
        });

    if let Some(error) = config.save_error {
        ui.add_space(8.0);
        ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {error}"));
    }
    if !config.notes.is_empty() {
        ui.add_space(8.0);
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "Some saved settings couldn't be used:",
        );
        for note in config.notes {
            ui.add(egui::Label::new(format!("• {note}")).wrap());
        }
    }

    ui.add_space(12.0);
    if ui
        .button("Reset all settings")
        .on_hover_text("Restore every setting, including the window size, to its default")
        .clicked()
    {
        *settings = Settings::default();
    }
    ui.add_space(4.0);
    ui.weak("Changes are saved automatically about a second after you make them.");
    open_folder
}

/// The `license` field from Cargo.toml, or a clear note when none is set yet.
fn license_text() -> &'static str {
    match env!("CARGO_PKG_LICENSE") {
        "" => "Not yet specified",
        license => license,
    }
}
