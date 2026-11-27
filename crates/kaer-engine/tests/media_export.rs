//! `export`: still, svg, gif, apng, frames, sprite sheet and film jobs finish
//! and decode; video only when ffmpeg is installed; output paths are unique
//! and agents stay inside the workspace.

mod common;

use base64::Engine as _;
use common::*;
use image::AnimationDecoder;
use kaer_core::model::{Ease, Key, Node, Track};
use kaer_core::Scene;
use kaer_engine::CallerKind;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn node(v: Value) -> Node {
    serde_json::from_value(v).expect("node json")
}

fn add(scene: &mut Scene, n: Node) {
    scene.roots.push(n.id.clone());
    scene.nodes.insert(n.id.clone(), n);
}

fn painting() -> Scene {
    let mut s = still("painting", 800, 600);
    add(&mut s, node(json!({"id": "sun", "name": "sun", "type": "ellipse", "x": 400, "y": 300, "rx": 120, "ry": 120, "fill": "#ffcc33"})));
    s
}

/// 160x90 shot, 12 frames at 12 fps, a square sliding right.
fn slide() -> Scene {
    let mut s = shot("shot-01", 160, 90, 12, 12);
    add(&mut s, node(json!({"id": "sq", "name": "sq", "type": "rect", "x": 10, "y": 30, "w": 30, "h": 30, "fill": "#3366ff"})));
    let key = |frame: u32, v: f64| Key { frame, value: json!(v), ease: Ease::Linear };
    s.tracks.push(Track { target: "sq".into(), prop: "x".into(), keys: vec![key(0, 10.0), key(11, 120.0)] });
    s
}

fn path_of(out: &kaer_engine::ToolOutput) -> PathBuf {
    PathBuf::from(out.data["path"].as_str().unwrap_or_else(|| panic!("no path: {} {}", out.text, out.data)))
}

fn exports(e: &kaer_engine::Engine, p: &str) -> PathBuf {
    e.project(p).unwrap().dir().join("exports")
}

#[test]
fn still_image_formats() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Exp", vec![painting()]);
    let out = ok(&e, "export", json!({"project": p, "scene": "painting", "kind": "image", "size": 400, "wait": 60}));
    let path = path_of(&out);
    assert_eq!(path, exports(&e, &p).join("painting-image.png"));
    assert!(out.text.starts_with("job_"), "{}", out.text);
    assert!(out.text.contains(" done · image painting-image.png · 400x300"), "{}", out.text);
    assert_eq!(out.data["status"], json!("done"));
    assert!(out.data["bytes"].as_u64().unwrap() > 100);
    let img = image::open(&path).unwrap();
    assert_eq!((img.width(), img.height()), (400, 300));

    // Same export again → a new file, never overwriting.
    let again = path_of(&ok(&e, "export", json!({"project": p, "scene": "painting", "kind": "image", "size": 400, "wait": 60})));
    assert_ne!(again, path);
    assert!(path.exists() && again.exists());

    for (fmt, ext, mime) in [("jpeg", "jpg", image::ImageFormat::Jpeg), ("webp", "webp", image::ImageFormat::WebP)] {
        let out = ok(&e, "export", json!({"project": p, "scene": "painting", "kind": "image", "format": fmt, "size": 200, "wait": 60}));
        let path = path_of(&out);
        assert_eq!(path.extension().and_then(|x| x.to_str()), Some(ext));
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(image::guess_format(&bytes).unwrap(), mime);
    }

    // A still defaults to kind image at its own size.
    let out = ok(&e, "export", json!({"project": p, "scene": "painting", "wait": true}));
    let img = image::open(path_of(&out)).unwrap();
    assert_eq!((img.width(), img.height()), (800, 600));
}

#[test]
fn svg_is_portable() {
    let (_d, e) = engine();
    let mut s = painting();
    let p = seed_project(&e, "Svg", vec![]);
    // An image node pointing at an imported asset.
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let b64 = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
    // Asset first (library), then the scene that uses it.
    let proj = e.project(&p).unwrap();
    let hash = ok(&e, "library", json!({"project": p, "action": "import", "data": b64})).data["hash"].as_str().unwrap().to_string();
    add(&mut s, node(json!({"id": "pic", "name": "pic", "type": "image", "asset": hash, "x": 10, "y": 10, "w": 64, "h": 64})));
    proj.store.create_scene(&s).unwrap();

    let out = ok(&e, "export", json!({"project": p, "scene": "painting", "kind": "svg", "wait": 60}));
    let path = path_of(&out);
    assert_eq!(path.extension().and_then(|x| x.to_str()), Some("svg"));
    let svg = std::fs::read_to_string(&path).unwrap();
    assert!(svg.contains("<svg"), "{svg}");
    assert!(!svg.contains("kaer:"), "no app-only hrefs left");
    assert!(svg.contains("data:image/png;base64,"), "asset inlined");
    // It parses as SVG on its own.
    resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()).expect("valid svg");
}

