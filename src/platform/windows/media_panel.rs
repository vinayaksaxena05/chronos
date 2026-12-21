//! Paints the expanded media panel into a Direct2D context set up by the
//! `Compositor` (DIPs, transparent target). Layout in DIPs at `scale` 1.0
//! (the default 18-pt date), everything multiplied by `scale`:
//!
//! ```text
//! ╭──────────────────────────────────────╮   320 × 156, radius 20, padding 12
//! │ ╭──────╮  Title (15, primary)        │
//! │ │  ♪   │  Artist (13, secondary)     │   artwork 64 × 64, radius 8, outlined
//! │ ╰──────╯  App (12, secondary 60%)    │
//! │ 1:24 ━━━━━━━━━━●━━━━━━━━━━━━━━  3:58 │   bar 3 thick, dot radius 6 if seekable;
//! │                                      │   times 12, tabular, 44 wide, at its ends
//! │          (|◀)  ( ▶ )  (▶|)           │   outlined circles: 32 / 40 / 32
//! ╰──────────────────────────────────────╯
//! ```
//!
//! Text colours are chosen to read on the background (see `desktop::panel_text`).

use std::time::Duration;

use ::windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use ::windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT, ID2D1Bitmap1, ID2D1DeviceContext,
};
use ::windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_RANGE, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, IDWriteFactory,
    IDWriteTextLayout,
};
use ::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use ::windows::core::{HSTRING, Result};
use windows_numerics::{Matrix3x2, Vector2};

use chronos::media::{Artwork, MediaButton};

use super::media_window::MediaPanel;

/// The panel's size in DIPs at scale 1.0.
pub const SIZE: (f32, f32) = (320.0, 156.0);
const PAD: f32 = 12.0;
const RADIUS: f32 = 20.0;
const ART: f32 = 64.0;
/// Nested in the panel's corner: its radius less the padding.
const ART_RADIUS: f32 = RADIUS - PAD;
const TEXT_X: f32 = PAD + ART + 12.0;
/// Tops of the title, artist and app rows, spanning the artwork's height
/// (12–76). A missing artist moves the app up a row.
const TEXT_ROWS: [f32; 3] = [16.0, 40.0, 60.0];
/// The slider bar's centre line, one 16-DIP gap below the artwork, with the
/// elapsed and total times at its ends.
const SLIDER_Y: f32 = PAD + ART + 16.0;
const PROGRESS_THICKNESS: f32 = 3.0;
const TIME_WIDTH: f32 = 44.0;
const TIME_GAP: f32 = 8.0;
const BAR_LEFT: f32 = PAD + TIME_WIDTH + TIME_GAP;
const BAR_RIGHT: f32 = SIZE.0 - BAR_LEFT;
const CONTROLS_Y: f32 = SLIDER_Y + 12.0;
const CONTROL: f32 = 32.0;
const MAIN_CONTROL: f32 = 40.0;
const CONTROL_GAP: f32 = 12.0;
/// Outlines of the artwork and the buttons, as the text colour's alpha.
const OUTLINE: f32 = 0.18;
/// The seek slider's dot (radius).
const DOT: f32 = 6.0;
/// How far around the slider's bar a press still grabs it.
const SLIDER_REACH: f32 = 8.0;
/// Half the slider row's height: the times (12-pt text) and the dot fit in it,
/// the artwork (ends at 76) and the buttons (start at 104) don't.
const BAND: f32 = 10.0;
/// The player switcher, "‹ 1/2 ›", at the right end of the app row: an
/// arrow, the count and an arrow, each this wide.
const SWITCH_Y: f32 = TEXT_ROWS[2];
const ARROW: f32 = 20.0;
const COUNT: f32 = 24.0;
const SWITCH_LEFT: f32 = SIZE.0 - PAD - ARROW - COUNT - ARROW;

/// What a point on the panel is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hit {
    Button(MediaButton),
    Slider,
    /// Switch players: -1 back, 1 on.
    Switch(i32),
}

