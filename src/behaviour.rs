//! Applies the window behaviour settings to the clock window and handles the
//! interactions a borderless window needs (moving and resizing).
//!
//! Everything goes through egui's viewport commands, which winit carries out:
//! always-on-top (`WindowLevel`), borderless (`Decorations`), fixed size
//! (`Resizable`), click-through (`MousePassthrough`), moving (`StartDrag`) and
//! edge resizing (`BeginResize`). winit tracks the window's styles itself, so
//! changing them through it keeps its view and Windows' in step.

use std::sync::Arc;

use eframe::egui::{
    self, CursorIcon, IconData, PointerButton, Pos2, Rect, Vec2, ViewportBuilder, ViewportCommand,
    ViewportId, WindowLevel, pos2, viewport::ResizeDirection,
};

use chronos::settings::Settings;
use chronos::utils::icon::clock_icon_rgba;

/// Width of the invisible resize border around a borderless clock, in points.
const RESIZE_MARGIN: f32 = 6.0;
/// Where an unreachable window is moved to, in points from the primary
/// monitor's top-left corner.
const SAFE_POSITION: Pos2 = pos2(40.0, 40.0);
/// Size of the generated window icon, in pixels.
const WINDOW_ICON_SIZE: u32 = 64;

/// The behaviour currently applied to the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Applied {
    always_on_top: bool,
    borderless: bool,
    fixed_size: bool,
    click_through: bool,
}

#[derive(Debug)]
pub struct WindowBehaviour {
    applied: Applied,
    /// Last size and position the OS reported, to tell the user's moves and
    /// resizes apart from our own.
    observed_size: Option<Vec2>,
    observed_position: Option<Pos2>,
    reachability_checked: bool,
    /// The current press started a resize, so it must not also start a move
    /// when egui later recognises it as a drag.
    resizing: bool,
}

/// How the clock window is created. Click-through is never set here: it's
/// turned on in the first frame, once the tray icon that can turn it off again
/// is known to exist.
pub fn viewport_builder(settings: &Settings, title: &str) -> ViewportBuilder {
    let layout = &settings.layout;
    let behaviour = &settings.behaviour;
    let mut builder = ViewportBuilder::default()
        .with_title(title)
        .with_icon(Arc::new(IconData {
            rgba: clock_icon_rgba(WINDOW_ICON_SIZE),
            width: WINDOW_ICON_SIZE,
            height: WINDOW_ICON_SIZE,
        }))
        .with_inner_size([layout.window_width, layout.window_height])
        .with_decorations(!behaviour.borderless)
        .with_resizable(!behaviour.fixed_size)
        .with_window_level(window_level(behaviour.always_on_top))
        // Per-pixel alpha: the background is painted with its own opacity
        // and the text with its own, so they fade independently.
        .with_transparent(true);
    if behaviour.remember_position
        && let (Some(x), Some(y)) = (layout.window_x, layout.window_y)
    {
        builder = builder.with_position([x, y]);
    }
    builder
}

fn window_level(always_on_top: bool) -> WindowLevel {
    if always_on_top {
        WindowLevel::AlwaysOnTop
    } else {
        WindowLevel::Normal
    }
}

impl WindowBehaviour {
    /// Starts from what `viewport_builder` set up for `settings`.
    pub fn new(settings: &Settings) -> Self {
        let behaviour = &settings.behaviour;
        Self {
            applied: Applied {
                always_on_top: behaviour.always_on_top,
                borderless: behaviour.borderless,
                fixed_size: behaviour.fixed_size,
                click_through: false,
            },
            observed_size: None,
            observed_position: None,
            reachability_checked: false,
            resizing: false,
        }
    }

    /// Whether click-through is actually on.
    pub fn click_through_active(&self) -> bool {
        self.applied.click_through
    }

