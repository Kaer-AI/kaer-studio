//! `review`: requests with a render, waiting for the person's decision from
//! another thread, timeouts, comments (unread watermark) and the person-only
//! actions.

mod common;

use common::*;
use kaer_engine::{Caller, CallerKind, Engine};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn setup() -> (tempfile::TempDir, Arc<Engine>, String, Caller) {
    let (d, e) = engine();
    let p = seed_project(&e, "Review", vec![shot("shot-01", 640, 360, 24, 48)]);
    let agent = e.open_session("review-test", CallerKind::Agent, None);
    (d, e, p, agent)
}

fn call(e: &Arc<Engine>, who: &Caller, args: serde_json::Value) -> kaer_engine::ToolOutput {
    e.call_blocking(who, "review", args)
}

#[test]
fn request_renders_and_lists() {
    let (_d, e, p, agent) = setup();
    let mut rx = e.events().subscribe();
    let out = call(&e, &agent, json!({"project": p, "action": "request", "scene": "shot-01", "frame": 24, "message": "Is the run readable?"}));
    assert!(!out.is_error(), "{}", out.text);
    let id = out.data["id"].as_str().expect("review id").to_string();
    assert!(id.starts_with("rv_"));
    assert!(out.text.starts_with(&format!("{id} pending · shot-01 f24 · \"Is the run readable?\" · by review-test")), "{}", out.text);
    assert!(out.text.contains("\"action\":\"get\""), "hint: {}", out.text);
    let hash = out.data["image"].as_str().expect("image hash").to_string();
    let bytes = e.project(&p).unwrap().store.assets().get_bytes(&hash).unwrap().expect("render stored");
    let img = image::load_from_memory(&bytes).unwrap();
    assert_eq!((img.width(), img.height()), (640, 360));
    let mut saw = false;
    while let Ok(ev) = rx.try_recv() {
        let v = serde_json::to_value(&ev).unwrap();
        saw |= v["type"] == json!("review") && v["id"] == json!(id) && v["status"] == json!("pending");
    }
    assert!(saw, "review event emitted");

    let list = call(&e, &agent, json!({"project": p, "action": "list"}));
    assert!(list.text.starts_with("1 review (1 pending)"), "{}", list.text);
    let list = call(&e, &agent, json!({"project": p, "action": "list", "status": "approved"}));
    assert!(list.text.starts_with("0 reviews"), "{}", list.text);
    let got = call(&e, &agent, json!({"project": p, "action": "get", "id": id}));
    assert_eq!(got.data["status"], json!("pending"));

    let bad = call(&e, &agent, json!({"project": p, "action": "request", "scene": "shot-01", "frame": 99, "message": "x"}));
    assert_eq!(bad.error.as_ref().map(|x| x.code.as_str()), Some("invalid_argument"));
    let bad = call(&e, &agent, json!({"project": p, "action": "request", "scene": "shot-01"}));
    assert_eq!(bad.error.as_ref().map(|x| x.code.as_str()), Some("invalid_argument"), "message is required");
}

#[test]
fn wait_is_woken_by_the_decision() {
    let (_d, e, p, agent) = setup();
    let waiter = {
        let (e, p, agent) = (e.clone(), p.clone(), agent.clone());
        std::thread::spawn(move || {
            let t = Instant::now();
            let out = call(&e, &agent, json!({"project": p, "action": "request", "scene": "shot-01", "frame": 0, "message": "Colours OK?", "wait": 30}));
            (out, t.elapsed())
        })
    };
    // Wait for the card to appear, then decide as the person.
    let deadline = Instant::now() + Duration::from_secs(20);
    let id = loop {
        let pending = e.project(&p).unwrap().store.reviews(None, None).unwrap();
        if let Some(r) = pending.first() {
            break r.id.clone();
        }
        assert!(Instant::now() < deadline, "review never appeared");
        std::thread::sleep(Duration::from_millis(20));
    };
    std::thread::sleep(Duration::from_millis(100));
    let decided = ok(&e, "review", json!({"project": p, "action": "decide", "id": id, "status": "changes", "note": "warmer sky please"}));
    assert!(decided.text.starts_with(&format!("{id} changes")), "{}", decided.text);
    let (out, took) = waiter.join().unwrap();
    assert!(!out.is_error(), "{}", out.text);
    assert!(took < Duration::from_secs(10), "woken promptly, took {took:?}");
    assert_eq!(out.data["status"], json!("changes"));
    assert_eq!(out.data["decided"], json!(true));
    assert_eq!(out.data["note"], json!("warmer sky please"));
    assert!(out.text.starts_with(&format!("{id} changes · shot-01 f0 · \"Colours OK?\"")), "{}", out.text);
    assert!(out.text.contains("note: warmer sky please"), "{}", out.text);

    // get with wait on a decided review returns at once.
    let t = Instant::now();
    let got = call(&e, &agent, json!({"project": p, "action": "get", "id": id, "wait": 30}));
    assert!(t.elapsed() < Duration::from_secs(2));
    assert_eq!(got.data["status"], json!("changes"));
}

