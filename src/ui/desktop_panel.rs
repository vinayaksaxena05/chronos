//! Desktop section of the settings window: desktop mode versus window mode,
//! the state of the desktop integration, and where the desktop clock is
//! docked.

use eframe::egui;

use chronos::settings::{DOCK_MARGIN_RANGE, DesktopSettings, DockPosition, MediaPanelMode};

use super::appearance_panel::opacity_slider;

const GRID_SPACING: [f32; 2] = [24.0, 8.0];

/// Read-only facts about the desktop integration.
pub struct DesktopInfo<'a> {
    /// The clock is currently drawn on the desktop layer.
    pub active: bool,
    /// Which desktop layout hosts it, when active.
    pub layout: Option<&'a str>,
    /// Why desktop mode couldn't be used (when it's on but not active), or
    /// why the desktop clock is temporarily missing (when active).
    pub unavailable: Option<&'a str>,
    /// Connected monitors as (device name, description), primary first.
    pub monitors: &'a [(String, String)],
}

/// A button in the Desktop section was clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopAction {
    /// Try desktop mode again after it was unavailable.
    Retry,
    /// Show the handle for dragging the clock.
    Reposition,
}

/// `media_opacity` is `appearance.media_opacity`: it lives with the colours in
/// the config, but is set here with the rest of the media panel.
pub fn desktop_section(
    ui: &mut egui::Ui,
    desktop: &mut DesktopSettings,
    media_opacity: &mut f32,
    info: &DesktopInfo<'_>,
) -> Option<DesktopAction> {
    let mut action = None;

    ui.checkbox(&mut desktop.desktop_mode, "Show the clock on the desktop")
        .on_hover_text(
            "Draws the clock over the wallpaper, under the desktop icons and behind every \
             application, with a fully transparent background.",
        );
    ui.add_space(6.0);

    match (desktop.desktop_mode, info.active) {
        (true, true) => {
            ui.label("The clock is part of the desktop: applications always cover it, and desktop icons stay clickable.");
            if let Some(layout) = info.layout {
                ui.weak(format!("Desktop host: {layout}"));
            }
            if let Some(problem) = info.unavailable {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!(
                        "The clock is off the desktop for now: {problem}. It comes back by itself."
                    ),
                );
            }
            ui.add_space(10.0);
            if placement(ui, desktop, info.monitors) {
                action = Some(DesktopAction::Reposition);
            }
            ui.add_space(16.0);
            media_group(ui, desktop, media_opacity);
        }
        (true, false) => {
            let reason = info
                .unavailable
                .unwrap_or("the desktop couldn't host the clock");
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!(
                        "Desktop mode is unavailable: {reason}. The clock is shown as a floating window \
                         instead (see Behaviour)."
                    ))
                    .color(ui.visuals().warn_fg_color),
                )
                .wrap(),
            );
            if ui.button("Try again").clicked() {
                action = Some(DesktopAction::Retry);
            }
        }
        (false, true) => {
            ui.weak("Switching to window mode…");
        }
        (false, false) => {
            ui.weak("Window mode: the clock is a floating window. Its behaviour is set under Behaviour.");
        }
    }
    action
}

/// Monitor, dock position, margins and snapping. Returns whether "Move
/// clock…" was clicked.
fn placement(
    ui: &mut egui::Ui,
    desktop: &mut DesktopSettings,
    monitors: &[(String, String)],
) -> bool {
    let mut reposition = false;
    egui::Grid::new("desktop_placement")
        .num_columns(2)
        .spacing(GRID_SPACING)
        .show(ui, |ui| {
            ui.label("Monitor");
            monitor_picker(ui, &mut desktop.monitor, monitors);
            ui.end_row();

            ui.label("Position");
            ui.vertical(|ui| {
                position_grid(ui, &mut desktop.dock_position);
                if desktop.dock_position == DockPosition::Custom {
                    ui.weak("Custom: where you dragged it. Pick a position to dock it again.");
                }
            });
            ui.end_row();

            let anchored = desktop.dock_position != DockPosition::Custom;
            ui.label("Horizontal margin");
            ui.add_enabled(
                anchored,
                egui::Slider::new(&mut desktop.margin_x, DOCK_MARGIN_RANGE).suffix(" px"),
            );
            ui.end_row();
            ui.label("Vertical margin");
            ui.add_enabled(
                anchored,
                egui::Slider::new(&mut desktop.margin_y, DOCK_MARGIN_RANGE).suffix(" px"),
            );
            ui.end_row();

            ui.label("");
            ui.checkbox(
                &mut desktop.snap_to_edges,
                "Snap to the nearest position when dragged close",
            )
            .on_hover_text(
                "When you drop the clock near a corner, edge or the centre, it docks there.",
            );
            ui.end_row();
        });
    ui.add_space(8.0);
    if ui
        .button("Move clock…")
        .on_hover_text(
            "Shows a handle over the clock: drag it anywhere, then double-click or press Esc.",
        )
        .clicked()
    {
        reposition = true;
    }
    reposition
}