    /// Sends the viewport commands for whatever differs from the settings.
    /// Cheap to call every frame. Click-through is only enabled when
    /// `click_through_allowed`, i.e. when there's a way to turn it off again.
    pub fn apply(&mut self, ctx: &egui::Context, settings: &Settings, click_through_allowed: bool) {
        let behaviour = &settings.behaviour;
        let wanted = Applied {
            always_on_top: behaviour.always_on_top,
            borderless: behaviour.borderless,
            fixed_size: behaviour.fixed_size,
            click_through: behaviour.click_through && click_through_allowed,
        };
        if wanted == self.applied {
            return;
        }

        let send = |command| ctx.send_viewport_cmd_to(ViewportId::ROOT, command);
        if wanted.always_on_top != self.applied.always_on_top {
            send(ViewportCommand::WindowLevel(window_level(
                wanted.always_on_top,
            )));
        }
        if wanted.borderless != self.applied.borderless {
            send(ViewportCommand::Decorations(!wanted.borderless));
        }
        if wanted.fixed_size != self.applied.fixed_size {
            send(ViewportCommand::Resizable(!wanted.fixed_size));
        }
        if wanted.click_through != self.applied.click_through {
            send(ViewportCommand::MousePassthrough(wanted.click_through));
        }
        log::debug!("window behaviour {:?} -> {wanted:?}", self.applied);
        self.applied = wanted;
    }

    /// Copies the window's size, and its position when it's remembered, into
    /// `settings` after the user moves or resizes it. Returns whether
    /// anything changed and should be saved.
    pub fn sync_geometry(&mut self, ctx: &egui::Context, settings: &mut Settings) -> bool {
        let (inner, outer) = ctx.input(|i| (i.viewport().inner_rect, i.viewport().outer_rect));
        let mut changed = false;

        if let Some(size) = inner.map(|rect| rect.size())
            && self.observed_size != Some(size)
        {
            self.observed_size = Some(size);
            let layout = &mut settings.layout;
            // Sub-point differences are DPI rounding (110 pt is 110.29 pt at
            // 132% scaling), not a resize worth saving.
            if (size - Vec2::new(layout.window_width, layout.window_height))
                .abs()
                .max_elem()
                > 0.5
            {
                layout.window_width = size.x;
                layout.window_height = size.y;
                changed = true;
            }
        }

        let layout = &mut settings.layout;
        if !settings.behaviour.remember_position {
            if layout.window_x.is_some() || layout.window_y.is_some() {
                layout.window_x = None;
                layout.window_y = None;
                changed = true;
            }
        } else if let Some(position) = outer.map(|rect| rect.min)
            && self.observed_position != Some(position)
        {
            self.observed_position = Some(position);
            let saved = layout
                .window_x
                .zip(layout.window_y)
                .map(|(x, y)| pos2(x, y));
            if saved.is_none_or(|saved| (position - saved).abs().max_elem() > 0.5) {
                layout.window_x = Some(position.x);
                layout.window_y = Some(position.y);
                changed = true;
            }
        }
        changed
    }

    /// The first time it's called with `reachable == Some(false)`, moves the
    /// window back onto the primary monitor (e.g. its saved position was on a
    /// monitor that's been disconnected). Returns a note when it did.
    pub fn ensure_reachable(
        &mut self,
        ctx: &egui::Context,
        reachable: Option<bool>,
    ) -> Option<String> {
        if self.reachability_checked {
            return None;
        }
        self.reachability_checked = true;
        if reachable != Some(false) {
            return None;
        }
        ctx.send_viewport_cmd_to(
            ViewportId::ROOT,
            ViewportCommand::OuterPosition(SAFE_POSITION),
        );
        Some(
            "The clock's saved position was off-screen, so it was moved back onto the screen."
                .to_owned(),
        )
    }

    /// Moving and resizing a borderless window: drag anywhere to move it,
    /// drag within a few points of an edge to resize it (unless the size is
    /// fixed). `response` covers the whole window.
    pub fn handle_pointer(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        settings: &Settings,
    ) {
        if !self.applied.borderless || self.applied.click_through {
            return;
        }
        let (pressed, down) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down()));
        if !down && !pressed {
            self.resizing = false;
        }
        let resizable = !settings.behaviour.fixed_size;
        let rect = response.rect;

        let edge = response
            .hover_pos()
            .filter(|_| resizable)
            .and_then(|hover| resize_direction(rect, hover, RESIZE_MARGIN));
        if let Some(direction) = edge {
            ui.ctx().set_cursor_icon(cursor_for(direction));
            // Like a native frame, resizing starts as soon as the button goes
            // down on an edge.
            if pressed {
                log::debug!("begin resize {direction:?}");
                self.resizing = true;
                ui.ctx().send_viewport_cmd_to(
                    ViewportId::ROOT,
                    ViewportCommand::BeginResize(direction),
                );
            }
            return;
        }

        // Moving waits for an actual drag, so plain clicks and the
        // right-click menu still work on the clock face. A press that began a
        // resize is later seen as a drag too, and must not also start a move.
        if response.drag_started_by(PointerButton::Primary) && !self.resizing {
            log::debug!("start drag");
            ui.ctx()
                .send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::StartDrag);
        }
    }
}

