//! `film`: the plan over three shots, audio clips (add/update/remove/lanes)
//! and subtitles (dialogue and explicit cues), stored in the project meta.

mod common;

use common::*;
use serde_json::json;

/// A mono 16-bit PCM WAV of `ms` milliseconds of silence.
fn wav(ms: u32) -> Vec<u8> {
    let rate = 8000u32;
    let samples = rate * ms / 1000;
    let data_len = samples * 2;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    b.resize(b.len() + data_len as usize, 0);
    b
}

fn three_shots() -> Vec<kaer_core::Scene> {
    let mut a = shot("shot-01", 320, 180, 24, 24);
    a.name = "Opening".into();
    a.shot.dialogue = "HANA: Wait for me!".into();
    let b = shot("shot-02", 320, 180, 24, 48);
    let mut c = shot("shot-03", 320, 180, 24, 72);
    c.shot.dialogue = "KAI: Hurry up.\nHANA: Coming!".into();
    vec![a, still("poster", 320, 180), b, c]
}

#[test]
fn plan_of_three_shots() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Film", three_shots());
    let out = ok(&e, "film", json!({"project": p, "action": "get"}));
    let first = out.text.lines().next().unwrap();
    assert_eq!(first, "film · 3 shots · 144f @24fps (6.00s) · audio 0 clips (0 lanes) · subtitles off · 3 cues", "{}", out.text);
    assert!(out.text.contains("1. shot-01 \"Opening\" f0–23 · 1.00s · 1 line of dialogue"), "{}", out.text);
    assert!(out.text.contains("2. shot-02 \"shot-02\" f24–71 · 2.00s"), "{}", out.text);
    assert!(out.text.contains("3. shot-03 \"shot-03\" f72–143 · 3.00s · 2 lines of dialogue"), "{}", out.text);
    assert!(!out.text.contains("poster"), "stills are not in the film");
    let shots = out.data["shots"].as_array().unwrap();
    assert_eq!(shots.len(), 3);
    assert_eq!(shots[2]["start_frame"], json!(72));
    assert_eq!(out.data["total_frames"], json!(144));
    assert_eq!(out.data["duration_s"], json!(6.0));
    assert_eq!(out.data["subtitles"]["cues"], json!(3));
}

#[test]
fn audio_clips() {
    let (dir, e) = engine();
    let p = seed_project(&e, "Film", three_shots());
    let file = dir.path().join("theme.wav");
    std::fs::write(&file, wav(2000)).unwrap();
    let mut rx = e.events().subscribe();

    let added = ok(&e, "film", json!({"project": p, "action": "audio_add", "path": file.display().to_string(), "start": 24, "gain_db": -6, "name": "theme"}));
    let id = added.data["clip"]["id"].as_str().expect("clip id").to_string();
    assert!(id.starts_with("au_"), "{id}");
    assert_eq!(added.text, format!("added audio {id} \"theme\" · lane 0 · f24 (1.00s) · -6 dB · 2.00s"));
    let hash = added.data["clip"]["asset"].as_str().unwrap().to_string();
    let mut changed = 0;
    while let Ok(ev) = rx.try_recv() {
        changed += (serde_json::to_value(&ev).unwrap()["type"] == json!("project.changed")) as usize;
    }
    assert!(changed >= 1);

    // A second clip from the asset hash, on lane 1.
    let second = ok(&e, "film", json!({"project": p, "action": "audio_add", "asset": hash, "lane": 1, "duration_ms": 500, "name": "sting"}));
    let id2 = second.data["clip"]["id"].as_str().unwrap().to_string();
    assert!(second.text.contains("lane 1 · f0 (0.00s) · plays 0.50s"), "{}", second.text);

    let plan = ok(&e, "film", json!({"project": p, "action": "get"}));
    assert!(plan.text.lines().next().unwrap().contains("audio 2 clips (2 lanes)"), "{}", plan.text);
    assert_eq!(plan.data["audio"].as_array().map(Vec::len), Some(2));
    let stored = e.project(&p).unwrap().store.meta().unwrap();
    assert_eq!(stored.film.audio.len(), 2);
    assert_eq!(stored.film.audio[0].start, 24);
    assert_eq!(stored.film.audio[0].gain_db, -6.0);

    let upd = ok(&e, "film", json!({"project": p, "action": "audio_update", "id": id, "start": 48, "lane": 2, "gain_db": 0}));
    assert!(upd.text.starts_with(&format!("updated audio {id} \"theme\" · lane 2 · f48 (2.00s)")), "{}", upd.text);
    // By name works too.
    ok(&e, "film", json!({"project": p, "action": "audio_update", "id": "theme", "offset_ms": 250}));
    assert_eq!(e.project(&p).unwrap().store.meta().unwrap().film.audio[0].offset_ms, 250);

    let gone = ok(&e, "film", json!({"project": p, "action": "audio_remove", "id": id2}));
    assert!(gone.text.ends_with("1 clip left"), "{}", gone.text);

    let (code, out) = fails(&e, "film", json!({"project": p, "action": "audio_remove", "id": "au_nope"}));
    assert_eq!(code, "not_found", "{}", out.text);
    let (code, _) = fails(&e, "film", json!({"project": p, "action": "audio_add", "path": "theme.wav"}));
    assert_eq!(code, "invalid_argument");
    let (code, _) = fails(&e, "film", json!({"project": p, "action": "audio_update", "id": id, "gain_db": 99}));
    assert_eq!(code, "invalid_argument");
    // An image is not audio.
    let png = dir.path().join("pic.png");
    image::RgbaImage::new(4, 4).save(&png).unwrap();
    let (code, out) = fails(&e, "film", json!({"project": p, "action": "audio_add", "path": png.display().to_string()}));
    assert_eq!(code, "invalid_argument", "{}", out.text);
}