/// What the point (`x`, `y`), in DIPs at scale 1.0 from the panel's
/// top-left, is over.
pub(super) fn hit(x: f32, y: f32) -> Option<Hit> {
    let along = (BAR_LEFT - SLIDER_REACH..=BAR_RIGHT + SLIDER_REACH).contains(&x);
    let reach = PROGRESS_THICKNESS / 2.0 + SLIDER_REACH;
    let across = (SLIDER_Y - reach..=SLIDER_Y + reach).contains(&y);
    if along && across {
        return Some(Hit::Slider);
    }
    if (SWITCH_Y - 4.0..SWITCH_Y + 20.0).contains(&y) {
        if (SWITCH_LEFT..SWITCH_LEFT + ARROW).contains(&x) {
            return Some(Hit::Switch(-1));
        }
        if (SIZE.0 - PAD - ARROW..SIZE.0 - PAD).contains(&x) {
            return Some(Hit::Switch(1));
        }
    }
    control_boxes()
        .into_iter()
        .find(|&(_, left, top, side)| {
            (left..left + side).contains(&x) && (top..top + side).contains(&y)
        })
        .map(|(button, ..)| Hit::Button(button))
}

/// The slider row (bar, dot and times), top and bottom in DIPs at `scale`:
/// all that changes while a track plays. Nothing else is drawn in it.
pub(super) fn progress_band(scale: f32) -> (f32, f32) {
    ((SLIDER_Y - BAND) * scale, (SLIDER_Y + BAND) * scale)
}

/// How far along the slider `x` (as in `hit`) is, 0–1.
pub(super) fn slider_fraction(x: f32) -> f32 {
    ((x - BAR_LEFT) / (BAR_RIGHT - BAR_LEFT)).clamp(0.0, 1.0)
}

/// Each control's square, (button, left, top, side) at scale 1.0: a centred
/// row, the bigger play/pause in the middle.
fn control_boxes() -> [(MediaButton, f32, f32, f32); 3] {
    let row = CONTROL + CONTROL_GAP + MAIN_CONTROL + CONTROL_GAP + CONTROL;
    let previous = (SIZE.0 - row) / 2.0;
    let middle = previous + CONTROL + CONTROL_GAP;
    let next = middle + MAIN_CONTROL + CONTROL_GAP;
    let small_top = CONTROLS_Y + (MAIN_CONTROL - CONTROL) / 2.0;
    [
        (MediaButton::Previous, previous, small_top, CONTROL),
        (MediaButton::PlayPause, middle, CONTROLS_Y, MAIN_CONTROL),
        (MediaButton::Next, next, small_top, CONTROL),
    ]
}

// Segoe Fluent Icons / Segoe MDL2 Assets code points. The controls use the
// solid variants, which read better at 16–20 DIPs than the outlined ones.
const MUSIC_NOTE: &str = "\u{EC4F}";
const PREVIOUS: &str = "\u{F8AC}";
const NEXT: &str = "\u{F8AD}";
const PLAY: &str = "\u{F5B0}";
const PAUSE: &str = "\u{F8AE}";
const CHEVRON_LEFT: &str = "\u{E76B}";
const CHEVRON_RIGHT: &str = "\u{E76C}";