/// Which edge or corner of `rect` the point is within `margin` of.
fn resize_direction(rect: Rect, point: Pos2, margin: f32) -> Option<ResizeDirection> {
    if !rect.contains(point) {
        return None;
    }
    let west = point.x < rect.left() + margin;
    let east = point.x > rect.right() - margin;
    let north = point.y < rect.top() + margin;
    let south = point.y > rect.bottom() - margin;
    match (north, south, west, east) {
        (true, _, true, _) => Some(ResizeDirection::NorthWest),
        (true, _, _, true) => Some(ResizeDirection::NorthEast),
        (_, true, true, _) => Some(ResizeDirection::SouthWest),
        (_, true, _, true) => Some(ResizeDirection::SouthEast),
        (true, ..) => Some(ResizeDirection::North),
        (_, true, ..) => Some(ResizeDirection::South),
        (_, _, true, _) => Some(ResizeDirection::West),
        (_, _, _, true) => Some(ResizeDirection::East),
        _ => None,
    }
}

fn cursor_for(direction: ResizeDirection) -> CursorIcon {
    match direction {
        ResizeDirection::East | ResizeDirection::West => CursorIcon::ResizeHorizontal,
        ResizeDirection::North | ResizeDirection::South => CursorIcon::ResizeVertical,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => CursorIcon::ResizeNeSw,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::ResizeNwSe,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(300.0, 100.0))
    }

    #[test]
    fn edges_and_corners_resize() {
        let r = rect();
        assert_eq!(
            resize_direction(r, pos2(150.0, 2.0), 6.0),
            Some(ResizeDirection::North)
        );
        assert_eq!(
            resize_direction(r, pos2(150.0, 98.0), 6.0),
            Some(ResizeDirection::South)
        );
        assert_eq!(
            resize_direction(r, pos2(2.0, 50.0), 6.0),
            Some(ResizeDirection::West)
        );
        assert_eq!(
            resize_direction(r, pos2(298.0, 50.0), 6.0),
            Some(ResizeDirection::East)
        );
        assert_eq!(
            resize_direction(r, pos2(1.0, 1.0), 6.0),
            Some(ResizeDirection::NorthWest)
        );
        assert_eq!(
            resize_direction(r, pos2(299.0, 99.0), 6.0),
            Some(ResizeDirection::SouthEast)
        );
    }

    #[test]
    fn interior_and_outside_do_not_resize() {
        let r = rect();
        assert_eq!(resize_direction(r, pos2(150.0, 50.0), 6.0), None);
        assert_eq!(resize_direction(r, pos2(-5.0, 50.0), 6.0), None);
    }

    #[test]
    fn builder_reflects_behaviour_settings() {
        let mut settings = Settings::default();
        settings.behaviour.borderless = true;
        settings.behaviour.always_on_top = true;
        settings.behaviour.fixed_size = true;
        settings.behaviour.click_through = true;
        settings.layout.window_x = Some(100.0);
        settings.layout.window_y = Some(200.0);
        let builder = viewport_builder(&settings, "Chronos");

        assert_eq!(builder.decorations, Some(false));
        assert_eq!(builder.window_level, Some(WindowLevel::AlwaysOnTop));
        assert_eq!(builder.resizable, Some(false));
        assert_eq!(builder.position, Some(pos2(100.0, 200.0)));
        assert_eq!(
            builder.mouse_passthrough, None,
            "click-through waits for the tray"
        );
        assert!(builder.icon.is_some());
    }

    #[test]
    fn position_is_ignored_when_not_remembered() {
        let mut settings = Settings::default();
        settings.behaviour.remember_position = false;
        settings.layout.window_x = Some(100.0);
        settings.layout.window_y = Some(200.0);
        assert_eq!(viewport_builder(&settings, "Chronos").position, None);
    }
}