#[test]
fn subtitles_from_dialogue_and_cues() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Film", three_shots());
    let out = ok(&e, "film", json!({"project": p, "action": "subtitles", "enabled": true}));
    assert_eq!(out.text, "subtitles on · 3 cues (3 from dialogue, 0 explicit)");
    assert!(e.project(&p).unwrap().store.meta().unwrap().film.subtitles);

    let out = ok(&e, "film", json!({"project": p, "action": "subtitles", "cues": [{"start": 0, "end": 12, "text": "Long ago…"}, {"start": 130, "end": 140, "text": "The end"}]}));
    assert_eq!(out.text, "subtitles on · 5 cues (3 from dialogue, 2 explicit)");

    let out = ok(&e, "film", json!({"project": p, "action": "subtitles", "dialogue": false, "enabled": false}));
    assert!(out.text.starts_with("subtitles off · 2 cues (0 from dialogue — dialogue off, 2 explicit)"), "{}", out.text);
    assert!(out.text.contains(".srt/.vtt"), "{}", out.text);

    let plan = ok(&e, "film", json!({"project": p, "action": "get"}));
    assert_eq!(plan.data["subtitles"]["explicit"][1], json!({"start": 130, "end": 140, "text": "The end"}));

    let (code, out) = fails(&e, "film", json!({"project": p, "action": "subtitles", "cues": [{"start": 10, "end": 5, "text": "x"}]}));
    assert_eq!(code, "invalid_argument");
    assert_eq!(out.error.as_ref().and_then(|e| e.at.clone()).as_deref(), Some("cues[0].end"));
    let (code, _) = fails(&e, "film", json!({"project": p, "action": "subtitles"}));
    assert_eq!(code, "invalid_argument");

    let late = ok(&e, "film", json!({"project": p, "action": "subtitles", "cues": [{"start": 500, "end": 520, "text": "after"}]}));
    assert!(late.text.contains("start after the film ends"), "{}", late.text);
}

#[test]
fn empty_film_has_a_hint() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Film", vec![still("poster", 100, 100)]);
    let out = ok(&e, "film", json!({"project": p, "action": "get"}));
    assert!(out.text.starts_with("film · 0 shots · 0f"), "{}", out.text);
    assert!(out.text.contains("no shots yet"), "{}", out.text);
}