/// Paints `panel` at the context's origin, `SIZE` × `panel.scale` DIPs.
///
/// # Safety
/// The context must be between BeginDraw and EndDraw.
pub(super) unsafe fn paint(
    context: &ID2D1DeviceContext,
    dwrite: &IDWriteFactory,
    icon_font: &str,
    panel: &MediaPanel,
) -> Result<()> {
    let k = panel.scale;
    let (width, height) = (SIZE.0 * k, SIZE.1 * k);
    let text = Text {
        dwrite,
        family: &panel.family,
        weight: panel.weight,
        k,
    };
    let [r, g, b, _] = panel.text_rgba;
    let faint = |alpha: f32| [r, g, b, alpha];

    // SAFETY: the caller guarantees an open draw.
    unsafe {
        let fill = |rect: D2D_RECT_F, radius: f32, rgba: [f32; 4]| -> Result<()> {
            let brush = context.CreateSolidColorBrush(&colour(rgba), None)?;
            context.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect,
                    radiusX: radius,
                    radiusY: radius,
                },
                &brush,
            );
            Ok(())
        };
        let draw = |layout: &IDWriteTextLayout, x: f32, y: f32, rgba: [f32; 4]| -> Result<()> {
            let brush = context.CreateSolidColorBrush(&colour(rgba), None)?;
            context.DrawTextLayout(
                Vector2 { X: x, Y: y },
                layout,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
            Ok(())
        };

        // Background, with a hairline edge so it reads on any wallpaper.
        let whole = rect(0.0, 0.0, width, height);
        fill(whole, RADIUS * k, panel.background_rgba)?;
        let edge = context.CreateSolidColorBrush(&colour(faint(0.08)), None)?;
        context.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: rect(0.5, 0.5, width - 0.5, height - 0.5),
                radiusX: RADIUS * k,
                radiusY: RADIUS * k,
            },
            &edge,
            1.0,
            None,
        );

        // Artwork: the track's cover filling the rounded tile (cropped like a
        // cover, for wide video thumbnails), or a soft tile with a music note.
        let art = PAD * k;
        let tile = rect(art, art, art + ART * k, art + ART * k);
        match &panel.artwork {
            Some(artwork) => {
                let image = bitmap(context, artwork)?;
                let brush = context.CreateBitmapBrush(&image, None, None)?;
                let side = ART * k;
                let scale = side / artwork.width.min(artwork.height).max(1) as f32;
                let (w, h) = (artwork.width as f32 * scale, artwork.height as f32 * scale);
                brush.SetTransform(
                    &(Matrix3x2::scale(scale, scale)
                        * Matrix3x2::translation(art + (side - w) / 2.0, art + (side - h) / 2.0)),
                );
                context.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: tile,
                        radiusX: ART_RADIUS * k,
                        radiusY: ART_RADIUS * k,
                    },
                    &brush,
                );
            }
            None => {
                fill(tile, ART_RADIUS * k, faint(0.08))?;
                let note = text.glyph(icon_font, MUSIC_NOTE, 24.0, ART)?;
                draw(&note, art, art, faint(0.35))?;
            }
        }
        let outline = context.CreateSolidColorBrush(&colour(faint(OUTLINE)), None)?;
        context.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: rect(
                    tile.left + 0.5,
                    tile.top + 0.5,
                    tile.right - 0.5,
                    tile.bottom - 0.5,
                ),
                radiusX: ART_RADIUS * k,
                radiusY: ART_RADIUS * k,
            },
            &outline,
            1.0,
            None,
        );

        // Title, artist, app: one line each, cut with an ellipsis.
        let text_width = SIZE.0 - TEXT_X - PAD;
        let mut rows = TEXT_ROWS.iter();
        for (line, size, rgba) in [
            (Some(panel.title.as_str()), 15.0, panel.text_rgba),
            (panel.artist.as_deref(), 13.0, panel.secondary_rgba),
            (
                Some(panel.app.as_str()),
                12.0,
                dim(panel.secondary_rgba, 0.6),
            ),
        ] {
            let (Some(line), Some(&y)) = (line, rows.as_slice().first()) else {
                continue;
            };
            rows.next();
            // The switcher takes the right end of the last row.
            let width = if panel.switcher.is_some() && y == SWITCH_Y {
                SWITCH_LEFT - 8.0 - TEXT_X
            } else {
                text_width
            };
            let layout = text.line(line, size, width, DWRITE_TEXT_ALIGNMENT_LEADING, false)?;
            draw(&layout, TEXT_X * k, y * k, rgba)?;
        }

        // "‹ 1/2 ›" when more than one player is active.
        if let Some((number, count)) = panel.switcher {
            for (glyph, left) in [
                (CHEVRON_LEFT, SWITCH_LEFT),
                (CHEVRON_RIGHT, SIZE.0 - PAD - ARROW),
            ] {
                let layout = text.glyph(icon_font, glyph, 10.0, ARROW)?;
                draw(
                    &layout,
                    left * k,
                    (SWITCH_Y - 2.0) * k,
                    panel.secondary_rgba,
                )?;
            }
            let label = text.line(
                &format!("{number}/{count}"),
                12.0,
                COUNT,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                true,
            )?;
            draw(
                &label,
                (SWITCH_LEFT + ARROW) * k,
                SWITCH_Y * k,
                panel.secondary_rgba,
            )?;
        }

        // Progress: only when the duration is known.
        if let Some((position, duration)) = panel.progress {
            let half = PROGRESS_THICKNESS / 2.0;
            let track = rect(
                BAR_LEFT * k,
                (SLIDER_Y - half) * k,
                BAR_RIGHT * k,
                (SLIDER_Y + half) * k,
            );
            fill(track, PROGRESS_THICKNESS * k / 2.0, faint(0.2))?;
            let done = fraction(position, duration);
            if done > 0.0 {
                let filled = D2D_RECT_F {
                    right: track.left + (track.right - track.left) * done,
                    ..track
                };
                fill(filled, PROGRESS_THICKNESS * k / 2.0, faint(0.8))?;
            }
            if panel.seekable {
                let brush = context.CreateSolidColorBrush(&colour(panel.text_rgba), None)?;
                context.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: track.left + (track.right - track.left) * done,
                            Y: (track.top + track.bottom) / 2.0,
                        },
                        radiusX: DOT * k,
                        radiusY: DOT * k,
                    },
                    &brush,
                );
            }
            // The times sit at the bar's ends, centred on its line.
            for (time, align, left) in [
                (position, DWRITE_TEXT_ALIGNMENT_LEADING, PAD),
                (
                    duration,
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                    BAR_RIGHT + TIME_GAP,
                ),
            ] {
                let layout = text.line(&clock_time(time), 12.0, TIME_WIDTH, align, true)?;
                let mut metrics = Default::default();
                layout.GetMetrics(&mut metrics)?;
                let top = SLIDER_Y * k - metrics.height / 2.0;
                draw(&layout, left * k, top, panel.secondary_rgba)?;
            }
        }

        // Controls, centred: previous, play/pause, next; faint when the app
        // doesn't allow them.
        let middle = if panel.playing { PAUSE } else { PLAY };
        for ((button, left, top, side), enabled) in control_boxes().into_iter().zip(panel.buttons) {
            let (glyph, glyph_size) = match button {
                MediaButton::Previous => (PREVIOUS, 16.0),
                MediaButton::PlayPause => (middle, 20.0),
                MediaButton::Next => (NEXT, 16.0),
            };
            let (rgba, ring) = if enabled {
                (panel.text_rgba, OUTLINE)
            } else {
                (dim(panel.text_rgba, 0.3), OUTLINE * 0.5)
            };
            let brush = context.CreateSolidColorBrush(&colour(faint(ring)), None)?;
            let radius = (side * k - 1.0) / 2.0;
            context.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        X: (left + side / 2.0) * k,
                        Y: (top + side / 2.0) * k,
                    },
                    radiusX: radius,
                    radiusY: radius,
                },
                &brush,
                1.0,
                None,
            );
            let layout = text.glyph(icon_font, glyph, glyph_size, side)?;
            draw(&layout, left * k, top * k, rgba)?;
        }
    }
    Ok(())
}

