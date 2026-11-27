//! CSS colour parsing and interpolation.
//! Accepts `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()/rgba()`, `hsl()/hsla()`,
//! every CSS named colour and `transparent`.

use crate::error::{KaerError, Result};
use std::str::FromStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const BLACK: Rgba = Rgba { r: 0, g: 0, b: 0, a: 255 };
    pub const WHITE: Rgba = Rgba { r: 255, g: 255, b: 255, a: 255 };
    pub const TRANSPARENT: Rgba = Rgba { r: 0, g: 0, b: 0, a: 0 };

    pub fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Rgba { r, g, b, a }
    }

    /// `#rrggbb`, or `#rrggbbaa` when not opaque.
    pub fn to_hex(&self) -> String {
        if self.a == 255 {
            format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
        }
    }

    /// `#rrggbb` ignoring alpha (for SVG `fill` + `fill-opacity`).
    pub fn to_hex_rgb(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    pub fn alpha_f(&self) -> f64 {
        self.a as f64 / 255.0
    }

    pub fn to_f32(&self) -> [f32; 4] {
        [self.r as f32 / 255.0, self.g as f32 / 255.0, self.b as f32 / 255.0, self.a as f32 / 255.0]
    }

    /// Straight-alpha linear interpolation in sRGB space.
    pub fn lerp(self, other: Rgba, t: f64) -> Rgba {
        let t = t.clamp(0.0, 1.0);
        let l = |a: u8, b: u8| -> u8 { (a as f64 + (b as f64 - a as f64) * t).round().clamp(0.0, 255.0) as u8 };
        Rgba { r: l(self.r, other.r), g: l(self.g, other.g), b: l(self.b, other.b), a: l(self.a, other.a) }
    }

    /// Relative luminance 0..1 (for picking readable label colours).
    pub fn luminance(&self) -> f64 {
        fn ch(c: u8) -> f64 {
            let c = c as f64 / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * ch(self.r) + 0.7152 * ch(self.g) + 0.0722 * ch(self.b)
    }
}

/// Parse any CSS colour. Errors carry a hint with accepted forms.
pub fn parse_color(s: &str) -> Result<Rgba> {
    let t = s.trim();
    if t.eq_ignore_ascii_case("transparent") {
        return Ok(Rgba::TRANSPARENT);
    }
    match svgtypes::Color::from_str(t) {
        Ok(c) => Ok(Rgba { r: c.red, g: c.green, b: c.blue, a: c.alpha }),
        Err(_) => Err(KaerError::invalid(format!("\"{s}\" is not a colour"))
            .with_hint("use #rrggbb, #rrggbbaa, rgb(…), hsl(…) or a CSS name like \"tomato\"")),
    }
}

/// True when `s` parses as a colour.
pub fn is_color(s: &str) -> bool {
    parse_color(s).is_ok()
}

/// Normalise any accepted colour string to `#rrggbb[aa]`.
pub fn normalize(s: &str) -> Result<String> {
    parse_color(s).map(|c| c.to_hex())
}

/// Interpolate two colour strings; falls back to `a` when either does not parse.
pub fn lerp_str(a: &str, b: &str, t: f64) -> String {
    match (parse_color(a), parse_color(b)) {
        (Ok(x), Ok(y)) => x.lerp(y, t).to_hex(),
        _ => {
            if t < 1.0 {
                a.to_string()
            } else {
                b.to_string()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_forms() {
        assert_eq!(parse_color("#fff").unwrap(), Rgba::WHITE);
        assert_eq!(parse_color("#00000080").unwrap(), Rgba::new(0, 0, 0, 128));
        assert_eq!(parse_color("tomato").unwrap(), Rgba::new(255, 99, 71, 255));
        assert_eq!(parse_color("rgb(10, 20, 30)").unwrap(), Rgba::new(10, 20, 30, 255));
        assert_eq!(parse_color("transparent").unwrap().a, 0);
        assert!(parse_color("blurple").is_err());
    }

    #[test]
    fn lerps() {
        assert_eq!(lerp_str("#000000", "#ffffff", 0.5), "#808080");
        assert_eq!(Rgba::new(0, 0, 0, 0).lerp(Rgba::WHITE, 1.0), Rgba::WHITE);
    }
}
