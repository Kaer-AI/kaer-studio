//! Small images: thumbnails for the assistant panel (≤ 256 px) and
//! model-sized copies of external tool images (≤ 768 px).

use base64::Engine as _;
use image::{DynamicImage, ImageFormat};
use std::io::Cursor;

/// Longest edge of thumbnails in `assistant` events and thread display.
pub(crate) const THUMB_PX: u32 = 256;

/// An encoded image that fits a size.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fitted {
    pub mime: String,
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl Fitted {
    /// `{mime, data}` (base64) for events and display JSON.
    pub(crate) fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "mime": self.mime, "data": base64::engine::general_purpose::STANDARD.encode(&self.bytes) })
    }
}

fn mime_of(format: ImageFormat) -> Option<&'static str> {
    match format {
        ImageFormat::Png => Some("image/png"),
        ImageFormat::Jpeg => Some("image/jpeg"),
        ImageFormat::WebP => Some("image/webp"),
        ImageFormat::Gif => Some("image/gif"),
        _ => None,
    }
}

/// `bytes` decoded and shrunk so the longest edge is at most `max` px.
/// Images already small enough keep their bytes when the format is one every
/// client shows (PNG, JPEG, WebP, GIF); others are re-encoded (PNG when the
/// image has alpha, else JPEG). `None` when the bytes are not a readable image.
pub(crate) fn fit(bytes: &[u8], max: u32) -> Option<Fitted> {
    let format = image::guess_format(bytes).ok()?;
    let img = image::load_from_memory_with_format(bytes, format).ok()?;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return None;
    }
    if w.max(h) <= max {
        if let Some(mime) = mime_of(format) {
            return Some(Fitted { mime: mime.to_string(), bytes: bytes.to_vec(), width: w, height: h });
        }
    }
    let small = if w.max(h) > max { img.thumbnail(max, max) } else { img };
    encode(&small)
}

fn encode(img: &DynamicImage) -> Option<Fitted> {
    let mut out = Vec::new();
    let (mime, format, img) = if img.color().has_alpha() {
        ("image/png", ImageFormat::Png, img.clone())
    } else {
        ("image/jpeg", ImageFormat::Jpeg, DynamicImage::ImageRgb8(img.to_rgb8()))
    };
    img.write_to(&mut Cursor::new(&mut out), format).ok()?;
    Some(Fitted { mime: mime.to_string(), bytes: out, width: img.width(), height: img.height() })
}

/// A thumbnail as `{mime, data}`.
pub(crate) fn thumb_json(bytes: &[u8]) -> Option<serde_json::Value> {
    fit(bytes, THUMB_PX).map(|f| f.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = DynamicImage::ImageRgba8(RgbaImage::from_pixel(w, h, Rgba([200, 30, 30, 255])));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn small_images_pass_through_and_big_ones_shrink() {
        let small = png(40, 20);
        let f = fit(&small, 256).unwrap();
        assert_eq!((f.width, f.height, f.bytes.len()), (40, 20, small.len()));
        let big = fit(&png(1000, 500), 256).unwrap();
        assert_eq!((big.width, big.height), (256, 128));
        assert_eq!(big.mime, "image/png");
        assert!(fit(b"not an image", 256).is_none());
        assert!(thumb_json(&small).unwrap()["data"].as_str().unwrap().len() > 10);
    }
}
