//! Transparent rendering for the desktop clock: a DirectComposition surface
//! with premultiplied alpha, drawn with Direct2D and DirectWrite.
//!
//! On the Windows 11 24H2+ desktop, GDI-painted and layered child windows are
//! not composited at all; only DirectComposition content is (measured in Phase
//! 5A, docs/desktop-integration.md §3.2). The surface is cleared to fully
//! transparent (alpha 0) on every draw, so there's no background to get wrong:
//! only the text's own pixels, at the text's own opacity, reach the screen.

use ::windows::Win32::Foundation::{HMODULE, HWND, POINT};
use ::windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use ::windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory,
    ID2D1DeviceContext, ID2D1Factory1,
};
use ::windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use ::windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use ::windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionSurface, IDCompositionTarget,
    IDCompositionVisual,
};
use ::windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_TEXT_METRICS, DWriteCreateFactory, IDWriteFactory,
    IDWriteTextLayout,
};
use ::windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use ::windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use ::windows::core::{HSTRING, Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

use chronos::settings::{HorizontalAlign, VerticalAlign};

use super::super::{DesktopScene, TextStyle};

/// Space kept clear around the text, in DIPs (points).
const MARGIN: f32 = 8.0;
/// Gap between the time and date lines, as a fraction of the date size.
const LINE_GAP_FACTOR: f32 = 0.15;
/// Smallest size text is ever shrunk to.
const MIN_FIT_SIZE: f32 = 4.0;
/// Grow back only when there's this much spare room, so proportional fonts
/// don't make the size flicker from second to second.
const GROW_HYSTERESIS: f32 = 1.05;

/// Draws a `DesktopScene` into a window through DirectComposition.
pub struct Compositor {
    // Field order is drop order: composition objects before the devices.
    surface: Option<SizedSurface>,
    visual: IDCompositionVisual,
    _target: IDCompositionTarget,
    composition: IDCompositionDevice,
    context: ID2D1DeviceContext,
    dwrite: IDWriteFactory,
    _d3d: ID3D11Device,
    /// Current shrink-to-fit factor (see `GROW_HYSTERESIS`).
    fit: f32,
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

            let composition: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = composition.CreateTargetForHwnd(hwnd, true)?;
            let visual = composition.CreateVisual()?;
            target.SetRoot(&visual)?;

            Ok(Self {
                surface: None,
                visual,
                _target: target,
                composition,
                context,
                dwrite,
                _d3d: d3d,
                fit: 1.0,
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

        self.ensure_surface(width, height)?;
        let Some(surface) = &self.surface else {
            return Ok(());
        };

        // SAFETY: BeginDraw/EndDraw are paired on every path (`?` after
        // BeginDraw only happens inside `paint`, whose errors still reach
        // EndDraw below). The bitmap wraps the surface only during the draw.
        unsafe {
            let mut offset = POINT::default();
            let dxgi_surface: IDXGISurface = surface.surface.BeginDraw(None, &mut offset)?;
            let painted = self.paint(&dxgi_surface, offset, dpi, (area_w, area_h), scene, &lines);
            let ended = surface.surface.EndDraw();
            painted?;
            ended?;
            self.composition.Commit()
        }
    }

    unsafe fn paint(
        &self,
        target: &IDXGISurface,
        offset: POINT,
        dpi: f32,
        area: (f32, f32),
        scene: &DesktopScene<'_>,
        lines: &[Line],
    ) -> Result<()> {
        let scale = dpi / 96.0;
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
                offset.x as f32 / scale,
                offset.y as f32 / scale,
            ));
            // Fully transparent: no background at all.
            self.context.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            let (_, block_h) = block_size(lines, scene.date.as_ref());
            let top = MARGIN + align(scene.valign_fraction(), area.1, block_h);
            let mut y = top;
            for (index, line) in lines.iter().enumerate() {
                let x = MARGIN + align(scene.halign_fraction(), area.0, line.width);
                let [r, g, b, a] = line.rgba;
                let brush = self
                    .context
                    .CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None)?;
                self.context.DrawTextLayout(
                    Vector2 { X: x, Y: y },
                    &line.layout,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                y += line.height;
                if index == 0 {
                    y += gap(scene.date.as_ref(), self.fit);
                }
            }

            let ended = self.context.EndDraw(None, None);
            self.context.SetTarget(None);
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

    fn ensure_surface(&mut self, width: u32, height: u32) -> Result<()> {
        if self
            .surface
            .as_ref()
            .is_some_and(|s| s.width == width && s.height == height)
        {
            return Ok(());
        }
        // SAFETY: COM calls on owned objects.
        unsafe {
            let surface = self.composition.CreateSurface(
                width,
                height,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_ALPHA_MODE_PREMULTIPLIED,
            )?;
            self.visual.SetContent(&surface)?;
            self.surface = Some(SizedSurface {
                surface,
                width,
                height,
            });
        }
        Ok(())
    }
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
