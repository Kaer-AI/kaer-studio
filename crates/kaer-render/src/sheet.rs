//! Contact sheets (many frames in one labelled image, cheap for agents to view)
//! and onion skins (neighbouring frames ghosted around the current one).

use crate::raster::{check_size, NoAssets, Renderer};
use crate::svg::esc;
use image::RgbaImage;
use kaer_core::geom::fmt_num;
use kaer_core::{KaerError, Result};

/// Space between cells and around the sheet, px.
const GUTTER: u32 = 4;
/// Neutral dark grey behind the frames.
const SHEET_BG: &str = "#2b2b2b";
/// Label text colour (readable on the sheet background).
const LABEL_FG: &str = "#e6e6e9";
/// Opacity of onion-skin ghosts.
const GHOST_OPACITY: f32 = 0.35;
/// Ghost tint of the previous frame (red) and the next frame (green).
const PREV_TINT: [u8; 3] = [235, 40, 40];
const NEXT_TINT: [u8; 3] = [30, 180, 60];

/// Tile `frames` (label, image) into a sheet with `columns` columns (0 = about
/// square) and a small label above each frame. Cells are as large as the
/// largest frame; smaller frames are centred. Labels are drawn by the renderer
/// so they use the same fonts as scene text.
pub fn contact_sheet(renderer: &Renderer, frames: &[(String, RgbaImage)], columns: u32) -> Result<RgbaImage> {
    if frames.is_empty() {
        return Err(KaerError::invalid("a contact sheet needs at least one frame").with_hint("pass frames, e.g. [0, 12, 24]"));
    }
    let n = frames.len() as u32;
    let cols = if columns == 0 { (n as f64).sqrt().ceil() as u32 } else { columns.min(n) }.max(1);
    let rows = n.div_ceil(cols);
    let cw = frames.iter().map(|(_, f)| f.width()).max().unwrap_or(0);
    let ch = frames.iter().map(|(_, f)| f.height()).max().unwrap_or(0);
    if cw == 0 || ch == 0 {
        return Err(KaerError::invalid("contact sheet frames are empty (0 px)").with_hint("render frames with a size of at least 1 px"));
    }
    let font = (cw as f64 / 18.0).clamp(11.0, 22.0);
    let label_h = (font * 1.5).ceil() as u32;
    let sheet_w = (GUTTER as u64 + cols as u64 * (cw as u64 + GUTTER as u64)).min(u32::MAX as u64) as u32;
    let sheet_h = (GUTTER as u64 + rows as u64 * (label_h as u64 + ch as u64 + GUTTER as u64)).min(u32::MAX as u64) as u32;
    check_size(sheet_w, sheet_h).map_err(|e| e.with_hint("use fewer frames or a smaller size per frame"))?;

    let layout = Layout { cols, cw, ch, label_h };
    let svg = labels_svg(frames, &layout, font, sheet_w, sheet_h);
    let mut sheet = renderer.render_svg_str(&svg, &NoAssets, sheet_w, sheet_h)?;
    for (i, (_, img)) in frames.iter().enumerate() {
        let (x, y) = layout.cell(i as u32);
        let fx = x + (cw - img.width()) / 2;
        let fy = y + label_h + (ch - img.height()) / 2;
        composite(&mut sheet, img, fx, fy);
    }
    Ok(sheet)
}

/// Cell geometry of a sheet.
struct Layout {
    cols: u32,
    cw: u32,
    ch: u32,
    label_h: u32,
}

impl Layout {
    /// Top-left of cell `i` (label band first, frame below).
    fn cell(&self, i: u32) -> (u32, u32) {
        let (col, row) = (i % self.cols, i / self.cols);
        (GUTTER + col * (self.cw + GUTTER), GUTTER + row * (self.label_h + self.ch + GUTTER))
    }
}