#[test]
fn render_shows_film_frames_as_the_export_draws_them() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Film", three_shots());
    let out = ok(&e, "render", json!({"project": p, "film": true, "frames": [0, 30, 100], "size": 600}));
    assert_eq!(out.images.len(), 1, "{}", out.text);
    assert!(out.text.starts_with("film frames 0,30,100 · "), "{}", out.text);
    assert!(out.text.contains(" · 144f @24fps · subtitles off"), "{}", out.text);
    let label = |c: &serde_json::Value| format!("{} f{}", c["shot"].as_str().unwrap_or("?"), c["shot_frame"]);
    let labels: Vec<String> = out.data["cells"].as_array().expect("cells").iter().map(label).collect();
    assert_eq!(labels, ["shot-01 f0", "shot-02 f6", "shot-03 f28"]);
    assert!(out.text.contains("\n- 30 (1.25s): shot-02 f6"), "{}", out.text);
    assert_eq!(out.data["cells"][0]["subtitle"], json!(null), "subtitles are off");

    // at: the frame showing at each time (seconds of film time).
    let out = ok(&e, "render", json!({"project": p, "film": true, "at": [1.5, 0]}));
    assert_eq!(out.data["frames"], json!([36, 0]));
    assert_eq!(label(&out.data["cells"][0]), "shot-02 f12");

    // Subtitles show exactly where the export burns them: with the film's subtitles on.
    ok(&e, "film", json!({"project": p, "action": "subtitles", "enabled": true}));
    let out = ok(&e, "render", json!({"project": p, "film": true, "frames": [0, 30, 100]}));
    assert!(out.text.contains("subtitles on"), "{}", out.text);
    assert!(out.text.contains("\n- 0 (0s): shot-01 f0 · \"Wait for me!\""), "{}", out.text);
    let subs: Vec<serde_json::Value> = out.data["cells"].as_array().unwrap().iter().map(|c| c["subtitle"].clone()).collect();
    assert_eq!(subs, [json!("Wait for me!"), json!(null), json!("Hurry up.")]);

    let at = |args: serde_json::Value| fails(&e, "render", args).1.error.and_then(|x| x.at);
    assert_eq!(at(json!({"project": p, "film": true, "at": [-1]})).as_deref(), Some("at[0]"));
    // Malformed entries say how to write them.
    for bad in [json!({"project": p, "film": true, "at": [-1]}), json!({"project": p, "film": true, "frames": [-1]})] {
        let err = fails(&e, "render", bad.clone()).1.error.unwrap();
        assert!(err.hint.as_deref().is_some_and(|h| h.contains("e.g.")), "{bad}: {err:?}");
    }
    assert_eq!(at(json!({"project": p, "film": true, "at": [6]})).as_deref(), Some("at[0]"), "6 s is the end of a 6 s film");
    assert_eq!(at(json!({"project": p, "film": true, "frames": [144]})).as_deref(), Some("frames[0]"));
    assert_eq!(at(json!({"project": p, "film": true, "frames": [1], "at": [1]})).as_deref(), Some("at"));
    assert_eq!(at(json!({"project": p, "scene": "shot-01", "at": [1]})).as_deref(), Some("at"), "at needs film:true");
    let empty = seed_project(&e, "Empty", vec![still("poster", 100, 100)]);
    assert_eq!(fails(&e, "render", json!({"project": empty, "film": true})).0, "not_found");
}

#[test]
fn film_sheets_burn_subtitles_like_the_export() {
    let dir = tempfile::tempdir().unwrap();
    let e = kaer_engine::Engine::open(kaer_engine::EngineOptions { fonts: true, ..kaer_engine::EngineOptions::isolated(dir.path()) }).unwrap();
    if e.renderer().font_count() == 0 {
        eprintln!("no system fonts here, so no subtitle can be drawn; skipping the pixel check");
        return;
    }
    let p = seed_project(&e, "Film", three_shots());
    let dark = |out: &kaer_engine::ToolOutput| {
        let img = image::load_from_memory(&out.images[0].bytes).unwrap().to_rgba8();
        img.pixels().filter(|px| px[0] < 90 && px[1] < 90 && px[2] < 90).count()
    };
    let off = dark(&ok(&e, "render", json!({"project": p, "film": true, "frames": [0], "size": 480})));
    ok(&e, "film", json!({"project": p, "action": "subtitles", "enabled": true}));
    let on = dark(&ok(&e, "render", json!({"project": p, "film": true, "frames": [0], "size": 480})));
    // The subtitle's dark outline over the white shot.
    assert!(on > off + 50, "dark pixels: {on} with the subtitle, {off} without");
}

