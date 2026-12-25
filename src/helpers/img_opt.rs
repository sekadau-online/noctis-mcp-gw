use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use std::io::Cursor;

/// Hasil gambar terkompresi siap dikirim sebagai MCP image block.
#[derive(Debug, Clone)]
pub struct OptimizedImage {
    pub mime_type: &'static str,
    pub base64_data: String,
    pub width: u32,
    pub height: u32,
    pub raw_bytes: usize,
}

/// Resize (bila lebar > `max_width`) dan kompres gambar PNG/JPEG ke JPEG ringan hemat token.
pub fn optimize_to_jpeg(
    input_bytes: &[u8],
    max_width: u32,
    quality: u8,
) -> Result<OptimizedImage, String> {
    let img = image::load_from_memory(input_bytes)
        .map_err(|e| format!("gagal decode gambar screenshot: {e}"))?;
    let resized = if img.width() > max_width && max_width >= 160 {
        let new_h = ((img.height() as f64) * (max_width as f64 / img.width() as f64))
            .round()
            .max(1.0) as u32;
        img.resize(max_width, new_h, FilterType::Triangle)
    } else {
        img
    };
    let rgb = resized.to_rgb8();
    let (width, height) = rgb.dimensions();
    let mut out = Cursor::new(Vec::new());
    let mut enc = JpegEncoder::new_with_quality(&mut out, quality.clamp(40, 95));
    enc.encode(rgb.as_raw(), width, height, image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("gagal encode JPEG: {e}"))?;
    let bytes = out.into_inner();
    let raw_bytes = bytes.len();
    Ok(OptimizedImage {
        mime_type: "image/jpeg",
        base64_data: STANDARD.encode(&bytes),
        width,
        height,
        raw_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};

    #[test]
    fn downscales_large_png_to_compact_jpeg() {
        let img: ImageBuffer<Rgb<u8>, Vec<u8>> =
            ImageBuffer::from_fn(1600, 900, |x, y| Rgb([(x % 255) as u8, (y % 255) as u8, 40]));
        let mut png = Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let opt = optimize_to_jpeg(&png.into_inner(), 800, 72).unwrap();
        assert_eq!(opt.mime_type, "image/jpeg");
        assert_eq!(opt.width, 800);
        assert_eq!(opt.height, 450);
        assert!(opt.raw_bytes > 0 && !opt.base64_data.is_empty());
    }
}