/// A Direct2D bitmap of `artwork`, at 96 DPI so one pixel is one DIP.
///
/// # Safety
/// The context must be usable (any time between its creation and release).
pub(super) unsafe fn bitmap(
    context: &ID2D1DeviceContext,
    artwork: &Artwork,
) -> Result<ID2D1Bitmap1> {
    // SAFETY: the pixels are width × height × 4 bytes of premultiplied BGRA
    // (from WIC) and are copied by Direct2D.
    unsafe {
        context.CreateBitmap(
            D2D_SIZE_U {
                width: artwork.width,
                height: artwork.height,
            },
            Some(artwork.pixels.as_ptr().cast()),
            artwork.width * 4,
            &D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                colorContext: std::mem::ManuallyDrop::new(None),
            },
        )
    }
}

/// Text layouts at the panel's scale.
struct Text<'a> {
    dwrite: &'a IDWriteFactory,
    family: &'a str,
    weight: u16,
    k: f32,
}

impl Text<'_> {
    /// One line of `size`-DIP text, at most `width` DIPs wide, cut with an
    /// ellipsis when longer.
    fn line(
        &self,
        text: &str,
        size: f32,
        width: f32,
        align: DWRITE_TEXT_ALIGNMENT,
        tabular: bool,
    ) -> Result<IDWriteTextLayout> {
        // SAFETY: plain DirectWrite object creation.
        unsafe {
            let format = self.dwrite.CreateTextFormat(
                &HSTRING::from(self.family),
                None,
                DWRITE_FONT_WEIGHT(i32::from(self.weight)),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size * self.k,
                &HSTRING::from("en-us"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            format.SetTextAlignment(align)?;
            let ellipsis = self.dwrite.CreateEllipsisTrimmingSign(&format)?;
            format.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                },
                &ellipsis,
            )?;
            let wide: Vec<u16> = text.encode_utf16().collect();
            let layout = self.dwrite.CreateTextLayout(
                &wide,
                &format,
                width * self.k,
                size * 2.0 * self.k,
            )?;
            if tabular {
                // Equal-width digits, so counting times don't shift sideways.
                let typography = self.dwrite.CreateTypography()?;
                typography.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                })?;
                layout.SetTypography(
                    &typography,
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: wide.len() as u32,
                    },
                )?;
            }
            Ok(layout)
        }
    }

    /// An icon-font glyph of `size` DIPs, centred in a `square`-DIP box.
    fn glyph(&self, font: &str, glyph: &str, size: f32, square: f32) -> Result<IDWriteTextLayout> {
        // SAFETY: plain DirectWrite object creation.
        unsafe {
            let format = self.dwrite.CreateTextFormat(
                &HSTRING::from(font),
                None,
                DWRITE_FONT_WEIGHT(400),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size * self.k,
                &HSTRING::from("en-us"),
            )?;
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let wide: Vec<u16> = glyph.encode_utf16().collect();
            self.dwrite
                .CreateTextLayout(&wide, &format, square * self.k, square * self.k)
        }
    }
}

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