#[test]
fn audio_add_refuses_what_is_not_audio_before_recording_it() {
    let (dir, e) = engine();
    let p = seed_project(&e, "Film", three_shots());
    let assets = |e: &std::sync::Arc<kaer_engine::Engine>| ok(e, "library", json!({"project": p, "action": "list", "kind": "assets"})).data;
    let before = assets(&e);
    let png = dir.path().join("pic.png");
    image::RgbaImage::new(4, 4).save(&png).unwrap();
    // An image under an audio name: caught by its content, after the store's path check.
    let disguised = dir.path().join("voice.wav");
    std::fs::copy(&png, &disguised).unwrap();
    for file in [&png, &disguised] {
        let (code, out) = fails(&e, "film", json!({"project": p, "action": "audio_add", "path": file.display().to_string()}));
        assert_eq!(code, "invalid_argument", "{}", out.text);
        let err = out.error.clone().unwrap();
        assert!(err.message.contains("image/png, not audio"), "{err:?}");
        assert_eq!(err.at.as_deref(), Some("path"));
        assert!(err.hint.as_deref().is_some_and(|h| h.contains("WAV")), "{err:?}");
    }
    assert_eq!(assets(&e), before, "nothing was added to the library");
    assert!(e.project(&p).unwrap().store.list_assets(None).unwrap().is_empty());
    assert!(e.project(&p).unwrap().store.meta().unwrap().film.audio.is_empty());
}

#[test]
fn get_lists_the_planned_subtitles() {
    let (_d, e) = engine();
    let p = seed_project(&e, "Film", three_shots());
    ok(&e, "film", json!({"project": p, "action": "subtitles", "cues": [{"start": 30, "end": 40, "text": "Meanwhile"}]}));
    let out = ok(&e, "film", json!({"project": p, "action": "get"}));
    let subs = &out.data["subtitles"];
    assert_eq!(
        subs["planned"],
        json!([
            {"start": 0, "end": 24, "text": "Wait for me!", "source": "dialogue", "shot": "shot-01"},
            {"start": 30, "end": 40, "text": "Meanwhile", "source": "explicit", "shot": "shot-02"},
            {"start": 72, "end": 108, "text": "Hurry up.", "source": "dialogue", "shot": "shot-03"},
            {"start": 108, "end": 144, "text": "Coming!", "source": "dialogue", "shot": "shot-03"},
        ]),
        "{}",
        subs
    );
    assert_eq!(subs["explicit"], json!([{"start": 30, "end": 40, "text": "Meanwhile"}]), "the UI reads explicit as before");
    assert!(subs.get("planned_more").is_none());

    ok(&e, "film", json!({"project": p, "action": "subtitles", "dialogue": false}));
    let out = ok(&e, "film", json!({"project": p, "action": "get"}));
    assert_eq!(out.data["subtitles"]["planned"], json!([{"start": 30, "end": 40, "text": "Meanwhile", "source": "explicit", "shot": "shot-02"}]));
}