/// What's playing: on or off, when the panel shows, and its opacity.
fn media_group(ui: &mut egui::Ui, desktop: &mut DesktopSettings, opacity: &mut f32) {
    ui.strong("Media");
    ui.checkbox(
        &mut desktop.show_media,
        "Show what's playing beside the clock",
    )
    .on_hover_text(
        "A music note appears next to the clock while an app plays media; its panel shows \
             the track, artwork and controls. Off: Chronos doesn't read Windows' media at all.",
    );
    ui.add_enabled_ui(desktop.show_media, |ui| {
        egui::Grid::new("desktop_media")
            .num_columns(2)
            .spacing(GRID_SPACING)
            .show(ui, |ui| {
                ui.label("Panel");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut desktop.media_panel, MediaPanelMode::Hover, "On hover")
                        .on_hover_text("Opens while the pointer rests on the music note.");
                    ui.radio_value(&mut desktop.media_panel, MediaPanelMode::Always, "Always")
                        .on_hover_text("Stays open whenever an app is playing or paused.");
                });
                ui.end_row();

                ui.label("Panel opacity");
                opacity_slider(ui, opacity);
                ui.end_row();
            });
        ui.weak("The panel's colour is the Background colour under Appearance.");
    });
}

fn monitor_picker(ui: &mut egui::Ui, chosen: &mut Option<String>, monitors: &[(String, String)]) {
    let primary = monitors
        .first()
        .map_or("Primary monitor".to_owned(), |(_, label)| {
            format!("Primary monitor ({label})")
        });
    let selected = match chosen {
        None => primary.clone(),
        Some(name) => monitors.iter().find(|(n, _)| n == name).map_or_else(
            || format!("{name} (not connected; using the primary)"),
            |(_, label)| label.clone(),
        ),
    };
    egui::ComboBox::from_id_salt("desktop_monitor")
        .selected_text(selected)
        .width(260.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(chosen, None, primary);
            // The primary is listed above as the default.
            for (name, label) in monitors.iter().skip(1) {
                ui.selectable_value(chosen, Some(name.clone()), label);
            }
        });
}

/// A 3×3 grid of the dock positions, laid out like the screen.
fn position_grid(ui: &mut egui::Ui, position: &mut DockPosition) {
    egui::Grid::new("dock_positions")
        .spacing([4.0, 4.0])
        .show(ui, |ui| {
            for (index, anchor) in DockPosition::ANCHORS.iter().enumerate() {
                let button = egui::Button::selectable(*position == *anchor, label(*anchor))
                    .min_size(egui::vec2(96.0, 22.0));
                if ui.add(button).clicked() {
                    *position = *anchor;
                }
                if index % 3 == 2 {
                    ui.end_row();
                }
            }
        });
}

fn label(position: DockPosition) -> &'static str {
    match position {
        DockPosition::TopLeft => "Top left",
        DockPosition::TopCenter => "Top centre",
        DockPosition::TopRight => "Top right",
        DockPosition::CenterLeft => "Centre left",
        DockPosition::Center => "Centre",
        DockPosition::CenterRight => "Centre right",
        DockPosition::BottomLeft => "Bottom left",
        DockPosition::BottomCenter => "Bottom centre",
        DockPosition::BottomRight => "Bottom right",
        DockPosition::Custom => "Custom",
    }
}
