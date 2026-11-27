//! Pipeline ordering/cancel, source combinators, overlay, naming.

mod common;

use common::{decode_index, Indexed, Solid, Squares};
use image::RgbaImage;
use kaer_core::Result;
use kaer_export::overlay::{subtitle_svg, xml_escape};
use kaer_export::pipeline::{chunk_len, run};
use kaer_export::*;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

#[test]
fn delivery_is_ordered_under_parallel_rendering() {
    let src = Indexed { len: 97, fps: 24.0, size: (4, 4) };
    let seen = Mutex::new(Vec::new());
    let mut order = Vec::new();
    let progress = Mutex::new(Vec::new());
    let sink = |f: f64, _m: &str| progress.lock().push(f);
    let ctl = Control::new(None, Some(&sink));
    let n = run(
        &src,
        &ctl,
        |i, img| {
            seen.lock().push(i);
            assert_eq!(decode_index(&img), i);
            Ok(decode_index(&img))
        },
        |i, v| {
            assert_eq!(i, v);
            order.push(v);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(n, 97);
    assert_eq!(order, (0..97).collect::<Vec<_>>());
    assert_eq!(seen.lock().len(), 97);
    let p = progress.lock();
    assert_eq!(p.len(), 97);
    assert!(p.windows(2).all(|w| w[1] >= w[0]));
    assert!((p[96] - 1.0).abs() < 1e-12);
}

#[test]
fn chunks_are_memory_bounded() {
    assert!(chunk_len((3840, 2160)) <= (pipeline::MAX_IN_FLIGHT_BYTES / 2 / (3840 * 2160 * 4)) as usize);
    assert!(chunk_len((3840, 2160)) >= 1);
    assert!(chunk_len((64, 64)) >= 2);
}

struct Counting {
    inner: Indexed,
    rendered: AtomicU32,
}

impl FrameSource for Counting {
    fn len(&self) -> u32 {
        self.inner.len
    }
    fn fps(&self) -> f64 {
        self.inner.fps
    }
    fn size(&self) -> (u32, u32) {
        self.inner.size
    }
    fn render(&self, index: u32) -> Result<RgbaImage> {
        self.rendered.fetch_add(1, Ordering::SeqCst);
        self.inner.render(index)
    }
}

#[test]
fn cancel_stops_early() {
    let src = Counting { inner: Indexed { len: 2000, fps: 24.0, size: (2, 2) }, rendered: AtomicU32::new(0) };
    let cancel = AtomicBool::new(false);
    let ctl = Control::new(Some(&cancel), None);
    let mut delivered = 0;
    let err = run(
        &src,
        &ctl,
        |_, img| Ok(img),
        |i, _| {
            delivered += 1;
            if i == 5 {
                cancel.store(true, Ordering::SeqCst);
            }
            Ok(())
        },
    )
    .unwrap_err();
    assert!(is_cancelled(&err));
    assert_eq!(delivered, 6);
    assert!(src.rendered.load(Ordering::SeqCst) < 2000 / 2, "rendered {}", src.rendered.load(Ordering::SeqCst));
}

#[test]
fn errors_stop_the_pipeline_with_frame_location() {
    let src = FnSource::new(10, 12.0, (2, 2), |i| {
        if i == 4 {
            Err(kaer_core::KaerError::invalid("boom"))
        } else {
            Ok(RgbaImage::new(2, 2))
        }
    });
    let mut got = Vec::new();
    let err = run(&src, &Control::none(), |_, img| Ok(img), |i, _| {
        got.push(i);
        Ok(())
    })
    .unwrap_err();
    assert_eq!(err.message, "boom");
    assert_eq!(err.at.as_deref(), Some("frame 4"));
    assert_eq!(got, vec![0, 1, 2, 3]);
}

#[test]
fn wrong_frame_size_is_an_error() {
    let src = FnSource::new(2, 12.0, (4, 4), |_| Ok(RgbaImage::new(3, 4)));
    assert!(run(&src, &Control::none(), |_, img| Ok(img), |_, _| Ok(())).is_err());
}

#[test]
fn control_sub_ranges() {
    let got = Mutex::new(Vec::new());
    let sink = |f: f64, m: &str| got.lock().push((f, m.to_string()));
    let ctl = Control::new(None, Some(&sink));
    let sub = ctl.sub(0.5, 1.0);
    sub.report(0.5, "half");
    sub.sub(0.0, 0.5).report(1.0, "quarter");
    let g = got.lock();
    assert!((g[0].0 - 0.75).abs() < 1e-12);
    assert!((g[1].0 - 0.75).abs() < 1e-12);
    assert_eq!(g[0].1, "half");
}

#[test]
fn retime_math() {
    assert_eq!(retimed_len(72, 24.0, 12.0), 36);
    assert_eq!(retimed_len(72, 24.0, 24.0), 72);
    assert_eq!(retimed_len(7, 24.0, 12.0), 4);
    assert_eq!(retimed_len(1, 24.0, 12.0), 1);
    assert_eq!(retimed_len(0, 24.0, 12.0), 0);
    assert_eq!(retimed_len(24, 24.0, 30.0), 30);

    let src = Indexed { len: 24, fps: 24.0, size: (1, 1) };
    let half = Retime::new(&src, 12.0).unwrap();
    assert_eq!(half.len(), 12);
    assert_eq!((0..12).map(|i| half.source_index(i)).collect::<Vec<_>>(), (0..24).step_by(2).collect::<Vec<_>>());
    assert_eq!(decode_index(&half.render(5).unwrap()), 10);
    let up = Retime::new(&src, 48.0).unwrap();
    assert_eq!(up.len(), 48);
    assert_eq!(up.source_index(0), 0);
    assert_eq!(up.source_index(1), 0);
    assert_eq!(up.source_index(2), 1);
    assert_eq!(up.source_index(47), 23);
    let odd = Retime::new(&src, 30.0).unwrap();
    assert_eq!(odd.len(), 30);
    assert_eq!(odd.source_index(29), 23);
    assert!((odd.duration_s() - src.duration_s()).abs() < 1e-9);
    assert!(up.render(48).is_err());
    assert!(Retime::new(&src, 0.0).is_err());
}

#[test]
fn range_math() {
    let src = Indexed { len: 30, fps: 24.0, size: (1, 1) };
    let r = Range::new(&src, 5, 9).unwrap();
    assert_eq!(r.len(), 5);
    assert_eq!(decode_index(&r.render(0).unwrap()), 5);
    assert_eq!(decode_index(&r.render(4).unwrap()), 9);
    assert!(r.render(5).is_err());
    let clamped = Range::new(&src, 20, 100).unwrap();
    assert_eq!(clamped.len(), 10);
    assert!(Range::new(&src, 30, 31).is_err());
    assert!(Range::new(&src, 9, 5).is_err());
}

#[test]
fn concat_math_and_letterbox() {
    let a: Arc<dyn FrameSource> = Arc::new(Solid { len: 10, fps: 24.0, size: (64, 32), color: [255, 0, 0, 255] });
    let b: Arc<dyn FrameSource> = Arc::new(Solid { len: 24, fps: 12.0, size: (32, 32), color: [0, 255, 0, 255] }); // 2 s → 48 frames @24
    let empty: Arc<dyn FrameSource> = Arc::new(Solid { len: 0, fps: 24.0, size: (64, 32), color: [0; 4] });
    let c: Arc<dyn FrameSource> = Arc::new(Solid { len: 5, fps: 24.0, size: (64, 32), color: [0, 0, 255, 255] });
    let film = Concat::new(vec![a, b, empty, c], (64, 32), 24.0).unwrap();
    assert_eq!(film.len(), 10 + 48 + 5);
    assert_eq!(film.starts(), &[0, 10, 58, 58]);
    assert_eq!(film.locate(0), Some((0, 0)));
    assert_eq!(film.locate(9), Some((0, 9)));
    assert_eq!(film.locate(10), Some((1, 0)));
    assert_eq!(film.locate(57), Some((1, 47)));
    assert_eq!(film.locate(58), Some((3, 0)));
    assert_eq!(film.locate(62), Some((3, 4)));
    assert_eq!(film.locate(63), None);
    // Square shot letterboxed (pillarboxed) into 64×32: centred, black bars.
    let f = film.render(20).unwrap();
    assert_eq!(f.dimensions(), (64, 32));
    assert_eq!(f.get_pixel(0, 16).0, [0, 0, 0, 255]);
    assert_eq!(f.get_pixel(32, 16).0, [0, 255, 0, 255]);
    assert_eq!(f.get_pixel(63, 16).0, [0, 0, 0, 255]);
    assert_eq!(film.render(60).unwrap().get_pixel(5, 5).0, [0, 0, 255, 255]);
    assert!(film.render(63).is_err());
}

#[test]
fn concat_reports_each_parts_own_frame() {
    // 10 frames at the film rate, then 24 frames at 12 fps (shown as 48 at 24 fps).
    let a: Arc<dyn FrameSource> = Arc::new(Indexed { len: 10, fps: 24.0, size: (8, 8) });
    let b: Arc<dyn FrameSource> = Arc::new(Indexed { len: 24, fps: 12.0, size: (8, 8) });
    let film = Concat::new(vec![a, b], (8, 8), 24.0).unwrap();
    assert_eq!(film.source_frame(7), Some((0, 7)));
    assert_eq!(film.locate(31), Some((1, 21)));
    // Film frame 31 is 21/24 s into the 12 fps part: its own frame 10.
    assert_eq!(film.source_frame(31), Some((1, 10)));
    assert_eq!(film.source_frame(57), Some((1, 23)));
    assert_eq!(film.source_frame(58), None);
    // It names the frame the film really shows.
    for i in [0, 9, 10, 11, 31, 44, 57] {
        let (_, own) = film.source_frame(i).unwrap();
        assert_eq!(decode_index(&film.render(i).unwrap()), own, "film frame {i}");
    }
}

struct FakeRaster {
    calls: AtomicU32,
}

impl SvgRaster for FakeRaster {
    fn rasterize(&self, svg: &str, width: u32, height: u32) -> Result<RgbaImage> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert!(svg.contains("<text"));
        // A white bar near the bottom, half transparent at its edge.
        let mut img = RgbaImage::new(width, height);
        for x in 4..width - 4 {
            img.put_pixel(x, height - 4, image::Rgba([255, 255, 255, 255]));
            img.put_pixel(x, height - 5, image::Rgba([255, 255, 255, 128]));
        }
        Ok(img)
    }
}

#[test]
fn overlay_draws_cues_in_their_time_window() {
    let src = Solid { len: 48, fps: 24.0, size: (32, 20), color: [0, 0, 0, 255] };
    let raster = Arc::new(FakeRaster { calls: AtomicU32::new(0) });
    let cues = vec![
        Cue { start: 1.0, end: 1.5, text: "second".into() },
        Cue { start: 0.25, end: 0.75, text: "first".into() },
        Cue { start: 1.6, end: 1.6, text: "zero length".into() },
    ];
    let ov = Overlay::new(&src, cues, raster.clone());
    assert_eq!(ov.cues().len(), 2);
    assert_eq!(ov.cue_at(0.1), None);
    assert_eq!(ov.cue_at(0.25), Some(0));
    assert_eq!(ov.cue_at(0.75), None);
    assert_eq!(ov.cue_at(1.2), Some(1));
    let plain = ov.render(0).unwrap();
    assert_eq!(plain.get_pixel(10, 16).0, [0, 0, 0, 255]);
    let with = ov.render(8).unwrap(); // t = 0.333
    assert_eq!(with.get_pixel(10, 16).0, [255, 255, 255, 255]);
    let blended = with.get_pixel(10, 15).0;
    assert!((blended[0] as i32 - 128).abs() <= 1 && blended[3] == 255, "{blended:?}");
    ov.render(9).unwrap();
    ov.render(30).unwrap();
    assert_eq!(raster.calls.load(Ordering::SeqCst), 2, "each cue is rasterised once");
}

#[test]
fn subtitle_svg_is_escaped_and_bottom_centred() {
    let svg = subtitle_svg("Tom & <Jerry>\nline two", 1920, 1080);
    assert!(svg.contains("Tom &amp; &lt;Jerry&gt;"));
    assert!(svg.contains("text-anchor=\"middle\""));
    assert!(svg.contains("x=\"960.0\""));
    assert_eq!(svg.matches("<text").count(), 2);
    assert_eq!(xml_escape("a\"b'c"), "a&quot;b&apos;c");
}

#[test]
fn unique_names() {
    let dir = tempfile::tempdir().unwrap();
    let p1 = unique_path(dir.path(), "shot-01", "mp4");
    assert_eq!(p1.file_name().unwrap(), "shot-01.mp4");
    std::fs::write(&p1, b"x").unwrap();
    let p2 = unique_path(dir.path(), "shot-01", "mp4");
    assert_eq!(p2.file_name().unwrap(), "shot-01-2.mp4");
    let r1 = reserve_path(dir.path(), "shot-01", "mp4").unwrap();
    assert_eq!(r1.file_name().unwrap(), "shot-01-2.mp4");
    let r2 = reserve_path(dir.path(), "shot-01", "mp4").unwrap();
    assert_eq!(r2.file_name().unwrap(), "shot-01-3.mp4");
    let d1 = reserve_path(dir.path(), "frames", "").unwrap();
    assert!(d1.is_dir());
    let d2 = reserve_path(dir.path(), "frames", "").unwrap();
    assert_eq!(d2.file_name().unwrap(), "frames-2");
    assert_eq!(safe_stem("../../etc/passwd"), "etc-passwd");
    assert_eq!(safe_stem("  "), "export");
    assert_eq!(safe_stem("Rooftop B"), "Rooftop-B");
}

#[test]
fn squares_source_is_well_formed() {
    let s = Squares::new(3, 24.0, 10, 8);
    assert_eq!(s.render(2).unwrap().dimensions(), (10, 8));
}
