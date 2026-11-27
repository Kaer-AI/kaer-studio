//! Shared test helpers: synthetic frame sources.

#![allow(dead_code)]

use image::{Rgba, RgbaImage};
use kaer_core::Result;
use kaer_export::FrameSource;

/// Coloured frames with a moving white square; frame `i` has a background
/// whose red channel encodes `i` so tests can tell frames apart.
pub struct Squares {
    pub len: u32,
    pub fps: f64,
    pub w: u32,
    pub h: u32,
    pub transparent: bool,
}

impl Squares {
    pub fn new(len: u32, fps: f64, w: u32, h: u32) -> Self {
        Squares { len, fps, w, h, transparent: false }
    }
}

/// Red channel used to tag frame `i`.
pub fn tag(i: u32) -> u8 {
    ((i * 7) % 250) as u8
}

impl FrameSource for Squares {
    fn len(&self) -> u32 {
        self.len
    }
    fn fps(&self) -> f64 {
        self.fps
    }
    fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }
    fn render(&self, index: u32) -> Result<RgbaImage> {
        let bg = if self.transparent { Rgba([0, 0, 0, 0]) } else { Rgba([tag(index), 40, 200 - (index % 100) as u8, 255]) };
        let mut img = RgbaImage::from_pixel(self.w, self.h, bg);
        let side = (self.h / 4).max(1);
        let x0 = (index * 3) % self.w.saturating_sub(side).max(1);
        let y0 = self.h / 3;
        for y in y0..(y0 + side).min(self.h) {
            for x in x0..(x0 + side).min(self.w) {
                img.put_pixel(x, y, Rgba([255, 255, 255, 255]));
            }
        }
        Ok(img)
    }
}

/// Solid frames of one colour.
pub struct Solid {
    pub len: u32,
    pub fps: f64,
    pub size: (u32, u32),
    pub color: [u8; 4],
}

impl FrameSource for Solid {
    fn len(&self) -> u32 {
        self.len
    }
    fn fps(&self) -> f64 {
        self.fps
    }
    fn size(&self) -> (u32, u32) {
        self.size
    }
    fn render(&self, _index: u32) -> Result<RgbaImage> {
        Ok(RgbaImage::from_pixel(self.size.0, self.size.1, Rgba(self.color)))
    }
}

/// Frames whose pixel (0,0) encodes the index in r,g (for order checks).
pub struct Indexed {
    pub len: u32,
    pub fps: f64,
    pub size: (u32, u32),
}

pub fn decode_index(img: &RgbaImage) -> u32 {
    let p = img.get_pixel(0, 0).0;
    p[0] as u32 | ((p[1] as u32) << 8)
}

impl FrameSource for Indexed {
    fn len(&self) -> u32 {
        self.len
    }
    fn fps(&self) -> f64 {
        self.fps
    }
    fn size(&self) -> (u32, u32) {
        self.size
    }
    fn render(&self, index: u32) -> Result<RgbaImage> {
        // Uneven work so parallel renders finish out of order.
        let spin = ((index * 7919) % 13) as u64;
        std::thread::sleep(std::time::Duration::from_micros(200 * spin));
        Ok(RgbaImage::from_pixel(self.size.0, self.size.1, Rgba([(index & 0xff) as u8, (index >> 8) as u8, 0, 255])))
    }
}
