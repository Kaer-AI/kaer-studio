//! JobManager behaviour, film planning, subtitles and film export.

mod common;

use common::Squares;
use kaer_core::{AudioClip, KaerError, Scene, SceneKind};
use kaer_export::film::{film_shots, split_cue_text, srt_time, strip_speaker};
use kaer_export::*;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

const LONG: Duration = Duration::from_secs(20);

fn ok_result() -> JobResult {
    JobResult { mime: "image/gif".into(), frames: 3, ..Default::default() }
}

#[test]
fn job_runs_to_done_and_wait_returns_result() {
    let jobs = JobManager::default();
    let id = jobs.submit("gif", "shot-01.gif", |ctx| {
        ctx.progress(0.5, "half");
        Ok(ok_result())
    });
    assert_eq!(id, "job_1");
    let info = jobs.wait(&id, LONG).unwrap();
    assert_eq!(info.status, JobStatus::Done);
    assert_eq!(info.progress, 1.0);
    assert_eq!(info.result.unwrap().frames, 3);
    assert_eq!(info.kind, "gif");
    assert!(info.finished_ms.is_some() && info.started_ms.is_some());
    assert!(jobs.get("job_99").is_err());
    assert_eq!(jobs.wait("nope", LONG).unwrap_err().code, kaer_core::ErrorCode::NotFound);
}

#[test]
fn failures_and_panics_are_reported() {
    let jobs = JobManager::default();
    let a = jobs.submit("video", "a", |_| Err(KaerError::unsupported("no ffmpeg").with_hint("install it")));
    let b = jobs.submit("video", "b", |_| -> kaer_core::Result<JobResult> { panic!("kaboom") });
    let ia = jobs.wait(&a, LONG).unwrap();
    assert_eq!(ia.status, JobStatus::Failed);
    assert_eq!(ia.error.unwrap().hint.as_deref(), Some("install it"));
    let ib = jobs.wait(&b, LONG).unwrap();
    assert_eq!(ib.status, JobStatus::Failed);
    assert!(ib.error.unwrap().message.contains("kaboom"));
    // The manager still works afterwards.
    let c = jobs.submit("gif", "c", |_| Ok(ok_result()));
    assert_eq!(jobs.wait(&c, LONG).unwrap().status, JobStatus::Done);
}

#[test]
fn queueing_respects_max_concurrent() {
    let jobs = JobManager::new(1);
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let first = jobs.submit("gif", "first", move |_| {
        started_tx.send(()).unwrap();
        release_rx.recv_timeout(LONG).unwrap();
        Ok(ok_result())
    });
    started_rx.recv_timeout(LONG).unwrap();
    let second = jobs.submit("gif", "second", |_| Ok(ok_result()));
    assert_eq!(jobs.get(&first).unwrap().status, JobStatus::Running);
    assert_eq!(jobs.get(&second).unwrap().status, JobStatus::Queued);
    assert_eq!(jobs.running(), 1);
    // wait times out while blocked, with a useful error.
    let e = jobs.wait(&second, Duration::from_millis(50)).unwrap_err();
    assert_eq!(e.code, kaer_core::ErrorCode::Timeout);
    // Recent first.
    let list: Vec<String> = jobs.list().into_iter().map(|j| j.id).collect();
    assert_eq!(list, vec![second.clone(), first.clone()]);
    release_tx.send(()).unwrap();
    assert_eq!(jobs.wait(&second, LONG).unwrap().status, JobStatus::Done);
    assert_eq!(jobs.get(&first).unwrap().status, JobStatus::Done);
}

