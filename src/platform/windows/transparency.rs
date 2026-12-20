//! Transparent rendering for the desktop clock: a DirectComposition surface
//! with premultiplied alpha, drawn with Direct2D and DirectWrite.
//!
//! On the Windows 11 24H2+ desktop, GDI-painted and layered child windows are
//! not composited at all; only DirectComposition content is (measured in Phase
//! 5A, docs/desktop-integration.md §3.2). The surface is cleared to fully
//! transparent (alpha 0) on every draw, so there's no background to get wrong:
//! only the text's own pixels, at the text's own opacity, reach the screen.

use ::windows::Win32::Foundation::{HMODULE, HWND, POINT, RECT};
use ::windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use ::windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory,
    ID2D1DeviceContext, ID2D1Factory1,
};
use ::windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use ::windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use ::windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionAnimation, IDCompositionDevice,
    IDCompositionEffectGroup, IDCompositionRectangleClip, IDCompositionSurface,
    IDCompositionTarget, IDCompositionVisual,
};
use ::windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_METRICS, DWriteCreateFactory, IDWriteFactory,
    IDWriteFontCollection, IDWriteTextLayout,
};
use ::windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use ::windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use ::windows::core::{BOOL, HSTRING, Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

use chronos::settings::{HorizontalAlign, VerticalAlign};

use super::super::{DesktopScene, TextStyle};
use super::desktop_window::PixelRect;
use super::media_panel;
use super::media_window::MediaPanel;

/// Space kept clear around the text, in DIPs (points).
const MARGIN: f32 = 8.0;
/// Gap between the time and date lines, as a fraction of the date size.
const LINE_GAP_FACTOR: f32 = 0.15;
/// Smallest size text is ever shrunk to.
const MIN_FIT_SIZE: f32 = 4.0;
/// Grow back only when there's this much spare room, so proportional fonts
/// don't make the size flicker from second to second.
const GROW_HYSTERESIS: f32 = 1.05;
/// "MusicNote" in Segoe Fluent Icons and Segoe MDL2 Assets.
const MUSIC_NOTE: &str = "\u{EC4F}";
/// How long the media panel takes to open and to close.
pub(super) const PANEL_EXPAND_SECONDS: f64 = 0.22;
pub(super) const PANEL_COLLAPSE_SECONDS: f64 = 0.16;

/// Draws a `DesktopScene` into a window through DirectComposition, and the
/// media indicator into a second window with the same devices.
pub struct Compositor {
    // Field order is drop order: composition objects before the devices.
    surface: Option<SizedSurface>,
    visual: IDCompositionVisual,
    _target: IDCompositionTarget,
    media: Option<MediaLayer>,
    composition: IDCompositionDevice,
    context: ID2D1DeviceContext,
    dwrite: IDWriteFactory,
    _d3d: ID3D11Device,
    /// Current shrink-to-fit factor (see `GROW_HYSTERESIS`).
    fit: f32,
    /// Where the last line (the date, or the time if there's no date) was
    /// drawn, in pixels from the window's top-left.
    last_line: Option<PixelRect>,
    /// Segoe Fluent Icons on Windows 11, Segoe MDL2 Assets on Windows 10.
    icon_font: &'static str,
}

/// The media window's composition: the indicator and the panel, each a visual
/// of its own under one root. The panel's clip and opacity are what the
/// open/close animation changes.
struct MediaLayer {
    indicator: Content,
    panel: Content,
    panel_clip: IDCompositionRectangleClip,
    panel_effect: IDCompositionEffectGroup,
    _root: IDCompositionVisual,
    _target: IDCompositionTarget,
}

struct Content {
    visual: IDCompositionVisual,
    surface: Option<SizedSurface>,
}

struct SizedSurface {
    surface: IDCompositionSurface,
    width: u32,
    height: u32,
}

struct Line {
    layout: IDWriteTextLayout,
    width: f32,
    height: f32,
    rgba: [f32; 4],
}

impl Compositor {
    /// Sets up the devices and binds a composition target to `hwnd`.
    pub fn new(hwnd: HWND) -> Result<Self> {
        // SAFETY: COM object creation; every returned interface is owned and
        // released by drop.
        unsafe {
            // WARP (Direct3D on the CPU) first. Measured in Phase 6 at one redraw a
            // second: 10.7 MB private memory instead of 56.5 MB with the GPU
            // driver, and less CPU. A GPU driver reset (e.g. on resume) also can't
            // take a WARP device away. The GPU is only a fallback.
            let mut created = Err(::windows::core::Error::empty());
            let mut device: Option<ID3D11Device> = None;
            for driver in [D3D_DRIVER_TYPE_WARP, D3D_DRIVER_TYPE_HARDWARE] {
                created = D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    None,
                );
                if created.is_ok() {
                    break;
                }
            }
            created?;
            let d3d = device.ok_or_else(::windows::core::Error::empty)?;
            let dxgi: IDXGIDevice = d3d.cast()?;

            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let context = factory
                .CreateDevice(&dxgi)?
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            // ClearType needs an opaque background; on transparent text it
            // would leave coloured fringes.
            context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let icon_font = icon_font(&dwrite);

            let composition: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = composition.CreateTargetForHwnd(hwnd, true)?;
            let visual = composition.CreateVisual()?;
            target.SetRoot(&visual)?;

            Ok(Self {
                surface: None,
                visual,
                _target: target,
                media: None,
                composition,
                context,
                dwrite,
                _d3d: d3d,
                fit: 1.0,
                last_line: None,
                icon_font,
            })
        }
    }

    /// Draws `scene` into a `width`×`height` pixel surface at `dpi`.
    pub fn draw(
        &mut self,
        width: u32,
        height: u32,
        dpi: f32,
        scene: &DesktopScene<'_>,
    ) -> Result<()> {
        let width = width.max(1);
        let height = height.max(1);
        let scale = dpi / 96.0;
        let (area_w, area_h) = (
            width as f32 / scale - 2.0 * MARGIN,
            height as f32 / scale - 2.0 * MARGIN,
        );

        let natural = self.lay_out(scene, 1.0)?;
        let (block_w, block_h) = block_size(&natural, scene.date.as_ref());
        let wanted = if block_w <= 0.0 || block_h <= 0.0 || area_w <= 0.0 || area_h <= 0.0 {
            1.0
        } else {
            (area_w / block_w).min(area_h / block_h).min(1.0)
        };
        if wanted < self.fit || wanted > self.fit * GROW_HYSTERESIS {
            self.fit = wanted;
        }
        let lines = if self.fit < 1.0 {
            self.lay_out(scene, self.fit)?
        } else {
            natural
        };

        // Where each line goes, in DIPs from the window's top-left.
        let (_, block_h) = block_size(&lines, scene.date.as_ref());
        let mut y = MARGIN + align(scene.valign_fraction(), area_h, block_h);
        let mut origins = Vec::with_capacity(lines.len());
        for (index, line) in lines.iter().enumerate() {
            origins.push((
                MARGIN + align(scene.halign_fraction(), area_w, line.width),
                y,
            ));
            y += line.height;
            if index == 0 {
                y += gap(scene.date.as_ref(), self.fit);
            }
        }
        self.last_line = lines
            .last()
            .zip(origins.last())
            .map(|(line, &(x, y))| PixelRect {
                x: (x * scale).round() as i32,
                y: (y * scale).round() as i32,
                width: (line.width * scale).round() as i32,
                height: (line.height * scale).round() as i32,
            });

        ensure_surface(
            &self.composition,
            &self.visual,
            &mut self.surface,
            width,
            height,
        )?;
        let Some(surface) = &self.surface else {
            return Ok(());
        };
        self.draw_into(&surface.surface, dpi, None, |context| {
            for (line, &(x, y)) in lines.iter().zip(&origins) {
                let [r, g, b, a] = line.rgba;
                // SAFETY: called while the context is drawing.
                unsafe {
                    let brush =
                        context.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None)?;
                    context.DrawTextLayout(
                        Vector2 { X: x, Y: y },
                        &line.layout,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }
            }
            Ok(())
        })
    }

    /// Where the last line (the date, or the time without a date) was drawn,
    /// in pixels from the window's top-left; `None` before the first draw.
    pub fn last_line(&self) -> Option<PixelRect> {
        self.last_line
    }

    /// Binds a second composition target to `hwnd`, the media window: a root
    /// visual holding the indicator and the panel. The panel starts hidden
    /// (fully clipped and transparent).
    pub fn attach_media(&mut self, hwnd: HWND) -> Result<()> {
        // SAFETY: COM calls on owned objects and our own window.
        unsafe {
            let target = self.composition.CreateTargetForHwnd(hwnd, true)?;
            let root = self.composition.CreateVisual()?;
            target.SetRoot(&root)?;
            let indicator = self.composition.CreateVisual()?;
            root.AddVisual(&indicator, true, None)?;
            let panel = self.composition.CreateVisual()?;
            let panel_clip = self.composition.CreateRectangleClip()?;
            let panel_effect = self.composition.CreateEffectGroup()?;
            panel_effect.SetOpacity2(0.0)?;
            panel.SetClip(&panel_clip)?;
            panel.SetEffect(&panel_effect)?;
            root.AddVisual(&panel, true, None)?;
            self.composition.Commit()?;
            self.media = Some(MediaLayer {
                indicator: Content {
                    visual: indicator,
                    surface: None,
                },
                panel: Content {
                    visual: panel,
                    surface: None,
                },
                panel_clip,
                panel_effect,
                _root: root,
                _target: target,
            });
        }
        Ok(())
    }

    /// Releases the media window's target (before its window is destroyed).
    pub fn detach_media(&mut self) {
        self.media = None;
    }

    /// Draws the media indicator: a music-note glyph of `glyph_size` DIPs,
    /// centred in a `side`×`side` pixel square, in `rgba`.
    pub fn draw_indicator(
        &mut self,
        side: u32,
        dpi: f32,
        glyph_size: f32,
        rgba: [f32; 4],
    ) -> Result<()> {
        let side = side.max(1);
        let layout = self.glyph_layout(side as f32 * 96.0 / dpi, glyph_size)?;
        let Some(media) = &mut self.media else {
            return Ok(());
        };
        ensure_surface(
            &self.composition,
            &media.indicator.visual,
            &mut media.indicator.surface,
            side,
            side,
        )?;
        let Some(surface) = self
            .media
            .as_ref()
            .and_then(|m| m.indicator.surface.as_ref())
        else {
            return Ok(());
        };
        let [r, g, b, a] = rgba;
        self.draw_into(&surface.surface, dpi, None, |context| {
            // SAFETY: called while the context is drawing.
            unsafe {
                let brush = context.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None)?;
                context.DrawTextLayout(
                    Vector2 { X: 0.0, Y: 0.0 },
                    &layout,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            Ok(())
        })
    }

    /// Draws the expanded panel into a `width`×`height` pixel surface. Only
    /// needed when its content or size changes: opening and closing just
    /// animate the existing drawing.
    pub fn draw_panel(
        &mut self,
        width: u32,
        height: u32,
        dpi: f32,
        panel: &MediaPanel,
        progress_only: bool,
    ) -> Result<()> {
        let Some(media) = &mut self.media else {
            return Ok(());
        };
        ensure_surface(
            &self.composition,
            &media.panel.visual,
            &mut media.panel.surface,
            width.max(1),
            height.max(1),
        )?;
        let Some(surface) = self.media.as_ref().and_then(|m| m.panel.surface.as_ref()) else {
            return Ok(());
        };
        // Only the slider row changes every second: redraw just that band, so
        // the software renderer fills a sixth of the pixels.
        let update = progress_only.then(|| {
            let (top, bottom) = media_panel::progress_band(panel.scale);
            let pixels = dpi / 96.0;
            RECT {
                left: 0,
                top: (top * pixels).floor() as i32,
                right: width as i32,
                bottom: ((bottom * pixels).ceil() as i32).min(height as i32),
            }
        });
        // SAFETY: `paint` runs inside draw_into's open draw.
        self.draw_into(&surface.surface, dpi, update, |context| unsafe {
            media_panel::paint(context, &self.dwrite, self.icon_font, panel)
        })
    }

    /// Where the indicator and the panel sit inside the media window, in pixels.
    pub fn set_media_offsets(&self, indicator: (i32, i32), panel: (i32, i32)) -> Result<()> {
        let Some(media) = &self.media else {
            return Ok(());
        };
        // SAFETY: COM calls on owned objects.
        unsafe {
            media.indicator.visual.SetOffsetX2(indicator.0 as f32)?;
            media.indicator.visual.SetOffsetY2(indicator.1 as f32)?;
            media.panel.visual.SetOffsetX2(panel.0 as f32)?;
            media.panel.visual.SetOffsetY2(panel.1 as f32)?;
            self.composition.Commit()
        }
    }

    /// Opens or closes the panel (`size` in pixels): its clip grows from the
    /// indicator's side (downward, or upward when the panel is above) while it
    /// fades in, or the reverse. DirectComposition runs the animation, so
    /// Chronos draws nothing per frame. `animate` false (Windows' "Animation
    /// effects" off) switches instantly.
    pub fn show_panel(
        &self,
        expanded: bool,
        size: (f32, f32),
        upward: bool,
        animate: bool,
    ) -> Result<()> {
        let Some(media) = &self.media else {
            return Ok(());
        };
        let (width, height) = size;
        let (from, to, seconds) = if expanded {
            (0.0, 1.0, PANEL_EXPAND_SECONDS)
        } else {
            (1.0, 0.0, PANEL_COLLAPSE_SECONDS)
        };
        let clip = &media.panel_clip;
        // SAFETY: COM calls on owned objects.
        unsafe {
            clip.SetLeft2(0.0)?;
            clip.SetRight2(width)?;
            if animate {
                let reveal = self.ease_out(from * height, to * height, seconds)?;
                if upward {
                    clip.SetBottom2(height)?;
                    let top = self.ease_out((1.0 - from) * height, (1.0 - to) * height, seconds)?;
                    clip.SetTop(&top)?;
                } else {
                    clip.SetTop2(0.0)?;
                    clip.SetBottom(&reveal)?;
                }
                media
                    .panel_effect
                    .SetOpacity(&self.ease_out(from, to, seconds)?)?;
            } else {
                clip.SetTop2(if upward { (1.0 - to) * height } else { 0.0 })?;
                clip.SetBottom2(if upward { height } else { to * height })?;
                media.panel_effect.SetOpacity2(to)?;
            }
            self.composition.Commit()
        }
    }

    /// An ease-out cubic from `from` to `to` over `seconds`:
    /// `from + Δ·(1 − (1 − t)³)`, which is exactly one cubic segment.
    fn ease_out(&self, from: f32, to: f32, seconds: f64) -> Result<IDCompositionAnimation> {
        let delta = to - from;
        let t = seconds as f32;
        // SAFETY: COM calls on an owned object.
        unsafe {
            let animation = self.composition.CreateAnimation()?;
            animation.AddCubic(
                0.0,
                from,
                3.0 * delta / t,
                -3.0 * delta / (t * t),
                delta / (t * t * t),
            )?;
            animation.End(seconds, to)?;
            Ok(animation)
        }
    }

    /// The music-note glyph, centred in a `side`×`side` DIP box.
    fn glyph_layout(&self, side: f32, size: f32) -> Result<IDWriteTextLayout> {
        // SAFETY: plain DirectWrite object creation.
        unsafe {
            let format = self.dwrite.CreateTextFormat(
                &HSTRING::from(self.icon_font),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size.max(MIN_FIT_SIZE),
                &HSTRING::from("en-us"),
            )?;
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let text: Vec<u16> = MUSIC_NOTE.encode_utf16().collect();
            self.dwrite.CreateTextLayout(&text, &format, side, side)
        }
    }

    /// Draws into `surface`, cleared to fully transparent, with the context
    /// in DIPs at `dpi`, then commits. Every Begin/End pair is closed on every
    /// path, including when `paint` fails.
    fn draw_into(
        &self,
        surface: &IDCompositionSurface,
        dpi: f32,
        update: Option<RECT>,
        paint: impl FnOnce(&ID2D1DeviceContext) -> Result<()>,
    ) -> Result<()> {
        // SAFETY: the surface's BeginDraw/EndDraw are paired here, the
        // context's inside `paint_into`; the bitmap wraps the surface only
        // during the draw.
        unsafe {
            let mut offset = POINT::default();
            let target: IDXGISurface =
                surface.BeginDraw(update.as_ref().map(std::ptr::from_ref), &mut offset)?;
            let painted = self.paint_into(&target, offset, dpi, update, paint);
            let ended = surface.EndDraw();
            painted?;
            ended?;
            self.composition.Commit()
        }
    }

    unsafe fn paint_into(
        &self,
        target: &IDXGISurface,
        offset: POINT,
        dpi: f32,
        update: Option<RECT>,
        paint: impl FnOnce(&ID2D1DeviceContext) -> Result<()>,
    ) -> Result<()> {
        let scale = dpi / 96.0;
        // With an update rectangle, `offset` is where its top-left lands.
        let origin = update.map_or((0, 0), |r| (r.left, r.top));
        // SAFETY: called between the surface's BeginDraw and EndDraw.
        unsafe {
            let bitmap = self.context.CreateBitmapFromDxgiSurface(
                target,
                Some(&D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: dpi,
                    dpiY: dpi,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    colorContext: std::mem::ManuallyDrop::new(None),
                }),
            )?;
            self.context.SetTarget(&bitmap);
            self.context.SetDpi(dpi, dpi);
            self.context.BeginDraw();
            // The surface may live at an offset inside a shared atlas.
            self.context.SetTransform(&Matrix3x2::translation(
                (offset.x - origin.0) as f32 / scale,
                (offset.y - origin.1) as f32 / scale,
            ));
            // Only the update rectangle may be touched: clearing or drawing
            // outside it would write over the rest of the surface's atlas.
            if let Some(r) = update {
                self.context.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: r.left as f32 / scale,
                        top: r.top as f32 / scale,
                        right: r.right as f32 / scale,
                        bottom: r.bottom as f32 / scale,
                    },
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
            }
            // Fully transparent: no background at all.
            self.context.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            let painted = paint(&self.context);
            if update.is_some() {
                self.context.PopAxisAlignedClip();
            }
            let ended = self.context.EndDraw(None, None);
            self.context.SetTarget(None);
            painted?;
            ended
        }
    }

    /// Text layouts for the time and (optional) date at `fit` × their size.
    fn lay_out(&self, scene: &DesktopScene<'_>, fit: f32) -> Result<Vec<Line>> {
        let mut lines = vec![self.line(&scene.time, fit)?];
        if let Some(date) = &scene.date {
            lines.push(self.line(date, fit)?);
        }
        Ok(lines)
    }

    fn line(&self, style: &TextStyle<'_>, fit: f32) -> Result<Line> {
        let size = (style.size * fit).floor().max(MIN_FIT_SIZE);
        // SAFETY: plain DirectWrite object creation and queries.
        unsafe {
            let format = self.dwrite.CreateTextFormat(
                &HSTRING::from(style.family),
                None,
                DWRITE_FONT_WEIGHT(i32::from(style.weight)),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                &HSTRING::from("en-us"),
            )?;
            let text: Vec<u16> = style.text.encode_utf16().collect();
            let layout = self
                .dwrite
                .CreateTextLayout(&text, &format, f32::MAX, f32::MAX)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok(Line {
                layout,
                width: metrics.widthIncludingTrailingWhitespace,
                height: metrics.height,
                rgba: style.rgba,
            })
        }
    }
}