#[test]
fn wait_times_out_without_an_error() {
    let (_d, e, p, agent) = setup();
    let t = Instant::now();
    let out = call(&e, &agent, json!({"project": p, "action": "request", "scene": "shot-01", "message": "Thoughts?", "wait": 1}));
    let took = t.elapsed();
    assert!(!out.is_error(), "{}", out.text);
    assert!(took >= Duration::from_millis(950) && took < Duration::from_secs(8), "{took:?}");
    assert_eq!(out.data["status"], json!("pending"));
    assert_eq!(out.data["decided"], json!(false));
    assert!(out.text.contains("still pending after 1s"), "{}", out.text);
    assert!(out.text.contains("\"wait\":"), "how to wait again: {}", out.text);
}

#[test]
fn person_only_actions_are_denied_to_agents() {
    let (_d, e, p, agent) = setup();
    let id = call(&e, &agent, json!({"project": p, "action": "request", "scene": "shot-01", "message": "?"})).data["id"].as_str().unwrap().to_string();
    for args in [
        json!({"project": p, "action": "decide", "id": id, "status": "approved"}),
        json!({"project": p, "action": "comment", "scene": "shot-01", "text": "hi"}),
        json!({"project": p, "action": "resolve", "id": "cm_x"}),
        json!({"project": p, "action": "delete_comment", "id": "cm_x"}),
    ] {
        let out = call(&e, &agent, args.clone());
        assert_eq!(out.error.as_ref().map(|x| x.code.as_str()), Some("denied"), "{args}: {}", out.text);
    }
    assert_eq!(e.project(&p).unwrap().store.review(&id).unwrap().status.as_str(), "pending");
    // The person's decide is validated by hand (person actions skip the schema).
    let (code, _) = fails(&e, "review", json!({"project": p, "action": "decide", "id": id, "status": "pending"}));
    assert_eq!(code, "invalid_argument");
    let (code, _) = fails(&e, "review", json!({"project": p, "action": "decide", "id": id, "status": "approved", "extra": 1}));
    assert_eq!(code, "invalid_argument");
    let ok_out = ok(&e, "review", json!({"project": p, "action": "decide", "id": id, "status": "approved"}));
    assert!(ok_out.text.starts_with(&format!("{id} approved")), "{}", ok_out.text);
}