/// A mono 16-bit 8 kHz WAV: each `(ms, amplitude)` part is a 440 Hz sine
/// (amplitude 0 = silence).
fn sine_wav(parts: &[(u32, f64)]) -> Vec<u8> {
    let rate = 8000u32;
    let mut pcm = Vec::new();
    let mut n = 0u64;
    for &(ms, amp) in parts {
        for _ in 0..rate * ms / 1000 {
            let v = amp * (2.0 * std::f64::consts::PI * 440.0 * n as f64 / rate as f64).sin();
            pcm.extend_from_slice(&((v * 32767.0).round() as i16).to_le_bytes());
            n += 1;
        }
    }
    let mut b = wav(0);
    let len = pcm.len() as u32;
    b[4..8].copy_from_slice(&(36 + len).to_le_bytes());
    b[40..44].copy_from_slice(&len.to_le_bytes());
    b.extend_from_slice(&pcm);
    b
}

#[test]
fn audio_levels_follow_the_mix() {
    let (dir, e) = engine();
    let p = seed_project(&e, "Film", three_shots());
    let (code, out) = fails(&e, "film", json!({"project": p, "action": "audio_levels"}));
    assert_eq!(code, "not_found", "{}", out.text);
    assert!(out.error.unwrap().hint.unwrap().contains("audio_add"));

    // 1 s silence, 1 s tone, 1 s silence, starting at film frame 24 (1 s):
    // the tone plays over film 2–3 s, frames 48–71.
    let file = dir.path().join("burst.wav");
    std::fs::write(&file, sine_wav(&[(1000, 0.0), (1000, 0.5), (1000, 0.0)])).unwrap();
    let clip = ok(&e, "film", json!({"project": p, "action": "audio_add", "path": file.display().to_string(), "start": 24, "name": "voice"}));
    let id = clip.data["clip"]["id"].as_str().unwrap().to_string();

    let levels = |args: serde_json::Value| -> (kaer_engine::ToolOutput, Vec<f64>) {
        let out = ok(&e, "film", args);
        let l = out.data["levels"].as_array().expect("levels").iter().map(|v| v.as_f64().unwrap()).collect();
        (out, l)
    };
    let (out, l) = levels(json!({"project": p, "action": "audio_levels"}));
    assert_eq!(l.len(), 144, "{}", out.text);
    assert_eq!(out.data["fps"], json!(24.0));
    assert_eq!(out.data["from"], json!(0));
    assert_eq!(out.data["next"], json!(null));
    for (f, v) in l.iter().enumerate() {
        if (49..=70).contains(&f) {
            assert!(*v > 0.6, "frame {f} is in the tone: {v}");
        } else if !(47..=73).contains(&f) {
            assert!(*v < 0.05, "frame {f} is silent: {v}");
        }
    }
    let lines: Vec<&str> = out.text.lines().collect();
    assert!(lines[0].starts_with("audio levels · film f0–143 @24fps · 1 of 1 clip heard · 00–99"), "{}", out.text);
    assert_eq!(lines.len(), 1 + 6 + 1, "header, one line per second, peak: {}", out.text);
    assert!(lines[1].starts_with("0:00 f0 00 00 "), "{}", out.text);
    assert!(lines[3].starts_with("0:02 f48 ") && lines[3].split(' ').nth(3).is_some_and(|v| v.parse::<u32>().unwrap() > 60), "{}", out.text);
    assert_eq!(lines[3].split(' ').count(), 2 + 24, "{}", lines[3]);
    assert!(lines[7].starts_with("peak ") && lines[7].contains(" at f"), "{}", out.text);

    // The clip's offset is respected: from 1 s into the file, the tone is at film 1–2 s.
    ok(&e, "film", json!({"project": p, "action": "audio_update", "id": id, "offset_ms": 1000}));
    let (_, l) = levels(json!({"project": p, "action": "audio_levels"}));
    assert!(l[25..=46].iter().all(|v| *v > 0.6), "{l:?}");
    assert!(l[..23].iter().chain(&l[49..]).all(|v| *v < 0.05), "{l:?}");

    // A shot: shot-local frames at the shot's fps (shot-02 starts at film 1 s).
    let (out, l) = levels(json!({"project": p, "action": "audio_levels", "scene": "shot-02"}));
    assert_eq!(l.len(), 48);
    assert_eq!(out.data["scene"], json!("shot-02"));
    assert!(l[1..=22].iter().all(|v| *v > 0.6), "{l:?}");
    assert!(l[25..].iter().all(|v| *v < 0.05), "{l:?}");
    assert!(out.text.starts_with("audio levels · shot-02 f0–47 @24fps (film 1.00–3.00s)"), "{}", out.text);

    // A window, with `to` exclusive.
    let (out, l) = levels(json!({"project": p, "action": "audio_levels", "from": 20, "to": 30}));
    assert_eq!(l.len(), 10);
    assert_eq!(out.data["from"], json!(20));
    assert_eq!(out.data["to"], json!(30));
    assert!(l[..3].iter().all(|v| *v < 0.05) && l[6..].iter().all(|v| *v > 0.6), "{l:?}");

    let at = |args: serde_json::Value| fails(&e, "film", args).1.error.and_then(|x| x.at);
    assert_eq!(at(json!({"project": p, "action": "audio_levels", "from": 144})).as_deref(), Some("from"));
    assert_eq!(at(json!({"project": p, "action": "audio_levels", "from": 10, "to": 10})).as_deref(), Some("to"));
    assert_eq!(at(json!({"project": p, "action": "audio_levels", "scene": "poster"})).as_deref(), Some("scene"));
    assert_eq!(at(json!({"project": p, "action": "audio_levels", "frames": 3})).as_deref(), Some("frames"));
}