#[test]
fn cancel_queued_and_running_jobs() {
    let jobs = JobManager::new(1);
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let running = jobs.submit("film", "running", move |ctx| {
        started_tx.send(()).unwrap();
        // A pipeline-style loop that honours the cancel flag.
        let src = Squares::new(100_000, 24.0, 4, 4);
        let r = pipeline::run(&src, &ctx.control(), |_, img| Ok(img), |_, _| {
            std::thread::sleep(Duration::from_millis(1));
            Ok(())
        });
        r.map(|_| ok_result())
    });
    started_rx.recv_timeout(LONG).unwrap();
    let queued = jobs.submit("gif", "queued", |_| Ok(ok_result()));
    let q = jobs.cancel(&queued).unwrap();
    assert_eq!(q.status, JobStatus::Cancelled);
    let r = jobs.cancel(&running).unwrap();
    assert_eq!(r.status, JobStatus::Running);
    let done = jobs.wait(&running, LONG).unwrap();
    assert_eq!(done.status, JobStatus::Cancelled);
    // Cancelling a finished job changes nothing.
    assert_eq!(jobs.cancel(&running).unwrap().status, JobStatus::Cancelled);
    assert_eq!(jobs.get(&queued).unwrap().status, JobStatus::Cancelled);
}

#[test]
fn cancel_flag_reaches_the_job() {
    let jobs = JobManager::default();
    let seen = Arc::new(AtomicBool::new(false));
    let seen2 = seen.clone();
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let id = jobs.submit("gif", "x", move |ctx| {
        started_tx.send(()).unwrap();
        while !ctx.is_cancelled() {
            std::thread::sleep(Duration::from_millis(2));
        }
        seen2.store(ctx.cancel_flag().load(Ordering::SeqCst), Ordering::SeqCst);
        Err(cancelled())
    });
    started_rx.recv_timeout(LONG).unwrap();
    jobs.cancel(&id).unwrap();
    assert_eq!(jobs.wait(&id, LONG).unwrap().status, JobStatus::Cancelled);
    assert!(seen.load(Ordering::SeqCst));
}

#[test]
fn subscribers_see_every_state_and_throttled_progress() {
    let jobs = JobManager::default();
    let events = Arc::new(Mutex::new(Vec::<(String, JobStatus, f64)>::new()));
    let ev = events.clone();
    let sub = jobs.subscribe(move |e: &JobEvent| ev.lock().push((e.id.clone(), e.status, e.progress)));
    let id = jobs.submit("gif", "x", |ctx| {
        for i in 0..1000 {
            ctx.progress(i as f64 / 1000.0, "working");
        }
        Ok(ok_result())
    });
    jobs.wait(&id, LONG).unwrap();
    let got = events.lock().clone();
    let statuses: Vec<JobStatus> = got.iter().map(|e| e.1).collect();
    assert_eq!(statuses.first(), Some(&JobStatus::Queued));
    assert!(statuses.contains(&JobStatus::Running));
    assert_eq!(statuses.last(), Some(&JobStatus::Done));
    let progress_events = got.iter().filter(|e| e.1 == JobStatus::Running).count();
    assert!(progress_events < 50, "progress was not throttled: {progress_events}");
    jobs.unsubscribe(sub);
    let id2 = jobs.submit("gif", "y", |_| Ok(ok_result()));
    jobs.wait(&id2, LONG).unwrap();
    assert!(events.lock().iter().all(|e| e.0 != id2));
}

#[test]
fn job_info_serialises_like_the_event() {
    let jobs = JobManager::default();
    let id = jobs.submit("gif", "t", |_| Ok(ok_result()));
    let info = jobs.wait(&id, LONG).unwrap();
    let v = serde_json::to_value(&info).unwrap();
    assert_eq!(v["status"], "done");
    assert_eq!(v["id"], id.as_str());
    assert_eq!(v["result"]["mime"], "image/gif");
    assert!(v.get("error").is_none());
}

#[test]
fn history_is_bounded() {
    let jobs = JobManager::with_history(2, 3);
    let ids: Vec<String> = (0..6).map(|i| jobs.submit("gif", &format!("{i}"), |_| Ok(ok_result()))).collect();
    for id in &ids {
        let _ = jobs.wait(id, LONG);
    }
    let list = jobs.list();
    assert_eq!(list.len(), 3);
    assert_eq!(list[0].id, ids[5]);
}

// ───────────────────────────── film ─────────────────────────────

fn shot(id: &str, frames: u32, fps: f64, dialogue: &str) -> ShotInfo {
    ShotInfo { id: id.into(), frames, fps, dialogue: dialogue.into() }
}