fn colour([r, g, b, a]: [f32; 4]) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

fn dim([r, g, b, a]: [f32; 4], factor: f32) -> [f32; 4] {
    [r, g, b, a * factor]
}

/// How much of the track has played, 0–1; 0 for a zero or unknown duration.
fn fraction(position: Duration, duration: Duration) -> f32 {
    if duration.is_zero() {
        0.0
    } else {
        (position.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
    }
}

/// `m:ss`, or `h:mm:ss` from an hour up.
fn clock_time(time: Duration) -> String {
    let seconds = time.as_secs();
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_like_a_player() {
        assert_eq!(clock_time(Duration::from_secs(0)), "0:00");
        assert_eq!(clock_time(Duration::from_secs(84)), "1:24");
        assert_eq!(clock_time(Duration::from_secs(3599)), "59:59");
        assert_eq!(clock_time(Duration::from_secs(3600)), "1:00:00");
        assert_eq!(clock_time(Duration::from_secs(4384)), "1:13:04");
    }

    #[test]
    fn progress_is_clamped_and_safe_with_zero_duration() {
        assert_eq!(
            fraction(Duration::from_secs(60), Duration::from_secs(240)),
            0.25
        );
        assert_eq!(
            fraction(Duration::from_secs(300), Duration::from_secs(240)),
            1.0
        );
        assert_eq!(fraction(Duration::from_secs(5), Duration::ZERO), 0.0);
    }

    #[test]
    fn the_progress_band_holds_the_slider_row_and_nothing_else() {
        // Only this band is redrawn each second, so anything else in it would go stale.
        let (top, bottom) = progress_band(1.0);
        assert!(top > PAD + ART, "overlaps the artwork");
        assert!(top > SWITCH_Y + 16.0, "overlaps the app row and switcher");
        assert!(bottom < CONTROLS_Y, "overlaps the buttons");
        assert!(
            top <= SLIDER_Y - DOT && bottom >= SLIDER_Y + DOT,
            "cuts the dot"
        );
        assert!(
            top <= SLIDER_Y - 8.0 && bottom >= SLIDER_Y + 8.0,
            "cuts the times"
        );
        assert_eq!(progress_band(2.0), (top * 2.0, bottom * 2.0));
    }

    #[test]
    fn clicks_land_on_what_is_drawn() {
        for (button, left, top, side) in control_boxes() {
            let centre = (left + side / 2.0, top + side / 2.0);
            assert_eq!(hit(centre.0, centre.1), Some(Hit::Button(button)));
        }
        // Between two buttons, and the artwork: nothing.
        let [(_, left, top, side), ..] = control_boxes();
        assert_eq!(hit(left + side + CONTROL_GAP / 2.0, top + side / 2.0), None);
        assert_eq!(hit(PAD + 8.0, PAD + 8.0), None);
        // The slider grabs a little around its bar, end to end.
        assert_eq!(hit(BAR_LEFT - 4.0, SLIDER_Y + 1.0), Some(Hit::Slider));
        assert_eq!(hit(BAR_RIGHT + 4.0, SLIDER_Y - 6.0), Some(Hit::Slider));
        assert_eq!(hit(SIZE.0 / 2.0, SLIDER_Y - SLIDER_REACH - 2.0), None);
        assert_eq!(slider_fraction(BAR_LEFT), 0.0);
        assert_eq!(slider_fraction(SIZE.0 / 2.0), 0.5);
        assert_eq!(slider_fraction(-50.0), 0.0);
        assert_eq!(slider_fraction(SIZE.0 + 50.0), 1.0);
        // The switcher's arrows, at the end of the app row; the count between them isn't one.
        let middle = SWITCH_Y + 8.0;
        assert_eq!(
            hit(SWITCH_LEFT + ARROW / 2.0, middle),
            Some(Hit::Switch(-1))
        );
        assert_eq!(
            hit(SIZE.0 - PAD - ARROW / 2.0, middle),
            Some(Hit::Switch(1))
        );
        assert_eq!(hit(SWITCH_LEFT + ARROW + COUNT / 2.0, middle), None);
    }
}
