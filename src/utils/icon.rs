//! The Chronos icon, drawn in code: a dark clock face with a white rim and
//! hands at ten past ten. Used for the window and the tray, and rendered into
//! `assets/chronos.ico` for the exe by `examples/make_icon.rs`.

/// Face colour, matching the default clock background.
const FACE: [f32; 3] = [16.0, 21.0, 31.0];
const INK: [f32; 3] = [255.0, 255.0, 255.0];

/// An anti-aliased `size`×`size` icon as straight-alpha RGBA bytes, row by row
/// from the top.
pub fn clock_icon_rgba(size: u32) -> Vec<u8> {
    let n = size as f32;
    let centre = n / 2.0;
    let radius = n / 2.0 - 0.5;
    let rim = (n / 12.0).max(1.0);
    let hand_width = (n / 12.0).max(1.0);
    // Ten past ten: hour hand towards 10 o'clock, minute hand towards 2.
    let hour = hand_end(centre, radius * 0.5, -60.0);
    let minute = hand_end(centre, radius * 0.78, 60.0);

    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let distance = ((px - centre).powi(2) + (py - centre).powi(2)).sqrt();

            let disc = coverage(radius - distance);
            let ink = coverage(distance - (radius - rim))
                .max(coverage(
                    hand_width / 2.0 - segment_distance(px, py, centre, hour),
                ))
                .max(coverage(
                    hand_width / 2.0 - segment_distance(px, py, centre, minute),
                ))
                .min(disc);

            for channel in 0..3 {
                let value = FACE[channel] + (INK[channel] - FACE[channel]) * ink;
                pixels.push(value.round() as u8);
            }
            pixels.push((disc * 255.0).round() as u8);
        }
    }
    pixels
}

/// How much of a pixel is inside an edge `signed_distance` points away
/// (positive inside), with a one-pixel soft edge.
fn coverage(signed_distance: f32) -> f32 {
    (signed_distance + 0.5).clamp(0.0, 1.0)
}

/// End point of a hand of `length` at `degrees` clockwise from 12 o'clock.
fn hand_end(centre: f32, length: f32, degrees: f32) -> (f32, f32) {
    let radians = degrees.to_radians();
    (
        centre + length * radians.sin(),
        centre - length * radians.cos(),
    )
}

/// Distance from `(px, py)` to the segment from the centre to `end`.
fn segment_distance(px: f32, py: f32, centre: f32, end: (f32, f32)) -> f32 {
    let (dx, dy) = (end.0 - centre, end.1 - centre);
    let length_squared = dx * dx + dy * dy;
    let t = (((px - centre) * dx + (py - centre) * dy) / length_squared).clamp(0.0, 1.0);
    let (nx, ny) = (centre + t * dx, centre + t * dy);
    ((px - nx).powi(2) + (py - ny).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(pixels: &[u8], size: u32, x: u32, y: u32) -> u8 {
        pixels[((y * size + x) * 4 + 3) as usize]
    }

    #[test]
    fn icon_has_one_rgba_pixel_per_position() {
        for size in [16, 20, 24, 32, 64, 256] {
            assert_eq!(clock_icon_rgba(size).len(), (size * size * 4) as usize);
        }
    }

    #[test]
    fn corners_are_transparent_and_centre_is_opaque() {
        let size = 32;
        let pixels = clock_icon_rgba(size);
        for (x, y) in [(0, 0), (size - 1, 0), (0, size - 1), (size - 1, size - 1)] {
            assert_eq!(alpha(&pixels, size, x, y), 0, "corner {x},{y}");
        }
        assert_eq!(alpha(&pixels, size, size / 2, size / 2), 255);
    }

    #[test]
    fn hands_are_drawn_in_white() {
        let size = 64;
        let pixels = clock_icon_rgba(size);
        // A point part-way along the hour hand (towards 10 o'clock).
        let (x, y) = hand_end(size as f32 / 2.0, 8.0, -60.0);
        let i = ((y as u32) * size + x as u32) as usize * 4;
        assert!(
            pixels[i] > 200,
            "expected a light hand pixel at {x},{y}, got {:?}",
            &pixels[i..i + 4]
        );
        // The face away from the hands is dark.
        let j = ((size / 2 + 12) * size + size / 2) as usize * 4;
        assert!(
            pixels[j] < 60,
            "expected dark face, got {:?}",
            &pixels[j..j + 4]
        );
    }
}