#[test]
fn plan_places_shots_end_to_end() {
    let p = plan(&[shot("a", 72, 24.0, ""), shot("b", 36, 12.0, ""), shot("c", 30, 30.0, "")], 24.0).unwrap();
    let starts: Vec<u32> = p.shots.iter().map(|s| s.start_frame).collect();
    let lens: Vec<u32> = p.shots.iter().map(|s| s.frames).collect();
    assert_eq!(starts, vec![0, 72, 144]);
    assert_eq!(lens, vec![72, 72, 24]);
    assert_eq!(p.total_frames, 168);
    assert!((p.duration_s - 7.0).abs() < 1e-9);
    assert!((p.shots[1].start_s - 3.0).abs() < 1e-9);
    assert!(p.cues.is_empty());
    assert!(plan(&[], 0.0).is_err());
    assert_eq!(plan(&[], 24.0).unwrap().total_frames, 0);
}

#[test]
fn shots_come_from_scenes_in_storyboard_order() {
    let mut s1 = Scene::new("shot-02", "B", SceneKind::Shot, 640, 360, 24);
    s1.order = 2;
    s1.shot.dialogue = "HANA: Wait!".into();
    let mut s2 = Scene::new("shot-01", "A", SceneKind::Shot, 640, 360, 24);
    s2.order = 1;
    let still = Scene::new("sheet", "Sheet", SceneKind::Still, 640, 360, 24);
    let scenes = vec![s1, still, s2];
    let shots = film_shots(&scenes);
    assert_eq!(shots.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["shot-01", "shot-02"]);
    let info: Vec<ShotInfo> = shots.iter().map(|s| ShotInfo::from_scene(s)).collect();
    assert_eq!(info[0].frames, 72);
    let p = plan(&info, 24.0).unwrap();
    assert_eq!(p.cues.len(), 1);
    assert_eq!(p.cues[0].text, "Wait!");
    assert!((p.cues[0].start - 3.0).abs() < 1e-9);
}

#[test]
fn speaker_labels_and_line_splitting() {
    assert_eq!(strip_speaker("HANA: Wait for me!"), "Wait for me!");
    assert_eq!(strip_speaker("DR. KIM (V.O.): Run."), "Run.");
    assert_eq!(strip_speaker("Note: this stays"), "Note: this stays");
    assert_eq!(strip_speaker("Time is 10:30"), "Time is 10:30");
    assert_eq!(strip_speaker("ハナ: 待って!"), "待って!");
    assert_eq!(split_cue_text("short line", 42), vec!["short line"]);
    let long = "the quick brown fox jumps over the lazy dog and keeps running far away from the farm forever and ever";
    let chunks = split_cue_text(long, 42);
    assert!(chunks.len() >= 2);
    for c in &chunks {
        assert!(c.lines().count() <= 2);
        assert!(c.lines().all(|l| l.chars().count() <= 42), "{c}");
    }
    assert_eq!(chunks.join(" ").replace('\n', " "), long);
    let word = "a".repeat(100);
    assert!(split_cue_text(&word, 42).iter().all(|c| c.lines().all(|l| l.len() <= 42)));
}

#[test]
fn cue_timing_stays_inside_the_shot() {
    // Plenty of time: cues start at the shot start, back to back, ≤ 7 s each.
    let cues = dialogue_cues("A: Hello there.\nB: Hi.", 10.0, 20.0);
    assert_eq!(cues.len(), 2);
    assert!((cues[0].start - 10.0).abs() < 1e-9);
    assert!((cues[0].end - cues[1].start).abs() < 1e-9);
    assert!(cues.iter().all(|c| c.end - c.start <= 7.0 + 1e-9 && c.end <= 30.0));
    assert!(cues[0].end - cues[0].start >= 1.0);
    // Too much text for a short shot: compressed, never past the shot end.
    let text = (0..6).map(|i| format!("X: this is spoken line number {i} which is long")).collect::<Vec<_>>().join("\n");
    let cues = dialogue_cues(&text, 2.0, 3.0);
    assert_eq!(cues.len(), 6);
    assert!((cues.last().unwrap().end - 5.0).abs() < 1e-9);
    assert!(cues.windows(2).all(|w| w[0].end <= w[1].start + 1e-9));
    assert!(dialogue_cues("", 0.0, 3.0).is_empty());
    assert!(dialogue_cues("A: hi", 0.0, 0.0).is_empty());
}