#[test]
fn audio_levels_come_in_pages_and_explain_unreadable_audio() {
    let (dir, e) = engine();
    let p = seed_project(&e, "Film", vec![shot("long", 160, 90, 24, 2500)]);
    let file = dir.path().join("hum.wav");
    std::fs::write(&file, sine_wav(&[(2000, 0.25)])).unwrap();
    ok(&e, "film", json!({"project": p, "action": "audio_add", "path": file.display().to_string()}));
    let out = ok(&e, "film", json!({"project": p, "action": "audio_levels"}));
    assert_eq!(out.data["levels"].as_array().map(Vec::len), Some(2000));
    assert_eq!(out.data["next"], json!(2000));
    let last = out.text.lines().last().unwrap();
    assert!(last.starts_with("500 more: film {"), "{}", out.text);
    assert!(out.text.len() < 9000, "{} bytes", out.text.len());
    // The line is the exact next call.
    let next: serde_json::Value = serde_json::from_str(last.trim_start_matches("500 more: film ")).unwrap();
    assert_eq!(next, json!({"action": "audio_levels", "project": p, "from": 2000}));
    let rest = ok(&e, "film", next);
    assert_eq!(rest.data["levels"].as_array().map(Vec::len), Some(500));
    assert_eq!(rest.data["next"], json!(null));
    assert!(!rest.text.contains(" more: film "), "{}", rest.text);
    // A shot and an end carry over into the next call.
    let out = ok(&e, "film", json!({"project": p, "action": "audio_levels", "scene": "long", "from": 100, "to": 2300}));
    let last = out.text.lines().last().unwrap();
    let next: serde_json::Value = serde_json::from_str(last.trim_start_matches("200 more: film ")).unwrap_or_else(|_| panic!("{last}"));
    assert_eq!(next, json!({"action": "audio_levels", "project": p, "scene": "long", "from": 2100, "to": 2300}));
    assert_eq!(ok(&e, "film", next).data["levels"].as_array().map(Vec::len), Some(200));

    // Audio no decoder can read: a clear error naming the clip, with a hint.
    let junk = dir.path().join("junk.mp3");
    std::fs::write(&junk, b"ID3\x03\x00\x00\x00\x00\x00\x00not really an mp3").unwrap();
    let added = ok(&e, "film", json!({"project": p, "action": "audio_add", "path": junk.display().to_string(), "name": "junk"}));
    let id = added.data["clip"]["id"].as_str().unwrap().to_string();
    let (_, out) = fails(&e, "film", json!({"project": p, "action": "audio_levels"}));
    let err = out.error.unwrap();
    assert!(err.message.starts_with(&format!("audio {id} \"junk\": ")), "{err:?}");
    assert!(err.hint.as_deref().is_some_and(|h| !h.is_empty()), "{err:?}");
}