/// Makes `slot` a `width`×`height` surface shown by `visual`, unless it
/// already is.
fn ensure_surface(
    composition: &IDCompositionDevice,
    visual: &IDCompositionVisual,
    slot: &mut Option<SizedSurface>,
    width: u32,
    height: u32,
) -> Result<()> {
    if slot
        .as_ref()
        .is_some_and(|s| s.width == width && s.height == height)
    {
        return Ok(());
    }
    // SAFETY: COM calls on owned objects.
    unsafe {
        let surface = composition.CreateSurface(
            width,
            height,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            DXGI_ALPHA_MODE_PREMULTIPLIED,
        )?;
        visual.SetContent(&surface)?;
        *slot = Some(SizedSurface {
            surface,
            width,
            height,
        });
    }
    Ok(())
}

/// The icon font that has the music-note glyph: Segoe Fluent Icons on
/// Windows 11, Segoe MDL2 Assets on Windows 10.
fn icon_font(dwrite: &IDWriteFactory) -> &'static str {
    const FLUENT: &str = "Segoe Fluent Icons";
    let mut collection: Option<IDWriteFontCollection> = None;
    let (mut index, mut exists) = (0u32, BOOL(0));
    // SAFETY: local out-parameters.
    let found = unsafe {
        dwrite
            .GetSystemFontCollection(&mut collection, false)
            .is_ok()
            && collection.is_some_and(|c| {
                c.FindFamilyName(&HSTRING::from(FLUENT), &mut index, &mut exists)
                    .is_ok()
                    && exists.as_bool()
            })
    };
    if found { FLUENT } else { "Segoe MDL2 Assets" }
}

