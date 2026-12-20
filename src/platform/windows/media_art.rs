//! Decodes album art for the media panel with WIC (Windows
//! Imaging Component), on the media worker's thread. The results are small
//! premultiplied-BGRA images, ready for Direct2D: no image crates, and no
//! decoding on the UI thread.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use ::windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use ::windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use ::windows::core::Interface;

use chronos::media::Artwork;

/// Shorter side kept for album art: the tile is 64 DIPs, so this covers 300%
/// scaling. About 150 KB per image.
pub const ART_SIZE: u32 = 192;
/// Thumbnails larger than this aren't decoded (a guard, not a real limit:
/// players send 30–200 KB).
pub const MAX_BYTES: u64 = 4 * 1024 * 1024;

/// A WIC factory; one per worker thread.
pub struct Decoder {
    factory: IWICImagingFactory,
}

impl Decoder {
    /// `None` if WIC isn't available; media then just shows no images.
    pub fn new() -> Option<Self> {
        // SAFETY: standard COM creation on a thread with COM initialised.
        let factory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) };
        factory.ok().map(|factory| Self { factory })
    }

    /// Decodes an image file held in memory (PNG, JPEG, …), scaled so its
    /// shorter side is at most `ART_SIZE`. `None` for anything it can't read.
    pub fn image(&self, bytes: &[u8], key: String) -> Option<Artwork> {
        if bytes.is_empty() || bytes.len() as u64 > MAX_BYTES {
            return None;
        }
        // SAFETY: WIC calls on owned objects; `bytes` outlives the stream,
        // which is only read before this function returns.
        unsafe {
            let stream = self.factory.CreateStream().ok()?;
            stream.InitializeFromMemory(bytes).ok()?;
            let decoder = self
                .factory
                .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
                .ok()?;
            let frame = decoder.GetFrame(0).ok()?;
            let (mut width, mut height) = (0, 0);
            frame.GetSize(&mut width, &mut height).ok()?;
            let (width, height) = fit(width, height, ART_SIZE)?;
            let scaler = self.factory.CreateBitmapScaler().ok()?;
            scaler
                .Initialize(&frame, width, height, WICBitmapInterpolationModeFant)
                .ok()?;
            self.pixels(&scaler.cast().ok()?, width, height, key)
        }
    }

    /// `source` as premultiplied BGRA.
    unsafe fn pixels(
        &self,
        source: &IWICBitmapSource,
        width: u32,
        height: u32,
        key: String,
    ) -> Option<Artwork> {
        let stride = width.checked_mul(4)?;
        let length = usize::try_from(u64::from(stride) * u64::from(height)).ok()?;
        let mut pixels = vec![0u8; length];
        // SAFETY: WIC calls on owned objects; `pixels` is exactly
        // stride × height bytes.
        unsafe {
            let converter = self.factory.CreateFormatConverter().ok()?;
            converter
                .Initialize(
                    source,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .ok()?;
            converter
                .CopyPixels(std::ptr::null(), stride, &mut pixels)
                .ok()?;
        }
        Some(Artwork {
            key,
            width,
            height,
            pixels,
        })
    }
}

/// The size to decode `width`×`height` at: shorter side at most `limit`,
/// aspect kept, never enlarged, longer side at most twice `limit` (a very
/// wide image is cropped when drawn anyway). `None` for an empty image.
pub fn fit(width: u32, height: u32, limit: u32) -> Option<(u32, u32)> {
    if width == 0 || height == 0 {
        return None;
    }
    let scale = (f64::from(limit) / f64::from(width.min(height))).min(1.0);
    let side = |length: u32| ((f64::from(length) * scale).round() as u32).clamp(1, limit * 2);
    Some((side(width), side(height)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    #[test]
    fn decode_sizes_keep_the_aspect_and_never_enlarge() {
        assert_eq!(fit(640, 640, 192), Some((192, 192)));
        assert_eq!(fit(1280, 720, 192), Some((341, 192)));
        assert_eq!(fit(64, 64, 192), Some((64, 64)));
        assert_eq!(fit(5000, 100, 192), Some((384, 100)));
        assert_eq!(fit(0, 10, 192), None);
    }

    /// A real PNG through WIC, as the worker does it.
    #[test]
    fn decodes_a_png_to_premultiplied_bgra() {
        // SAFETY: COM for this test thread.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let Some(decoder) = Decoder::new() else {
            return; // no WIC on this machine
        };
        // 300×200, opaque red.
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 300, 200);
            encoder.set_color(png::ColorType::Rgba);
            let red: Vec<u8> = [255u8, 0, 0, 255].repeat(300 * 200);
            if let Ok(mut writer) = encoder.write_header() {
                let _ = writer.write_image_data(&red);
            }
        }
        let art = decoder.image(&png, "test".to_owned());
        let Some(art) = art else {
            unreachable!("WIC couldn't decode a valid PNG");
        };
        assert_eq!((art.width, art.height), (288, 192));
        assert_eq!(art.pixels.len(), 288 * 192 * 4);
        // Premultiplied BGRA: blue 0, green 0, red 255, alpha 255.
        assert_eq!(art.pixels.get(..4), Some(&[0u8, 0, 255, 255][..]));
        assert!(decoder.image(b"not an image", "bad".to_owned()).is_none());
        assert!(decoder.image(&[], "empty".to_owned()).is_none());
    }
}
