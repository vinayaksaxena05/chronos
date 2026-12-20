//! Typography, Appearance and Layout sections of the settings window.
//!
//! Every control uses the validation ranges from `chronos::settings`, so the
//! UI cannot produce out-of-range values.

use std::ops::RangeInclusive;

use eframe::egui;

use chronos::settings::{
    AppearanceSettings, DATE_SIZE_RANGE, FONT_WEIGHT_RANGE, HorizontalAlign, LayoutSettings,
    OPACITY_RANGE, Rgb, SCALE_RANGE, TIME_SIZE_RANGE, TypographySettings, VerticalAlign,
    WINDOW_HEIGHT_RANGE, WINDOW_WIDTH_RANGE,
};

use crate::renderer::font_manager::{FontManager, FontStatus};

const GRID_SPACING: [f32; 2] = [24.0, 8.0];

pub fn typography_section(
    ui: &mut egui::Ui,
    typography: &mut TypographySettings,
    fonts: &mut FontManager,
    font_filter: &mut String,
) {
    ui.heading("Time");
    egui::Grid::new("time_typography")
        .num_columns(2)
        .spacing(GRID_SPACING)
        .show(ui, |ui| {
            ui.label("Font");
            font_picker(
                ui,
                "time_font",
                &mut typography.time_font,
                fonts.family_names(),
                font_filter,
            );
            ui.end_row();

            ui.label("Size");
            ui.add(egui::Slider::new(&mut typography.time_size, TIME_SIZE_RANGE).suffix(" pt"));
            ui.end_row();

            ui.label("Weight");
            weight_slider(ui, &mut typography.time_weight);
            ui.end_row();

            ui.label("");
            font_status(ui, fonts.time_status());
            ui.end_row();
        });

    ui.add_space(8.0);
    ui.heading("Date");
    egui::Grid::new("date_typography")
        .num_columns(2)
        .spacing(GRID_SPACING)
        .show(ui, |ui| {
            ui.label("Font");
            font_picker(
                ui,
                "date_font",
                &mut typography.date_font,
                fonts.family_names(),
                font_filter,
            );
            ui.end_row();

            ui.label("Size");
            ui.add(egui::Slider::new(&mut typography.date_size, DATE_SIZE_RANGE).suffix(" pt"));
            ui.end_row();

            ui.label("Weight");
            weight_slider(ui, &mut typography.date_weight);
            ui.end_row();

            ui.label("");
            font_status(ui, fonts.date_status());
            ui.end_row();
        });
}

/// A drop-down of installed font families with a search box. Names are shown
/// in the UI font: previewing each family in its own face would mean loading
/// every installed font.
fn font_picker(
    ui: &mut egui::Ui,
    id: &str,
    current: &mut String,
    names: &[String],
    filter: &mut String,
) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(current.as_str())
        .width(220.0)
        .height(320.0)
        // Clicks inside (e.g. in the search box) must not close the list;
        // it closes on selection or on a click elsewhere.
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let search = ui.add(egui::TextEdit::singleline(filter).hint_text("Search fonts"));
            if ui.memory(|m| m.focused().is_none()) {
                search.request_focus();
            }
            ui.separator();
            let needle = filter.to_lowercase();
            for name in names {
                if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
                    continue;
                }
                if ui.selectable_label(current == name, name).clicked() {
                    current.clone_from(name);
                    ui.close();
                }
            }
        });
}

fn weight_slider(ui: &mut egui::Ui, weight: &mut u16) {
    ui.add(
        egui::Slider::new(weight, FONT_WEIGHT_RANGE)
            .step_by(100.0)
            .custom_formatter(|value, _| weight_label(value.round() as u16)),
    );
}

fn weight_label(weight: u16) -> String {
    let name = match weight {
        0..=150 => "Thin",
        151..=250 => "Extra Light",
        251..=350 => "Light",
        351..=450 => "Regular",
        451..=550 => "Medium",
        551..=650 => "Semibold",
        651..=750 => "Bold",
        751..=850 => "Extra Bold",
        _ => "Black",
    };
    format!("{weight} {name}")
}

fn font_status(ui: &mut egui::Ui, status: &FontStatus) {
    match status {
        FontStatus::Pending => {
            ui.weak("Loading…");
        }
        FontStatus::Loaded {
            weight,
            variable: true,
        } => {
            ui.weak(format!("Variable font, drawn at weight {weight}"));
        }
        FontStatus::Loaded {
            weight,
            variable: false,
        } => {
            ui.weak(format!(
                "Nearest installed weight: {}",
                weight_label(*weight)
            ));
        }
        FontStatus::Fallback(error) => {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("⚠ {error}; using the built-in font"),
            );
        }
    }
}