/// Sheet background plus every label, as one SVG.
fn labels_svg(frames: &[(String, RgbaImage)], layout: &Layout, font: f64, w: u32, h: u32) -> String {
    let mut s = String::with_capacity(256 + frames.len() * 80);
    s.push_str("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"");
    s.push_str(&w.to_string());
    s.push_str("\" height=\"");
    s.push_str(&h.to_string());
    s.push_str("\"><rect width=\"");
    s.push_str(&w.to_string());
    s.push_str("\" height=\"");
    s.push_str(&h.to_string());
    s.push_str("\" fill=\"");
    s.push_str(SHEET_BG);
    s.push_str("\"/><g font-family=\"sans-serif\" font-size=\"");
    s.push_str(&fmt_num(font));
    s.push_str("\" fill=\"");
    s.push_str(LABEL_FG);
    s.push_str("\" xml:space=\"preserve\">");
    let max_chars = ((layout.cw as f64 - 4.0) / (font * 0.6)).floor().max(1.0) as usize;
    for (i, (label, _)) in frames.iter().enumerate() {
        let label = fit_label(label, max_chars);
        if label.is_empty() {
            continue;
        }
        let (x, y) = layout.cell(i as u32);
        s.push_str("<text x=\"");
        s.push_str(&fmt_num(x as f64 + 2.0));
        s.push_str("\" y=\"");
        s.push_str(&fmt_num(y as f64 + layout.label_h as f64 * 0.5 + font * 0.35));
        s.push_str("\">");
        esc(&mut s, &label);
        s.push_str("</text>");
    }
    s.push_str("</g></svg>");
    s
}

/// One line, at most `max` chars (ellipsis when cut).
fn fit_label(label: &str, max: usize) -> String {
    let line = label.lines().next().unwrap_or("").trim();
    if line.chars().count() <= max {
        return line.to_string();
    }
    let mut out: String = line.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Straight-alpha `src` over `dst` with its top-left at (x, y); clipped to `dst`.
fn composite(dst: &mut RgbaImage, src: &RgbaImage, x: u32, y: u32) {
    let (dw, dh) = dst.dimensions();
    if x >= dw || y >= dh {
        return;
    }
    let w = src.width().min(dw - x) as usize;
    let h = src.height().min(dh - y);
    let (dstride, sstride) = (dw as usize * 4, src.width() as usize * 4);
    let dbuf: &mut [u8] = &mut *dst;
    let sbuf: &[u8] = src.as_raw();
    for row in 0..h as usize {
        let d0 = (y as usize + row) * dstride + x as usize * 4;
        let s0 = row * sstride;
        let drow = &mut dbuf[d0..d0 + w * 4];
        let srow = &sbuf[s0..s0 + w * 4];
        for (d, s) in drow.chunks_exact_mut(4).zip(srow.chunks_exact(4)) {
            over(d, [s[0], s[1], s[2]], s[3] as f32 / 255.0);
        }
    }
}

/// Straight-alpha "source over" of colour `c` with coverage `a` (0..1) onto pixel `d`.
fn over(d: &mut [u8], c: [u8; 3], a: f32) {
    if a <= 0.0 {
        return;
    }
    if a >= 1.0 {
        d[..3].copy_from_slice(&c);
        d[3] = 255;
        return;
    }
    let da = d[3] as f32 / 255.0;
    let oa = a + da * (1.0 - a);
    if oa <= 0.0 {
        return;
    }
    for (dc, sc) in d[..3].iter_mut().zip(c) {
        let v = (sc as f32 * a + *dc as f32 * da * (1.0 - a)) / oa;
        *dc = v.round().clamp(0.0, 255.0) as u8;
    }
    d[3] = (oa * 255.0).round().clamp(0.0, 255.0) as u8;
}

/// Onion skin: `prev` ghosted in red and `next` in green at ~35%, under the
/// current frame. Pass renders with a transparent background for the classic
/// look; when `current` is fully opaque the ghosts are laid over it instead so
/// they stay visible. Opaque ghosts contribute their dark "ink" only (paper is
/// ignored); ghosts with transparency contribute their coverage. Output has
/// `current`'s size; ghosts are aligned at the top-left.
pub fn onion_skin(prev: Option<&RgbaImage>, current: &RgbaImage, next: Option<&RgbaImage>) -> RgbaImage {
    let (w, h) = current.dimensions();
    let under = !is_opaque(current);
    let mut out = if under { RgbaImage::new(w, h) } else { current.clone() };
    if let Some(p) = prev {
        ghost(&mut out, p, PREV_TINT);
    }
    if let Some(n) = next {
        ghost(&mut out, n, NEXT_TINT);
    }
    if under {
        composite(&mut out, current, 0, 0);
    }
    out
}

fn is_opaque(img: &RgbaImage) -> bool {
    img.as_raw().chunks_exact(4).all(|p| p[3] == 255)
}

/// Lay a tinted ghost of `src` over `dst`.
fn ghost(dst: &mut RgbaImage, src: &RgbaImage, tint: [u8; 3]) {
    let ink_only = is_opaque(src);
    let (dw, dh) = dst.dimensions();
    let w = src.width().min(dw) as usize;
    let h = src.height().min(dh) as usize;
    let (dstride, sstride) = (dw as usize * 4, src.width() as usize * 4);
    let dbuf: &mut [u8] = &mut *dst;
    let sbuf: &[u8] = src.as_raw();
    for row in 0..h {
        let drow = &mut dbuf[row * dstride..row * dstride + w * 4];
        let srow = &sbuf[row * sstride..row * sstride + w * 4];
        for (d, s) in drow.chunks_exact_mut(4).zip(srow.chunks_exact(4)) {
            let cover = s[3] as f32 / 255.0;
            let weight = if ink_only {
                let lum = (0.299 * s[0] as f32 + 0.587 * s[1] as f32 + 0.114 * s[2] as f32) / 255.0;
                cover * (1.0 - lum)
            } else {
                cover
            };
            over(d, tint, GHOST_OPACITY * weight);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn labels_fit() {
        assert_eq!(fit_label("frame 12", 20), "frame 12");
        assert_eq!(fit_label("a very long label", 6), "a ver…");
        assert_eq!(fit_label("two\nlines", 10), "two");
    }

    #[test]
    fn over_blends_straight_alpha() {
        let mut d = [0u8, 0, 0, 0];
        over(&mut d, [255, 0, 0], 0.5);
        assert_eq!(d, [255, 0, 0, 128]);
        let mut d = [0u8, 0, 255, 255];
        over(&mut d, [255, 0, 0], 0.5);
        assert_eq!(d, [128, 0, 128, 255]);
    }

    #[test]
    fn onion_tints_neighbours() {
        let mut cur = RgbaImage::new(4, 1);
        cur.put_pixel(0, 0, Rgba([0, 0, 255, 255]));
        let mut prev = RgbaImage::new(4, 1);
        prev.put_pixel(1, 0, Rgba([0, 0, 0, 255]));
        let mut next = RgbaImage::new(4, 1);
        next.put_pixel(2, 0, Rgba([0, 0, 0, 255]));
        let out = onion_skin(Some(&prev), &cur, Some(&next));
        assert_eq!(out.get_pixel(0, 0).0, [0, 0, 255, 255]);
        let p = out.get_pixel(1, 0).0;
        assert!(p[0] > 200 && p[3] > 60 && p[3] < 120, "{p:?}");
        let n = out.get_pixel(2, 0).0;
        assert!(n[1] > 150 && n[3] > 60 && n[3] < 120, "{n:?}");
        assert_eq!(out.get_pixel(3, 0).0[3], 0);
    }
}