#[test]
fn gif_apng_frames_and_sheet() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Anim", vec![slide()]);

    let out = ok(&e, "export", json!({"project": p, "scene": "shot-01", "kind": "gif", "size": 160, "wait": 120}));
    let path = path_of(&out);
    assert!(path.ends_with("shot-01-gif.gif"), "{}", path.display());
    let frames = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()))
        .unwrap()
        .into_frames()
        .collect_frames()
        .unwrap();
    assert_eq!(frames.len(), 12);
    assert_eq!(frames[0].buffer().dimensions(), (160, 90));
    assert_eq!(out.data["frames"], json!(12));
    assert!(out.text.contains("12f 1.00s"), "{}", out.text);

    // Half the frame rate halves the frame count.
    let out = ok(&e, "export", json!({"project": p, "scene": "shot-01", "kind": "gif", "fps": 6, "size": 80, "wait": 120}));
    assert_eq!(out.data["frames"], json!(6));

    let out = ok(&e, "export", json!({"project": p, "scene": "shot-01", "kind": "apng", "size": 160, "wait": 120}));
    let bytes = std::fs::read(path_of(&out)).unwrap();
    assert!(bytes.windows(4).any(|w| w == b"acTL"), "animated PNG");
    let first = image::load_from_memory(&bytes).unwrap();
    assert_eq!((first.width(), first.height()), (160, 90));

    let out = ok(&e, "export", json!({"project": p, "scene": "shot-01", "kind": "frames", "range": [2, 5], "size": 80, "wait": 120}));
    let dir = path_of(&out);
    assert!(dir.is_dir(), "{}", dir.display());
    let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names.len(), 4, "{names:?}");
    assert!(names[0].contains('2') && names[3].contains('5'), "numbered from the range start: {names:?}");
    let img = image::open(dir.join(&names[0])).unwrap();
    assert_eq!((img.width(), img.height()), (80, 45));

    let out = ok(&e, "export", json!({"project": p, "scene": "shot-01", "kind": "sprite_sheet", "columns": 4, "size": 40, "wait": 120}));
    let sheet = image::open(path_of(&out)).unwrap();
    assert!(sheet.width() >= 160 && sheet.height() >= 3 * 22, "{}x{}", sheet.width(), sheet.height());

    let (code, _) = fails(&e, "export", json!({"project": p, "scene": "shot-01", "kind": "gif", "format": "mp4"}));
    assert_eq!(code, "invalid_argument");
    let (code, _) = fails(&e, "export", json!({"project": p, "scene": "shot-01", "kind": "frames", "range": [20, 40]}));
    assert_eq!(code, "invalid_argument");
}

#[test]
fn video_needs_ffmpeg() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Vid", vec![slide()]);
    match kaer_export::ffmpeg::locate(None) {
        Some(_) => {
            let out = ok(&e, "export", json!({"project": p, "scene": "shot-01", "kind": "video", "format": "mp4", "size": 160, "wait": 300}));
            let path = path_of(&out);
            assert!(path.ends_with("shot-01-video.mp4"));
            let bytes = std::fs::read(&path).unwrap();
            assert!(bytes.len() > 100 && &bytes[4..8] == b"ftyp", "an MP4");
        }
        None => {
            let (code, out) = fails(&e, "export", json!({"project": p, "scene": "shot-01", "kind": "video", "format": "mp4"}));
            assert_eq!(code, "unsupported");
            let hint = out.error.as_ref().and_then(|e| e.hint.clone()).unwrap_or_default();
            // The same capability line project info shows.
            assert!(hint.starts_with("export: mp4/webm need ffmpeg — install it or set Settings → Rendering"), "{hint}");
            // Without a kind a shot falls back to a GIF with a warning.
            let out = ok(&e, "export", json!({"project": p, "scene": "shot-01", "size": 80, "wait": 120}));
            assert!(path_of(&out).extension().is_some_and(|x| x == "gif"));
            assert!(out.text.contains("ffmpeg was not found"), "{}", out.text);
            assert!(out.text.contains(kaer_export::ffmpeg::MISSING_LINE), "{}", out.text);
        }
    }
}