/// Width and height of the time/date block, including the gap between them.
fn block_size(lines: &[Line], date: Option<&TextStyle<'_>>) -> (f32, f32) {
    let width = lines.iter().map(|l| l.width).fold(0.0, f32::max);
    let height: f32 = lines.iter().map(|l| l.height).sum();
    let gap = if lines.len() > 1 { gap(date, 1.0) } else { 0.0 };
    (width, height + gap)
}

fn gap(date: Option<&TextStyle<'_>>, fit: f32) -> f32 {
    date.map_or(0.0, |d| d.size * fit * LINE_GAP_FACTOR)
}

/// Offset of an item of `size` within `space`, for an alignment fraction
/// (0 = start, 0.5 = centre, 1 = end).
fn align(fraction: f32, space: f32, size: f32) -> f32 {
    (space - size) * fraction
}

impl DesktopScene<'_> {
    fn halign_fraction(&self) -> f32 {
        match self.halign {
            HorizontalAlign::Left => 0.0,
            HorizontalAlign::Center => 0.5,
            HorizontalAlign::Right => 1.0,
        }
    }

    fn valign_fraction(&self) -> f32 {
        match self.valign {
            VerticalAlign::Top => 0.0,
            VerticalAlign::Center => 0.5,
            VerticalAlign::Bottom => 1.0,
        }
    }
}
