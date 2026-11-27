//! Contact sheets and onion skins.

mod render_support;

use image::Rgba;
use kaer_render::{contact_sheet, onion_skin, RgbaImage};
use render_support::{px, renderer};

fn solid(w: u32, h: u32, c: [u8; 4]) -> RgbaImage {
    RgbaImage::from_pixel(w, h, Rgba(c))
}

#[test]
fn sheet_tiles_frames_in_columns() {
    let colours = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255, 255, 0, 255], [0, 255, 255, 255]];
    let frames: Vec<(String, RgbaImage)> = colours.iter().enumerate().map(|(i, c)| (format!("frame {}", i * 12), solid(64, 36, *c))).collect();
    let sheet = contact_sheet(renderer(), &frames, 3).unwrap();
    // 3 columns × 2 rows of 64×36 cells plus label bands and gutters
    assert!((3 * 64..3 * 64 + 40).contains(&sheet.width()), "{:?}", sheet.dimensions());
    assert!((2 * 36 + 2 * 11..2 * 36 + 100).contains(&sheet.height()), "{:?}", sheet.dimensions());
    let cell_w = (sheet.width() - 4) / 3;
    let row_h = (sheet.height() - 4) / 2;
    for (i, c) in colours.iter().enumerate() {
        let (col, row) = (i as u32 % 3, i as u32 / 3);
        // centre of the frame area (the bottom part of the cell)
        let x = 4 + col * cell_w + 32;
        let y = 4 + row * row_h + row_h - 4 - 18;
        assert_eq!(px(&sheet, x, y), *c, "frame {i} at {x},{y}");
    }
    // the unused 6th cell shows the neutral background
    let bg = px(&sheet, 4 + 2 * cell_w + 32, 4 + row_h + row_h - 22);
    assert!(bg[0] == bg[1] && bg[1] == bg[2] && bg[0] < 80, "{bg:?}");
    assert!(sheet.pixels().all(|p| p.0[3] == 255));
}

#[test]
fn sheet_labels_draw_when_fonts_exist() {
    let r = renderer();
    let frames = vec![("frame 0".to_string(), solid(120, 60, [0, 0, 0, 255]))];
    let sheet = contact_sheet(r, &frames, 0).unwrap();
    if r.font_count() == 0 {
        return;
    }
    let label_band = (4..sheet.width() - 4).flat_map(|x| (4..20).map(move |y| (x, y)));
    assert!(label_band.into_iter().any(|(x, y)| px(&sheet, x, y)[0] > 150), "no label pixels");
}

#[test]
fn sheet_rejects_nothing_to_show() {
    assert!(contact_sheet(renderer(), &[], 4).is_err());
    assert!(contact_sheet(renderer(), &[("x".into(), RgbaImage::new(0, 0))], 4).is_err());
}

#[test]
fn mixed_sizes_are_centred() {
    let frames = vec![("big".to_string(), solid(100, 50, [255, 0, 0, 255])), ("small".to_string(), solid(20, 10, [0, 0, 255, 255]))];
    let sheet = contact_sheet(renderer(), &frames, 2).unwrap();
    let cell_w = (sheet.width() - 4) / 2;
    let x = 4 + cell_w + 50; // centre of the second cell
    let y = sheet.height() - 4 - 25; // centre of the frame area
    assert_eq!(px(&sheet, x, y), [0, 0, 255, 255]);
    assert_ne!(px(&sheet, x - 20, y), [0, 0, 255, 255]);
}

#[test]
fn onion_over_opaque_frames_keeps_ghosts_visible() {
    let mut prev = solid(10, 10, [255, 255, 255, 255]);
    prev.put_pixel(2, 2, Rgba([0, 0, 0, 255]));
    let cur = solid(10, 10, [255, 255, 255, 255]);
    let mut next = solid(10, 10, [255, 255, 255, 255]);
    next.put_pixel(7, 7, Rgba([0, 0, 0, 255]));
    let out = onion_skin(Some(&prev), &cur, Some(&next));
    let p = px(&out, 2, 2);
    assert!(p[0] > p[1] + 40 && p[3] == 255, "red ghost {p:?}");
    let n = px(&out, 7, 7);
    assert!(n[1] > n[0] + 40, "green ghost {n:?}");
    assert_eq!(px(&out, 5, 5), [255, 255, 255, 255], "paper stays clean");
    let alone = onion_skin(None, &cur, None);
    assert_eq!(alone, cur);
}
