//! Encoders: GIF, APNG, frame folders, sprite sheets, stills, video (when ffmpeg exists).

mod common;

use common::{tag, Squares};
use image::codecs::gif::GifDecoder;
use image::codecs::png::PngDecoder;
use image::AnimationDecoder;
use kaer_export::ffmpeg;
use kaer_export::frames::frame_name;
use kaer_export::*;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

fn delays_ms(frames: &[image::Frame]) -> Vec<f64> {
    frames
        .iter()
        .map(|f| {
            let (n, d) = f.delay().numer_denom_ms();
            n as f64 / d as f64
        })
        .collect()
}

fn no_part_files(dir: &Path) -> bool {
    std::fs::read_dir(dir).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".part"))
}

#[test]
fn gif_round_trip_counts_size_and_duration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("anim.gif");
    let src = Squares::new(24, 24.0, 64, 48);
    let r = export_gif(&src, &path, &GifOptions::default(), &Control::none()).unwrap();
    assert_eq!(r.frames, 24);
    assert_eq!((r.width, r.height), (64, 48));
    assert_eq!(r.mime, "image/gif");
    assert!((r.duration_s - 1.0).abs() < 1e-9);
    assert_eq!(r.bytes, std::fs::metadata(&path).unwrap().len());
    assert!(no_part_files(dir.path()));

    let dec = GifDecoder::new(BufReader::new(File::open(&path).unwrap())).unwrap();
    let frames = dec.into_frames().collect_frames().unwrap();
    assert_eq!(frames.len(), 24);
    assert_eq!(frames[0].buffer().dimensions(), (64, 48));
    let total: f64 = delays_ms(&frames).iter().sum();
    assert!((total - 1000.0).abs() <= 10.0, "total {total}");
    // Colours survive quantisation closely (≤ 256 colours → exact palette).
    let p = frames[5].buffer().get_pixel(0, 0).0;
    assert!((p[0] as i32 - tag(5) as i32).abs() <= 2, "{p:?}");
    // The white square moved between frames.
    assert_ne!(frames[0].buffer().as_raw(), frames[10].buffer().as_raw());
}

#[test]
fn gif_delays_are_error_diffused() {
    let d = gif_delays(24, 24.0);
    assert_eq!(d.iter().map(|&x| x as u32).sum::<u32>(), 100);
    assert!(d.iter().all(|&x| x == 4 || x == 5));
    let d = gif_delays(30, 30.0);
    assert_eq!(d.iter().map(|&x| x as u32).sum::<u32>(), 100);
    assert!(d.iter().all(|&x| x == 3 || x == 4));
    let d = gif_delays(10, 12.0);
    assert_eq!(d.iter().map(|&x| x as u32).sum::<u32>(), 83);
}

#[test]
fn gif_fast_sources_are_retimed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fast.gif");
    let src = Squares::new(60, 60.0, 32, 32);
    let r = export_gif(&src, &path, &GifOptions::default(), &Control::none()).unwrap();
    assert_eq!(r.frames, 50);
    assert!((r.duration_s - 1.0).abs() < 1e-9);
    let frames = GifDecoder::new(BufReader::new(File::open(&path).unwrap())).unwrap().into_frames().collect_frames().unwrap();
    assert!(delays_ms(&frames).iter().all(|&d| d >= 20.0));
}

#[test]
fn gif_keeps_transparency_and_play_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("alpha.gif");
    let mut src = Squares::new(4, 10.0, 40, 40);
    src.transparent = true;
    let opts = GifOptions { looping: false, ..Default::default() };
    export_gif(&src, &path, &opts, &Control::none()).unwrap();
    let frames = GifDecoder::new(BufReader::new(File::open(&path).unwrap())).unwrap().into_frames().collect_frames().unwrap();
    assert_eq!(frames.len(), 4);
    let img = frames[1].buffer();
    assert_eq!(img.get_pixel(0, 0).0[3], 0, "background is transparent");
    let side = 10;
    assert_eq!(img.get_pixel(3 + side / 2, 13 + side / 2).0, [255, 255, 255, 255], "square is opaque white");
}