/// `desktop_active`: the clock is on the desktop, where the background is
/// always fully transparent.
pub fn appearance_section(
    ui: &mut egui::Ui,
    appearance: &mut AppearanceSettings,
    desktop_active: bool,
) {
    egui::Grid::new("appearance_grid")
        .num_columns(3)
        .spacing(GRID_SPACING)
        .show(ui, |ui| {
            ui.label("");
            ui.strong("Colour");
            ui.strong("Opacity");
            ui.end_row();

            ui.label("Time");
            color_button(ui, &mut appearance.time_color);
            opacity_slider(ui, &mut appearance.time_opacity);
            ui.end_row();

            ui.label("Date");
            color_button(ui, &mut appearance.date_color);
            opacity_slider(ui, &mut appearance.date_opacity);
            ui.end_row();

            ui.label("Background");
            // The colour also fills the media panel, which is on the desktop.
            color_button(ui, &mut appearance.background_color);
            ui.add_enabled_ui(!desktop_active, |ui| {
                opacity_slider(ui, &mut appearance.window_opacity);
            });
            ui.end_row();

            ui.label("Media panel");
            ui.label("");
            opacity_slider(ui, &mut appearance.media_opacity);
            ui.end_row();
        });

    ui.add_space(8.0);
    if desktop_active {
        ui.weak(
            "On the desktop the clock has no background: only the time and date are drawn, over \
             your wallpaper. The background colour fills the media panel; its opacity applies in \
             window mode.",
        );
    } else {
        ui.weak("Background opacity only affects the background; text keeps its own opacity.");
    }
}

fn color_button(ui: &mut egui::Ui, colour: &mut Rgb) {
    let mut rgb = colour.to_array();
    if ui.color_edit_button_srgb(&mut rgb).changed() {
        *colour = Rgb::from_array(rgb);
    }
}

/// Edits a 0.0–1.0 value as a whole-number percentage.
fn opacity_slider(ui: &mut egui::Ui, value: &mut f32) {
    percent_slider(ui, value, OPACITY_RANGE);
}

fn percent_slider(ui: &mut egui::Ui, value: &mut f32, range: RangeInclusive<f32>) {
    let mut percent = (*value * 100.0).round();
    let percent_range = (range.start() * 100.0)..=(range.end() * 100.0);
    if ui
        .add(
            egui::Slider::new(&mut percent, percent_range)
                .step_by(1.0)
                .fixed_decimals(0)
                .suffix("%"),
        )
        .changed()
    {
        *value = percent / 100.0;
    }
}

pub fn layout_section(ui: &mut egui::Ui, layout: &mut LayoutSettings) {
    egui::Grid::new("layout_grid")
        .num_columns(2)
        .spacing(GRID_SPACING)
        .show(ui, |ui| {
            ui.label("Horizontal");
            ui.horizontal(|ui| {
                for align in HorizontalAlign::ALL {
                    ui.selectable_value(
                        &mut layout.horizontal_align,
                        align,
                        horizontal_label(align),
                    );
                }
            });
            ui.end_row();

            ui.label("Vertical");
            ui.horizontal(|ui| {
                for align in VerticalAlign::ALL {
                    ui.selectable_value(&mut layout.vertical_align, align, vertical_label(align));
                }
            });
            ui.end_row();

            ui.label("Text scale");
            percent_slider(ui, &mut layout.scale, SCALE_RANGE);
            ui.end_row();

            ui.label("Window size");
            ui.horizontal(|ui| {
                ui.add(
                    egui::DragValue::new(&mut layout.window_width)
                        .range(WINDOW_WIDTH_RANGE)
                        .speed(1.0)
                        .fixed_decimals(0)
                        .suffix(" w"),
                );
                ui.label("×");
                ui.add(
                    egui::DragValue::new(&mut layout.window_height)
                        .range(WINDOW_HEIGHT_RANGE)
                        .speed(1.0)
                        .fixed_decimals(0)
                        .suffix(" h"),
                );
            });
            ui.end_row();
        });

    ui.add_space(8.0);
    ui.weak("Text that doesn't fit the window is shrunk automatically rather than clipped.");
}

fn horizontal_label(align: HorizontalAlign) -> &'static str {
    match align {
        HorizontalAlign::Left => "Left",
        HorizontalAlign::Center => "Centre",
        HorizontalAlign::Right => "Right",
    }
}

fn vertical_label(align: VerticalAlign) -> &'static str {
    match align {
        VerticalAlign::Top => "Top",
        VerticalAlign::Center => "Centre",
        VerticalAlign::Bottom => "Bottom",
    }
}
