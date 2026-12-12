//! Where a docked clock goes on a monitor, and which dock position a dragged
//! clock snaps to. Pure geometry in one unit system (the caller scales
//! margins and sizes by the monitor's DPI first), so it's unit-tested here.

use super::model::DockPosition;

/// An axis-aligned rectangle; `x`, `y` is the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Top-left corner of a clock of `size` at `position` within `work`.
/// `margin` keeps anchored positions away from the edges; `custom` is the
/// offset from `work`'s top-left for `DockPosition::Custom`. The result is
/// always kept inside `work`, so the clock can't end up off-screen.
pub fn dock_origin(
    position: DockPosition,
    work: Area,
    size: (f32, f32),
    margin: (f32, f32),
    custom: (f32, f32),
) -> (f32, f32) {
    let (x, y) = match position.fractions() {
        Some((column, row)) => (
            along(work.x, work.width, size.0, margin.0, column),
            along(work.y, work.height, size.1, margin.1, row),
        ),
        None => (work.x + custom.0, work.y + custom.1),
    };
    (
        clamp_into(x, work.x, work.width, size.0),
        clamp_into(y, work.y, work.height, size.1),
    )
}

/// The anchored position whose origin is nearest `origin`, if it's within
/// `threshold` (straight-line distance).
pub fn snap(
    origin: (f32, f32),
    work: Area,
    size: (f32, f32),
    margin: (f32, f32),
    threshold: f32,
) -> Option<DockPosition> {
    DockPosition::ANCHORS
        .into_iter()
        .map(|anchor| {
            let (x, y) = dock_origin(anchor, work, size, margin, (0.0, 0.0));
            (anchor, (x - origin.0).hypot(y - origin.1))
        })
        .filter(|(_, distance)| *distance <= threshold)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(anchor, _)| anchor)
}

/// Position along one axis: start + margin, end − margin, or centred.
fn along(start: f32, length: f32, size: f32, margin: f32, fraction: f32) -> f32 {
    let first = start + margin;
    let last = start + length - margin - size;
    first + (last - first) * fraction
}

/// Keeps `[value, value + size]` inside `[start, start + length]`, favouring
/// the start when the item is larger than the space.
fn clamp_into(value: f32, start: f32, length: f32, size: f32) -> f32 {
    value.min(start + length - size).max(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Area = Area {
        x: 0.0,
        y: 0.0,
        width: 1000.0,
        height: 600.0,
    };
    const SIZE: (f32, f32) = (200.0, 100.0);
    const MARGIN: (f32, f32) = (20.0, 10.0);

    fn origin(position: DockPosition) -> (f32, f32) {
        dock_origin(position, WORK, SIZE, MARGIN, (0.0, 0.0))
    }

    #[test]
    fn corners_respect_margins() {
        assert_eq!(origin(DockPosition::TopLeft), (20.0, 10.0));
        assert_eq!(origin(DockPosition::TopRight), (780.0, 10.0));
        assert_eq!(origin(DockPosition::BottomLeft), (20.0, 490.0));
        assert_eq!(origin(DockPosition::BottomRight), (780.0, 490.0));
    }

    #[test]
    fn centres_ignore_margins_on_their_axis() {
        assert_eq!(origin(DockPosition::Center), (400.0, 250.0));
        assert_eq!(origin(DockPosition::TopCenter), (400.0, 10.0));
        assert_eq!(origin(DockPosition::CenterRight), (780.0, 250.0));
    }

    #[test]
    fn work_area_offset_is_applied() {
        // A second monitor left of the primary, below a top taskbar.
        let work = Area {
            x: -1920.0,
            y: 40.0,
            width: 1920.0,
            height: 1040.0,
        };
        assert_eq!(
            dock_origin(DockPosition::TopLeft, work, SIZE, MARGIN, (0.0, 0.0)),
            (-1900.0, 50.0)
        );
    }

    #[test]
    fn custom_positions_are_relative_and_kept_on_screen() {
        assert_eq!(
            dock_origin(DockPosition::Custom, WORK, SIZE, MARGIN, (300.0, 200.0)),
            (300.0, 200.0)
        );
        // Saved for a bigger monitor: pulled back inside this one.
        assert_eq!(
            dock_origin(DockPosition::Custom, WORK, SIZE, MARGIN, (5000.0, -50.0)),
            (800.0, 0.0)
        );
    }

    #[test]
    fn a_clock_bigger_than_the_screen_starts_at_its_corner() {
        let big = (2000.0, 900.0);
        assert_eq!(
            dock_origin(DockPosition::BottomRight, WORK, big, MARGIN, (0.0, 0.0)),
            (0.0, 0.0)
        );
    }

    #[test]
    fn dropping_near_an_anchor_snaps_to_it() {
        assert_eq!(
            snap((770.0, 15.0), WORK, SIZE, MARGIN, 24.0),
            Some(DockPosition::TopRight)
        );
        assert_eq!(
            snap((405.0, 245.0), WORK, SIZE, MARGIN, 24.0),
            Some(DockPosition::Center)
        );
    }

    #[test]
    fn dropping_far_from_every_anchor_does_not_snap() {
        assert_eq!(snap((150.0, 150.0), WORK, SIZE, MARGIN, 24.0), None);
    }
}
