//! Writes `assets/chronos.ico`, the icon embedded in `chronos.exe`, from the
//! same drawing the window and tray use (`clock_icon_rgba`). Each size is
//! drawn natively rather than scaled, and stored as PNG, which Windows Vista
//! and later read in .ico files.
//!
//! The .ico is committed; run this only after changing the drawing:
//!
//! ```powershell
//! cargo run --example make_icon
//! ```

use std::path::Path;

use chronos::utils::icon::clock_icon_rgba;

/// Small sizes for title bars, Alt+Tab and the taskbar at 100–250% scaling;
/// 256 for Explorer's large and extra-large views.
const SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let images = SIZES
        .iter()
        .map(|&size| png(size, &clock_icon_rgba(size)))
        .collect::<Result<Vec<_>, _>>()?;

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/chronos.ico");
    std::fs::create_dir_all(path.parent().ok_or("no parent folder")?)?;
    let ico = ico(&SIZES, &images);
    std::fs::write(&path, &ico)?;
    println!("wrote {} ({} bytes)", path.display(), ico.len());
    Ok(())
}

fn png(size: u32, rgba: &[u8]) -> Result<Vec<u8>, png::EncodingError> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, size, size);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    encoder.write_header()?.write_image_data(rgba)?;
    Ok(out)
}

/// An .ico file: a 6-byte header, one 16-byte directory entry per image, then
/// the images. A width or height of 0 in an entry means 256.
fn ico(sizes: &[u32], images: &[Vec<u8>]) -> Vec<u8> {
    let count = images.len() as u16;
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type: icon
    out.extend_from_slice(&count.to_le_bytes());

    let mut offset = 6 + 16 * u32::from(count);
    for (&size, image) in sizes.iter().zip(images) {
        let side = if size >= 256 { 0 } else { size as u8 };
        out.extend_from_slice(&[side, side, 0, 0]); // width, height, palette, reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // colour planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(image.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += image.len() as u32;
    }
    for image in images {
        out.extend_from_slice(image);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_points_at_each_image() {
        let images = vec![vec![1, 2, 3], vec![4, 5]];
        let file = ico(&[16, 256], &images);
        assert_eq!(&file[..6], &[0, 0, 1, 0, 2, 0]);
        // First entry: 16 px, 3 bytes at offset 6 + 2 × 16 = 38.
        assert_eq!(file[6], 16);
        assert_eq!(&file[14..22], &[3, 0, 0, 0, 38, 0, 0, 0]);
        // Second entry: 256 stored as 0, 2 bytes at offset 41.
        assert_eq!(file[22], 0);
        assert_eq!(&file[30..38], &[2, 0, 0, 0, 41, 0, 0, 0]);
        assert_eq!(&file[38..], &[1, 2, 3, 4, 5]);
    }
}