#[test]
fn out_paths_and_who_may_write_where() {
    let (dir, e) = engine();
    let p = seed_project(&e, "Out", vec![painting()]);
    let ws = e.workspace().root().to_path_buf();

    // Inside the workspace: fine for an agent; the extension is added.
    let agent = e.open_session("export-test", CallerKind::Agent, None);
    let inside = ws.join("deliveries").join("poster");
    let out = e.call_blocking(&agent, "export", json!({"project": p, "scene": "painting", "kind": "image", "size": 64, "out": inside.display().to_string(), "wait": 60}));
    assert!(!out.is_error(), "{}", out.text);
    assert_eq!(path_of(&out), ws.join("deliveries").join("poster.png"));

    // Outside the workspace: denied for agents, before any job starts.
    let outside = dir.path().join("elsewhere").join("poster.png");
    let out = e.call_blocking(&agent, "export", json!({"project": p, "scene": "painting", "kind": "image", "out": outside.display().to_string(), "wait": 60}));
    assert_eq!(out.error.as_ref().map(|x| x.code.as_str()), Some("denied"), "{}", out.text);
    assert_eq!(out.error.as_ref().and_then(|x| x.at.clone()).as_deref(), Some("out"));
    assert!(!outside.exists());
    let out = e.call_blocking(&agent, "export", json!({"project": p, "scene": "painting", "kind": "image", "out": "relative/poster.png"}));
    assert!(out.is_error());
    let sneaky = ws.join("..").join("escape.png");
    let out = e.call_blocking(&agent, "export", json!({"project": p, "scene": "painting", "kind": "image", "out": sneaky.display().to_string()}));
    assert!(out.is_error(), "{}", out.text);

    // The person may write anywhere.
    let out = ok(&e, "export", json!({"project": p, "scene": "painting", "kind": "image", "size": 64, "out": outside.display().to_string(), "wait": 60}));
    assert_eq!(path_of(&out), outside);
    assert!(Path::new(&outside).exists());
}

#[test]
fn film_exports_with_subtitle_sidecars() {
    let (_d, e) = engine();
    let mut a = slide();
    a.shot.dialogue = "HANA: Wait for me!".into();
    let mut b = shot("shot-02", 160, 90, 12, 6);
    b.shot.dialogue = "KAI: Hurry up.".into();
    let p = seed_project(&e, "Film", vec![a, b, painting()]);
    let out = ok(&e, "export", json!({"project": p, "kind": "film", "format": "gif", "size": 160, "wait": 120}));
    let path = path_of(&out);
    assert_eq!(path.extension().and_then(|x| x.to_str()), Some("gif"));
    let paths: Vec<String> = out.data["paths"].as_array().expect("paths").iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert!(paths.iter().any(|p| p.ends_with(".srt")) && paths.iter().any(|p| p.ends_with(".vtt")), "{paths:?}");
    let srt = std::fs::read_to_string(path.with_extension("srt")).unwrap();
    assert!(srt.contains("Wait for me!") && srt.contains("Hurry up."), "{srt}");
    let vtt = std::fs::read_to_string(path.with_extension("vtt")).unwrap();
    assert!(vtt.starts_with("WEBVTT"), "{vtt}");
    assert!(vtt.contains(" --> "), "{vtt}");
    // 18 frames at 12 fps = 1.5 s; GIF films play at 12 fps.
    assert_eq!(out.data["frames"], json!(18));

    let empty = seed_project(&e, "Empty", vec![painting()]);
    let (code, _) = fails(&e, "export", json!({"project": empty, "kind": "film"}));
    assert_eq!(code, "not_found");
}

#[test]
fn scale_sizes_by_a_factor() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Scale", vec![painting(), slide()]);
    let out = ok(&e, "export", json!({"project": p, "scene": "painting", "kind": "image", "scale": 0.5, "wait": 60}));
    let img = image::open(path_of(&out)).unwrap();
    assert_eq!((img.width(), img.height()), (400, 300));
    let out = ok(&e, "export", json!({"project": p, "scene": "shot-01", "kind": "gif", "scale": 2, "wait": 120}));
    assert_eq!((&out.data["width"], &out.data["height"]), (&json!(320), &json!(180)));
    let at = |args: Value| fails(&e, "export", args).1.error.and_then(|x| x.at);
    assert_eq!(at(json!({"project": p, "scene": "painting", "scale": 2, "size": 400})).as_deref(), Some("scale"), "not both");
    assert_eq!(at(json!({"project": p, "scene": "painting", "scale": 0})).as_deref(), Some("scale"));
    assert_eq!(at(json!({"project": p, "scene": "painting", "scale": 20})).as_deref(), Some("scale"), "16000 px is past the 8192 px limit");
    // The error speaks of the scale given and the scales that fit this scene.
    let err = fails(&e, "export", json!({"project": p, "scene": "painting", "scale": 20})).1.error.unwrap();
    assert_eq!(err.message, "scale 20 makes the longest edge 16000 px");
    assert_eq!(err.hint.as_deref(), Some("exports are 16–8192 px on the longest edge: use scale 0.02–10.24 here"));
    assert_eq!(at(json!({"project": p, "scene": "painting", "size": 9000})).as_deref(), Some("size"));
}