#[test]
fn apng_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("anim.png");
    let src = Squares::new(12, 24.0, 50, 30);
    let r = export_apng(&src, &path, &ApngOptions::default(), &Control::none()).unwrap();
    assert_eq!(r.frames, 12);
    assert!((r.duration_s - 0.5).abs() < 1e-9);
    let dec = PngDecoder::new(BufReader::new(File::open(&path).unwrap())).unwrap();
    assert!(dec.is_apng().unwrap());
    let frames = dec.apng().unwrap().into_frames().collect_frames().unwrap();
    assert_eq!(frames.len(), 12);
    assert_eq!(frames[0].buffer().dimensions(), (50, 30));
    let total: f64 = delays_ms(&frames).iter().sum();
    assert!((total - 500.0).abs() < 1.0, "total {total}");
    // Lossless: pixels match the source exactly.
    assert_eq!(frames[7].buffer().as_raw(), src.render(7).unwrap().as_raw());
}

#[test]
fn apng_delays_fractional_fps() {
    let d = apng_delays(24, 23.976);
    assert!(d.iter().all(|&(_, den)| den == 1000));
    let total: u32 = d.iter().map(|&(n, _)| n as u32).sum();
    assert_eq!(total, (24.0f64 * 1000.0 / 23.976).round() as u32);
    assert_eq!(apng_delays(3, 24.0), vec![(1, 24); 3]);
}

#[test]
fn frame_folder_naming_and_contents() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("frames");
    let src = Squares::new(5, 12.0, 16, 16);
    let r = export_frames(&src, &out, &FramesOptions::default(), &Control::none()).unwrap();
    assert_eq!(r.frames, 5);
    assert_eq!(r.paths.len(), 5);
    let names: Vec<String> = r.paths.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["frame_0001.png", "frame_0002.png", "frame_0003.png", "frame_0004.png", "frame_0005.png"]);
    let img = image::open(&r.paths[2]).unwrap().to_rgba8();
    assert_eq!(img.as_raw(), src.render(2).unwrap().as_raw());
    assert!(no_part_files(&out));

    assert_eq!(frame_name("frame_", 7, 4, "png"), "frame_0007.png");
    let opts = FramesOptions { start_number: 9999, format: StillFormat::Jpeg, ..Default::default() };
    let r = export_frames(&Squares::new(2, 12.0, 8, 8), &dir.path().join("jpg"), &opts, &Control::none()).unwrap();
    let names: Vec<String> = r.paths.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["frame_09999.jpg", "frame_10000.jpg"]);
}

#[test]
fn sprite_sheet_geometry_and_json() {
    let l = sprite_layout(10, (20, 10), 4, 2).unwrap();
    assert_eq!((l.columns, l.rows), (4, 3));
    assert_eq!((l.width, l.height), (4 * 22 + 2, 3 * 12 + 2));
    assert_eq!(l.rects[0], [2, 2, 20, 10]);
    assert_eq!(l.rects[5], [2 + 22, 2 + 12, 20, 10]);
    let auto = sprite_layout(9, (8, 8), 0, 0).unwrap();
    assert_eq!((auto.columns, auto.rows), (3, 3));
    assert!(sprite_layout(1000, (1024, 1024), 10, 0).is_err());

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sheet.png");
    let src = Squares::new(10, 24.0, 20, 10);
    let r = export_sprite_sheet(&src, &path, &SpriteOptions { columns: 4, padding: 2, background: None }, &Control::none()).unwrap();
    assert_eq!((r.width, r.height), (90, 38));
    assert_eq!(r.paths.len(), 2);
    let sheet = image::open(&path).unwrap().to_rgba8();
    assert_eq!(sheet.dimensions(), (90, 38));
    assert_eq!(sheet.get_pixel(0, 0).0[3], 0, "padding is transparent");
    let f6 = src.render(6).unwrap();
    let r6 = l.rects[6];
    assert_eq!(sheet.get_pixel(r6[0], r6[1]).0, f6.get_pixel(0, 0).0);
    let meta: SpriteSheetMeta = serde_json::from_slice(&std::fs::read(dir.path().join("sheet.json")).unwrap()).unwrap();
    assert_eq!(meta.image, "sheet.png");
    assert_eq!(meta.frames.len(), 10);
    assert_eq!((meta.frames[6].x, meta.frames[6].y, meta.frames[6].w, meta.frames[6].h), (r6[0], r6[1], 20, 10));
    assert_eq!(meta.frames.iter().map(|f| f.duration_ms).sum::<u32>(), 417);
    assert_eq!((meta.columns, meta.rows, meta.padding), (4, 3, 2));
}

