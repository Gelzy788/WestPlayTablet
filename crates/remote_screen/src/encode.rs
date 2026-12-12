//! A frame of the screen (BGRA, as captured) to a JPEG: scaled down to its longer side at most, then encoded.
//! Runs on the encoder's own thread, never the host's.

use image::ExtendedColorType;
use image::codecs::jpeg::JpegEncoder;

/// A frame of the screen as the host read it back: BGRA rows, `stride` bytes apart (colour already times cover: a
/// see-through pixel goes out dark).
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub bgra: Vec<u8>,
}

/// The size a `width × height` frame goes out at: its longer side at most `max_side`, the proportion kept.
pub fn scaled_size(width: u32, height: u32, max_side: u32) -> (u32, u32) {
    let long = width.max(height);
    if long <= max_side || long == 0 {
        return (width, height);
    }
    let scale = f64::from(max_side) / f64::from(long);
    let side = |n: u32| ((f64::from(n) * scale).round() as u32).max(1);
    (side(width), side(height))
}

/// The frame as a JPEG of `quality`, at most `max_side` on its longer side; `rgb` is reused between frames.
pub fn encode(frame: &Frame, max_side: u32, quality: u8, rgb: &mut Vec<u8>) -> Result<Vec<u8>, String> {
    let needed = frame.stride * frame.height.saturating_sub(1) as usize + frame.width as usize * 4;
    if frame.width == 0 || frame.height == 0 || frame.bgra.len() < needed || frame.stride < frame.width as usize * 4 {
        return Err(format!("a frame of {}×{} doesn't fit its {} bytes", frame.width, frame.height, frame.bgra.len()));
    }
    let (width, height) = scaled_size(frame.width, frame.height, max_side);
    scale_to_rgb(frame, width, height, rgb);
    let mut jpeg = Vec::with_capacity(rgb.len() / 8);
    JpegEncoder::new_with_quality(&mut jpeg, quality)
        .encode(rgb, width, height, ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok(jpeg)
}

/// Bilinear weights' fixed point: 8 bits.
const ONE: u32 = 256;

/// For each pixel out along one side, the two pixels in it lies between and the second's weight (0 to [`ONE`]).
fn taps(from: u32, to: u32) -> Vec<(usize, usize, u32)> {
    let ratio = f64::from(from) / f64::from(to);
    (0..to)
        .map(|i| {
            let at = ((f64::from(i) + 0.5) * ratio - 0.5).clamp(0.0, f64::from(from - 1));
            let first = at.floor() as usize;
            let second = (first + 1).min(from as usize - 1);
            (first, second, ((at - first as f64) * f64::from(ONE)).round() as u32)
        })
        .collect()
}

/// The frame scaled to `width × height` (bilinear; the same size: copied), BGRA to RGB, into `rgb`.
fn scale_to_rgb(frame: &Frame, width: u32, height: u32, rgb: &mut Vec<u8>) {
    rgb.clear();
    rgb.reserve(width as usize * height as usize * 3);
    let columns = taps(frame.width, width);
    for (top, bottom, down) in taps(frame.height, height) {
        let upper = &frame.bgra[top * frame.stride..];
        let lower = &frame.bgra[bottom * frame.stride..];
        for &(left, right, across) in &columns {
            for channel in [2, 1, 0] {
                let mix = |row: &[u8]| {
                    let a = u32::from(row[left * 4 + channel]);
                    let b = u32::from(row[right * 4 + channel]);
                    a * (ONE - across) + b * across
                };
                let value = (mix(upper) * (ONE - down) + mix(lower) * down + ONE * ONE / 2) / (ONE * ONE);
                rgb.push(value as u8);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, bgra: [u8; 4]) -> Frame {
        Frame { width, height, stride: width as usize * 4, bgra: bgra.repeat((width * height) as usize) }
    }

    #[test]
    fn the_longer_side_is_brought_down_to_the_limit() {
        assert_eq!(scaled_size(1280, 720, 1024), (1024, 576));
        assert_eq!(scaled_size(720, 1280, 1024), (576, 1024));
        assert_eq!(scaled_size(800, 600, 1024), (800, 600));
        assert_eq!(scaled_size(1280, 793, 1024), (1024, 634));
    }

    #[test]
    fn colours_survive_scaling_bgra_to_rgb() {
        let frame = solid(40, 20, [10, 20, 200, 255]);
        let mut rgb = Vec::new();
        scale_to_rgb(&frame, 32, 16, &mut rgb);
        assert_eq!(rgb.len(), 32 * 16 * 3);
        assert!(rgb.chunks(3).all(|pixel| pixel == [200, 20, 10]));
    }

    #[test]
    fn a_frame_with_padded_rows_scales_from_its_own_pixels() {
        // Each row 8 bytes longer than its pixels, the padding white: none of it shows.
        let (width, height) = (16u32, 8u32);
        let stride = width as usize * 4 + 8;
        let mut bgra = vec![255; stride * height as usize];
        for row in 0..height as usize {
            bgra[row * stride..row * stride + width as usize * 4].fill(0);
        }
        let frame = Frame { width, height, stride, bgra };
        let mut rgb = Vec::new();
        scale_to_rgb(&frame, 8, 4, &mut rgb);
        assert!(rgb.iter().all(|&value| value == 0));
    }

    #[test]
    fn encodes_a_jpeg_of_the_scaled_size() {
        let jpeg = encode(&solid(1280, 720, [0, 128, 255, 255]), 1024, 70, &mut Vec::new()).unwrap();
        assert_eq!(&jpeg[..2], [0xff, 0xd8]);
        let decoded = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (1024, 576));
    }

    #[test]
    fn a_frame_short_of_its_bytes_is_refused() {
        let mut frame = solid(10, 10, [0; 4]);
        frame.bgra.truncate(100);
        assert!(encode(&frame, 1024, 70, &mut Vec::new()).is_err());
    }
}