#[test]
fn srt_formatting() {
    assert_eq!(srt_time(0.0), "00:00:00,000");
    assert_eq!(srt_time(3723.4567), "01:02:03,457");
    let cues = vec![Cue { start: 0.5, end: 2.0, text: "Hello\nworld".into() }, Cue { start: 2.0, end: 3.25, text: "Bye".into() }];
    assert_eq!(format_srt(&cues), "1\n00:00:00,500 --> 00:00:02,000\nHello\nworld\n\n2\n00:00:02,000 --> 00:00:03,250\nBye\n\n");
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("film.srt");
    write_srt(&p, &cues).unwrap();
    assert!(std::fs::read_to_string(&p).unwrap().starts_with("1\n00:00:00,500"));
}

#[test]
fn audio_input_from_clip() {
    let clip = AudioClip { id: "au_1".into(), name: "theme".into(), asset: "abc".into(), start: 48, offset_ms: 1500, duration_ms: Some(2000), gain_db: -6.0 };
    let a = AudioInput::from_clip(&clip, "/x/theme.mp3".into(), 24.0);
    assert!((a.start_s - 2.0).abs() < 1e-9);
    assert!((a.offset_s - 1.5).abs() < 1e-9);
    assert_eq!(a.duration_s, Some(2.0));
    assert_eq!(a.gain_db, -6.0);
}

#[test]
fn film_falls_back_to_gif_without_ffmpeg_and_writes_srt() {
    let dir = tempfile::tempdir().unwrap();
    let infos = [shot("a", 24, 24.0, "HANA: Wait for me!"), shot("b", 12, 12.0, "")];
    let p = plan(&infos, 24.0).unwrap();
    assert_eq!(p.total_frames, 48);
    let shots: Vec<Arc<dyn FrameSource>> = vec![Arc::new(Squares::new(24, 24.0, 64, 36)), Arc::new(Squares::new(12, 12.0, 32, 32))];
    let out = reserve_path(dir.path(), "film", "mp4").unwrap();
    let opts = FilmOptions { width: 640, height: 360, ffmpeg: None, gif_max_size: 64, gif_fps: 12.0, ..Default::default() };
    let r = export_film(FilmInputs { shots, plan: p, audio: vec![], subtitle_raster: None }, &out, &opts, &Control::none()).unwrap();
    let gif = r.path.clone().unwrap();
    assert_eq!(gif.extension().unwrap(), "gif");
    assert!(!out.exists(), "empty placeholder removed");
    assert_eq!((r.width, r.height), (64, 36));
    assert_eq!(r.frames, 24);
    assert!((r.duration_s - 2.0).abs() < 1e-9);
    assert!(r.warnings.iter().any(|w| w.contains("ffmpeg")));
    assert_eq!(r.paths.len(), 2);
    assert_eq!(r.paths[1].extension().unwrap(), "srt");
    assert!(std::fs::read_to_string(&r.paths[1]).unwrap().contains("Wait for me!"));
}