#[test]
fn stills_encode_and_decode() {
    let dir = tempfile::tempdir().unwrap();
    let img = Squares::new(1, 1.0, 33, 21).render(0).unwrap();
    for (fmt, ext) in [(StillFormat::Png, "png"), (StillFormat::Jpeg, "jpg"), (StillFormat::Webp, "webp")] {
        let path = dir.path().join(format!("still.{ext}"));
        let r = write_still(&img, fmt, Some(85), &path).unwrap();
        assert_eq!(r.mime, fmt.mime());
        let back = image::open(&path).unwrap().to_rgba8();
        assert_eq!(back.dimensions(), (33, 21));
        if fmt != StillFormat::Jpeg {
            assert_eq!(back.as_raw(), img.as_raw(), "{ext} is lossless");
        }
    }
    assert_eq!(StillFormat::parse("JPG").unwrap(), StillFormat::Jpeg);
    assert!(StillFormat::parse("bmp").is_err());
}

#[test]
fn empty_source_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let src = Squares::new(0, 24.0, 8, 8);
    let e = export_gif(&src, &dir.path().join("x.gif"), &GifOptions::default(), &Control::none()).unwrap_err();
    assert_eq!(e.code, kaer_core::ErrorCode::InvalidArgument);
}

#[test]
fn ffmpeg_args_shape() {
    let opts = VideoOptions {
        format: VideoFormat::Mp4,
        crf: None,
        ffmpeg: "ffmpeg".into(),
        audio: vec![
            AudioInput { path: "/a/theme.mp3".into(), start_s: 0.5, offset_s: 1.0, duration_s: Some(2.0), gain_db: -6.0 },
            AudioInput { path: "/a/fx.wav".into(), start_s: 2.0, offset_s: 0.0, duration_s: None, gain_db: 0.0 },
        ],
    };
    let args: Vec<String> = kaer_export::video::ffmpeg_args((101, 50), 24.0, 48, &opts, Path::new("/o/out.part"))
        .into_iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    let joined = args.join(" ");
    assert!(joined.contains("-f rawvideo -pix_fmt rgba -s 101x50 -r 24 -i pipe:0"), "{joined}");
    assert!(joined.contains("-ss 1.000 -t 2.000 -i /a/theme.mp3"), "{joined}");
    assert!(joined.contains("pad=102:50:0:0"), "{joined}");
    assert!(joined.contains("adelay=500|500"), "{joined}");
    assert!(joined.contains("volume=-6.000dB"), "{joined}");
    assert!(joined.contains("amix=inputs=2"), "{joined}");
    assert!(joined.contains("atrim=0:2.000"), "{joined}");
    assert!(joined.contains("-c:v libx264") && joined.contains("-crf 18") && joined.contains("+faststart"), "{joined}");
    assert!(joined.ends_with("-t 2.000 /o/out.part"), "{joined}");

    let webm = VideoOptions { format: VideoFormat::Webm, ..Default::default() };
    let args: Vec<String> = kaer_export::video::ffmpeg_args((64, 64), 12.0, 12, &webm, Path::new("o.webm")).into_iter().map(|s| s.to_string_lossy().into_owned()).collect();
    let joined = args.join(" ");
    assert!(joined.contains("-c:v libvpx-vp9 -crf 32 -b:v 0"), "{joined}");
    assert!(!joined.contains("pad="), "{joined}");
    assert!(!joined.contains("-c:a"), "{joined}");
}