#[test]
fn comments_unread_resolve_and_delete() {
    let (_d, e, p, agent) = setup();
    let mut rx = e.events().subscribe();
    let c1 = ok(&e, "review", json!({"project": p, "action": "comment", "scene": "shot-01", "frame": 12, "x": 320, "y": 180, "text": "Make her hair darker"}));
    let id1 = c1.data["id"].as_str().unwrap().to_string();
    assert!(c1.text.starts_with(&format!("pinned {id1} · shot-01 f12 @ 320,180 · \"Make her hair darker\"")), "{}", c1.text);
    let mut saw = false;
    while let Ok(ev) = rx.try_recv() {
        let v = serde_json::to_value(&ev).unwrap();
        saw |= v["type"] == json!("comment") && v["id"] == json!(id1) && v["scene"] == json!("shot-01");
    }
    assert!(saw, "comment event emitted");

    let first = call(&e, &agent, json!({"project": p, "action": "comments", "unread": true}));
    assert!(first.text.starts_with("1 new comment"), "{}", first.text);
    assert!(first.text.contains("Make her hair darker"), "{}", first.text);
    let second = call(&e, &agent, json!({"project": p, "action": "comments", "unread": true}));
    assert!(second.text.starts_with("no new comments"), "{}", second.text);

    std::thread::sleep(Duration::from_millis(5));
    let c2 = ok(&e, "review", json!({"project": p, "action": "comment", "scene": "shot-01", "text": "Love the timing"}));
    let id2 = c2.data["id"].as_str().unwrap().to_string();
    let third = call(&e, &agent, json!({"project": p, "action": "comments", "unread": true}));
    assert!(third.text.starts_with("1 new comment"), "{}", third.text);
    assert_eq!(third.data["comments"][0]["id"].as_str(), Some(id2.as_str()));

    // Each agent has its own watermark.
    let other = e.open_session("someone-else", CallerKind::Agent, None);
    let theirs = call(&e, &other, json!({"project": p, "action": "comments", "unread": true}));
    assert!(theirs.text.starts_with("2 new comments"), "{}", theirs.text);

    let all = call(&e, &agent, json!({"project": p, "action": "comments", "scene": "shot-01"}));
    assert!(all.text.starts_with("2 open comments on shot-01 (0 new)"), "{}", all.text);

    let r = ok(&e, "review", json!({"project": p, "action": "resolve", "id": id1}));
    assert_eq!(r.text, format!("resolved {id1} on shot-01"));
    let open = call(&e, &agent, json!({"project": p, "action": "comments"}));
    assert!(open.text.starts_with("1 open comment"), "{}", open.text);
    let with_done = call(&e, &agent, json!({"project": p, "action": "comments", "resolved": true}));
    assert!(with_done.text.starts_with("2 comments"), "{}", with_done.text);
    assert!(with_done.text.contains("resolved"), "{}", with_done.text);

    ok(&e, "review", json!({"project": p, "action": "delete_comment", "id": id2}));
    let (code, _) = fails(&e, "review", json!({"project": p, "action": "delete_comment", "id": id2}));
    assert_eq!(code, "not_found");
    let (code, _) = fails(&e, "review", json!({"project": p, "action": "comment", "scene": "nope", "text": "x"}));
    assert_eq!(code, "not_found");
}

#[test]
fn agents_may_pass_wait_true_and_timeout() {
    let (_d, e, p, agent) = setup();
    // wait: true with timeout = block up to timeout seconds (schema accepts both).
    let t = Instant::now();
    let out = call(&e, &agent, json!({"project": p, "action": "request", "scene": "shot-01", "message": "Pose OK?", "wait": true, "timeout": 1}));
    assert!(!out.is_error(), "{}", out.text);
    assert!(t.elapsed() >= Duration::from_millis(950) && t.elapsed() < Duration::from_secs(8), "{:?}", t.elapsed());
    assert!(out.text.contains("still pending after 1s"), "{}", out.text);
    let id = out.data["id"].as_str().expect("id").to_string();
    // timeout alone turns waiting on too.
    let t = Instant::now();
    let got = call(&e, &agent, json!({"project": p, "action": "get", "id": id, "timeout": 1}));
    assert!(!got.is_error(), "{}", got.text);
    assert!(t.elapsed() >= Duration::from_millis(950), "{:?}", t.elapsed());
    assert_eq!(got.data["status"], json!("pending"));
    let bad = call(&e, &agent, json!({"project": p, "action": "get", "id": id, "wait": "soon"}));
    assert_eq!(bad.error.as_ref().map(|x| x.code.as_str()), Some("invalid_argument"));
}

#[test]
fn activity_names_the_review_action() {
    let (_d, e, p, agent) = setup();
    let activity = |session: &str| e.sessions().get(session).and_then(|s| s.activity);
    call(&e, &agent, json!({"project": p, "action": "list"}));
    assert_eq!(activity(&agent.session).as_deref(), Some("reading reviews"));
    let id = call(&e, &agent, json!({"project": p, "action": "request", "scene": "shot-01", "message": "?"})).data["id"].as_str().unwrap().to_string();
    assert_eq!(activity(&agent.session).as_deref(), Some("requesting a review"));
    call(&e, &agent, json!({"project": p, "action": "comments"}));
    assert_eq!(activity(&agent.session).as_deref(), Some("reading review comments"));
    ok(&e, "review", json!({"project": p, "action": "decide", "id": id, "status": "approved"}));
    assert_eq!(activity(kaer_engine::PERSON_SESSION).as_deref(), Some("deciding a review"));
}