#[test]
fn film_burns_subtitles_with_a_raster() {
    struct Bar;
    impl SvgRaster for Bar {
        fn rasterize(&self, _svg: &str, w: u32, h: u32) -> kaer_core::Result<RgbaImage> {
            Ok(RgbaImage::from_pixel(w, h, image::Rgba([255, 255, 255, 255])))
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let p = plan(&[shot("a", 24, 24.0, "A: Hi")], 24.0).unwrap();
    let shots: Vec<Arc<dyn FrameSource>> = vec![Arc::new(Squares::new(24, 24.0, 32, 18))];
    let out = dir.path().join("film.mp4");
    let opts = FilmOptions { width: 32, height: 18, burn_subtitles: true, srt_sidecar: false, gif_max_size: 32, ..Default::default() };
    let missing = export_film(FilmInputs { shots: shots.clone(), plan: p.clone(), audio: vec![], subtitle_raster: None }, &out, &opts, &Control::none());
    assert!(missing.is_err());
    let r = export_film(FilmInputs { shots, plan: p, audio: vec![], subtitle_raster: Some(Arc::new(Bar)) }, &out, &opts, &Control::none()).unwrap();
    assert_eq!(r.paths.len(), 1);
    let frames = image::AnimationDecoder::into_frames(image::codecs::gif::GifDecoder::new(std::io::BufReader::new(std::fs::File::open(r.path.unwrap()).unwrap())).unwrap())
        .collect_frames()
        .unwrap();
    // The whole first frame is covered by the (fake) subtitle while the cue shows.
    assert_eq!(frames[0].buffer().get_pixel(0, 0).0, [255, 255, 255, 255]);
}

#[test]
fn film_picture_names_shots_and_subtitles() {
    struct White;
    impl SvgRaster for White {
        fn rasterize(&self, _svg: &str, w: u32, h: u32) -> kaer_core::Result<RgbaImage> {
            Ok(RgbaImage::from_pixel(w, h, image::Rgba([255, 255, 255, 255])))
        }
    }
    let p = plan(&[shot("a", 24, 24.0, "HANA: Wait for me!"), shot("b", 12, 12.0, "")], 24.0).unwrap();
    let shots: Vec<Arc<dyn FrameSource>> = vec![Arc::new(Squares::new(24, 24.0, 64, 36)), Arc::new(Squares::new(12, 12.0, 64, 36))];
    let pic = FilmPicture::new(shots.clone(), &p, (64, 36), true, Some(Arc::new(White))).unwrap();
    assert_eq!((pic.len(), pic.size()), (48, (64, 36)));
    assert_eq!(pic.shot_frame(0), Some((0, 0)));
    // Film frame 30 is 0.25 s into the 12 fps shot: its frame 3.
    assert_eq!(pic.shot_frame(30), Some((1, 3)));
    assert_eq!(pic.shot_frame(48), None);
    assert_eq!(pic.subtitle_at(0), Some("Wait for me!"));
    assert_eq!(pic.subtitle_at(30), None);
    // The cue is drawn over the frame while it shows (the fake raster covers it all).
    assert_eq!(pic.render(0).unwrap().get_pixel(0, 0).0, [255, 255, 255, 255]);
    assert_eq!(pic.render(30).unwrap(), Squares::new(12, 12.0, 64, 36).render(3).unwrap());
    // Not burned: the shots' own pixels and no subtitle.
    let plain = FilmPicture::new(shots.clone(), &p, (64, 36), false, None).unwrap();
    assert_eq!(plain.subtitle_at(0), None);
    assert_eq!(plain.render(0).unwrap(), Squares::new(24, 24.0, 64, 36).render(0).unwrap());
    assert!(FilmPicture::new(shots.clone(), &p, (64, 36), true, None).is_err(), "burning needs a raster");
    assert!(FilmPicture::new(shots[..1].to_vec(), &p, (64, 36), false, None).is_err(), "one source per planned shot");
}

#[test]
fn film_rejects_mismatched_inputs() {
    let p = plan(&[shot("a", 24, 24.0, "")], 24.0).unwrap();
    let e = export_film(FilmInputs { shots: vec![], plan: p, audio: vec![], subtitle_raster: None }, std::path::Path::new("x.mp4"), &FilmOptions::default(), &Control::none());
    assert!(e.is_err());
}

#[test]
fn subtitles_through_the_real_renderer() {
    let renderer = kaer_render::Renderer::new();
    let img = SvgRaster::rasterize(&renderer, &kaer_export::overlay::subtitle_svg("Hello", 320, 180), 320, 180).unwrap();
    assert_eq!(img.dimensions(), (320, 180));
    assert!(img.pixels().any(|p| p.0[3] > 0));
}