#[test]
fn ffmpeg_version_parse_and_missing_override() {
    assert_eq!(ffmpeg::parse_version("ffmpeg version 6.1.1 Copyright (c) 2000-2023\nbuilt with"), Some("6.1.1".into()));
    assert_eq!(ffmpeg::parse_version("something else"), None);
    // A bogus override falls through to the normal search (never returns the bogus path).
    let found = ffmpeg::locate(Some(Path::new("/definitely/not/here/ffmpeg")));
    assert_ne!(found.as_deref(), Some(Path::new("/definitely/not/here/ffmpeg")));
}

#[test]
fn video_status_line_says_whether_mp4_works() {
    let missing = ffmpeg::VideoStatus { path: None, version: None };
    assert!(!missing.ready());
    assert_eq!(missing.line(), "export: mp4/webm need ffmpeg — install it or set Settings → Rendering");
    assert_eq!(missing.line(), ffmpeg::MISSING_LINE);
    let found = ffmpeg::VideoStatus { path: Some("/opt/ffmpeg".into()), version: Some("7.1".into()) };
    assert!(found.ready());
    assert_eq!(found.line(), "export: mp4/webm ready (ffmpeg 7.1)");
    // This machine: the same ffmpeg export would use.
    let here = ffmpeg::video_status(None);
    assert_eq!(here.path, ffmpeg::locate(None));
    if here.path.is_none() {
        assert_eq!(here.line(), ffmpeg::MISSING_LINE);
    }
}

#[cfg(unix)]
#[test]
fn video_status_runs_the_configured_ffmpeg() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let script = |name: &str, body: &str| {
        let p = dir.path().join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    };
    let fake = script("ffmpeg", "echo 'ffmpeg version 7.1 Copyright (c) 2000-2024 the FFmpeg developers'");
    let s = ffmpeg::video_status(Some(&fake));
    assert_eq!(s.path.as_deref(), Some(fake.as_path()));
    assert_eq!(s.version.as_deref(), Some("7.1"));
    assert_eq!(s.line(), "export: mp4/webm ready (ffmpeg 7.1)");
    // Asking again uses the cached version; a folder holding ffmpeg works too.
    assert_eq!(ffmpeg::video_status(Some(&fake)).line(), "export: mp4/webm ready (ffmpeg 7.1)");
    assert_eq!(ffmpeg::video_status(Some(dir.path())).path.as_deref(), Some(fake.as_path()));
    // A program that is not ffmpeg does not make export work.
    let other = script("not-ffmpeg", "echo hello");
    let s = ffmpeg::video_status(Some(&other));
    assert_eq!(s.path.as_deref(), Some(other.as_path()));
    assert!(!s.ready());
    assert_eq!(s.line(), ffmpeg::MISSING_LINE);
}

#[test]
fn video_export_with_ffmpeg_when_available() {
    let Some(bin) = ffmpeg::locate(None) else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let version = ffmpeg::version(&bin).unwrap();
    assert!(!version.is_empty());
    let dir = tempfile::tempdir().unwrap();
    let src = Squares::new(24, 24.0, 65, 48); // odd width → padded
    for fmt in [VideoFormat::Mp4, VideoFormat::Webm] {
        let path = dir.path().join(format!("clip.{}", fmt.ext()));
        let opts = VideoOptions { format: fmt, ffmpeg: bin.clone(), ..Default::default() };
        match export_video(&src, &path, &opts, &Control::none()) {
            Ok(r) => {
                assert!(r.bytes > 0);
                assert_eq!((r.width, r.height), (66, 48));
                assert!(path.is_file());
            }
            // Minimal ffmpeg builds may lack libx264/libvpx: the error must explain.
            Err(e) => assert!(e.message.contains("ffmpeg failed"), "{e}"),
        }
    }
    assert!(no_part_files(dir.path()));
}

#[test]
fn video_with_bad_ffmpeg_path_is_unsupported() {
    let dir = tempfile::tempdir().unwrap();
    let opts = VideoOptions { ffmpeg: dir.path().join("no-ffmpeg"), ..Default::default() };
    let e = export_video(&Squares::new(2, 12.0, 8, 8), &dir.path().join("x.mp4"), &opts, &Control::none()).unwrap_err();
    assert_eq!(e.code, kaer_core::ErrorCode::Unsupported);
    assert!(no_part_files(dir.path()));
}
