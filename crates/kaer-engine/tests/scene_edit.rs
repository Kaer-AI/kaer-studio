//! engine-scene: the `read`, `edit` and `history` tools.

mod common;

use common::*;
use kaer_engine::{Caller, CallerKind, Engine, Event};
use serde_json::{json, Value};
use std::sync::Arc;

/// A project with one 400×300 still "board" (no background) and one 24-frame
/// shot "walk"; the person has "board" open.
fn setup() -> (tempfile::TempDir, Arc<Engine>) {
    let (d, e) = engine();
    let mut board = still("board", 400, 300);
    board.background = None;
    seed_project(&e, "Edits", vec![board, shot("walk", 640, 360, 24, 24)]);
    ok(&e, "project", json!({"action": "open", "id": "edits", "scene": "board"}));
    (d, e)
}

fn at(out: &kaer_engine::ToolOutput) -> String {
    out.error.as_ref().and_then(|x| x.at.clone()).unwrap_or_default()
}

fn drain(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> Vec<Value> {
    let mut out = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        out.push(serde_json::to_value(&ev).unwrap());
    }
    out
}

#[test]
fn edit_focus_is_in_frame_space() {
    let (_d, e) = engine();
    let mut s = still("pan", 400, 300);
    pan_camera(&mut s);
    seed_project(&e, "Pan", vec![s]);
    let mut rx = e.events().subscribe();
    let focus = |out: &kaer_engine::ToolOutput| -> [f64; 2] { serde_json::from_value(out.data["focus"].clone()).expect("focus point") };
    let out = ok(
        &e,
        "edit",
        json!({"project": "pan", "scene": "pan", "ops": [
            {"op": "create", "node": {"id": "far", "type": "group", "parallax": 0.5}},
            {"op": "create", "node": {"id": "box", "type": "rect", "x": 290, "y": 190, "w": 20, "h": 20}}
        ]}),
    );
    assert_near(focus(&out), [200.0, 150.0]);
    assert_near(last_focus(&mut rx), [200.0, 150.0]);
    let out = ok(
        &e,
        "edit",
        json!({"project": "pan", "scene": "pan", "ops": [{"op": "create", "parent": "far", "node": {"id": "hill", "type": "rect", "x": 290, "y": 190, "w": 20, "h": 20}}]}),
    );
    assert_near(focus(&out), [275.0, 187.5]);
}

#[test]
fn edit_batch_creates_and_updates_in_one_call() {
    let (_d, e) = setup();
    let mut rx = e.events().subscribe();
    let out = ok(
        &e,
        "edit",
        json!({"ops": [
            {"op": "create", "node": {"id": "sky", "type": "rect", "w": 400, "h": 150, "fill": "#88aaff"}},
            {"op": "create", "node": {"id": "sun", "type": "ellipse", "rx": 20, "ry": 20, "x": 300, "y": 60, "fill": "#ffcc00"}},
            {"op": "update", "target": "sun", "set": {"x": 320, "opacity": 0.9}}
        ]}),
    );
    assert_eq!(out.text.lines().next().unwrap(), "rev 1 · created sky, sun");
    assert_eq!(out.data["rev"], 1);
    assert_eq!(out.data["created"], json!(["sky", "sun"]));
    assert!(out.data["txn"].is_i64());
    let s = scene(&e, "edits", "board");
    assert_eq!((s.nodes["sun"].x, s.nodes["sun"].opacity, s.rev), (320.0, 0.9, 1));
    let focus = out.data["focus"].as_array().expect("focus point");
    assert_eq!(focus.len(), 2);

    let evs = drain(&mut rx);
    let changed: Vec<&Value> = evs.iter().filter(|v| v["type"] == "scene.changed").collect();
    assert_eq!(changed.len(), 1, "one batch = one scene.changed: {evs:?}");
    assert_eq!(changed[0]["rev"], 1);
    assert_eq!(changed[0]["scene"], "board");
    assert_eq!(changed[0]["nodes"], json!(["sky", "sun"]));

    // Update + delete, and the message wins in history.
    let out = ok(
        &e,
        "edit",
        json!({"expect_rev": 1, "message": "warmer sun", "ops": [
            {"op": "update", "target": "sun", "set": {"fill": "#ff9900"}},
            {"op": "delete", "target": "sky"}
        ]}),
    );
    assert_eq!(out.text.lines().next().unwrap(), "rev 2 · changed sun · deleted sky");
    let h = ok(&e, "history", json!({"action": "list", "scene": "board"}));
    assert_eq!(h.data["changes"][0]["summary"], "warmer sun");
    assert_eq!(h.data["changes"][1]["summary"], "created sky, sun");

    // Same values again: no new revision.
    let out = ok(&e, "edit", json!({"ops": [{"op": "update", "target": "sun", "set": {"fill": "#ff9900"}}]}));
    assert!(out.text.starts_with("rev 2 (no change)"), "{}", out.text);
    assert_eq!(out.data["noop"], true);
    assert_eq!(scene(&e, "edits", "board").rev, 2);

    // Scene settings and camera keys have their own summary.
    let out = ok(&e, "edit", json!({"scene": "walk", "ops": [{"op": "key", "target": "camera", "prop": "zoom", "frame": 0, "value": 1.5}]}));
    assert_eq!(out.text, "rev 1 · camera keys");
}

#[test]
fn failed_batches_roll_back_with_a_location() {
    let (_d, e) = setup();
    ok(&e, "edit", json!({"ops": [{"op": "create", "node": {"id": "a", "type": "rect", "w": 10, "h": 10}}]}));
    let mut rx = e.events().subscribe();
    let (code, out) = fails(
        &e,
        "edit",
        json!({"ops": [
            {"op": "create", "node": {"id": "b", "type": "rect", "w": 10, "h": 10}},
            {"op": "update", "target": "a", "set": {"opacty": 0.5}}
        ]}),
    );
    assert_eq!(code, "invalid_argument");
    assert!(at(&out).starts_with("ops[1]"), "at = {}", at(&out));
    assert!(out.text.contains("opacity"), "{}", out.text);
    let s = scene(&e, "edits", "board");
    assert_eq!((s.rev, s.nodes.len()), (1, 1), "nothing from the failed batch stuck");
    assert!(drain(&mut rx).iter().all(|v| v["type"] != "scene.changed"));

    let (code, out) = fails(&e, "edit", json!({"ops": [{"op": "update", "target": "nobody", "set": {"x": 1}}]}));
    assert_eq!(code, "not_found");
    assert!(at(&out).starts_with("ops[0]"), "at = {}", at(&out));
    let (_, out) = fails(&e, "edit", json!({}));
    assert_eq!(at(&out), "ops");
    let (_, out) = fails(&e, "edit", json!({"ops": [], "colour": 1}));
    assert_eq!(at(&out), "colour");
}

#[test]
fn stale_expect_rev_is_a_conflict_with_a_hint() {
    let (_d, e) = setup();
    let agent = e.open_session("claude-code", CallerKind::Agent, None);
    let op = json!({"op": "create", "node": {"type": "rect", "w": 5, "h": 5}});
    ok(&e, "edit", json!({"ops": [op]}));
    let out = e.call_blocking(&agent, "edit", json!({"project": "edits", "scene": "board", "expect_rev": 0, "ops": [op]}));
    let err = out.error.as_ref().expect("conflict");
    assert_eq!(err.code.as_str(), "conflict");
    assert!(out.text.contains("at rev 1, not 0"), "{}", out.text);
    assert!(err.hint.as_deref().unwrap_or_default().contains("read it again"), "{:?}", err.hint);
    assert_eq!(scene(&e, "edits", "board").rev, 1);
}

#[test]
fn read_header_nodes_and_frame_bounds() {
    let (_d, e) = setup();
    ok(
        &e,
        "edit",
        json!({"ops": [
            {"op": "create", "node": {"id": "bg", "type": "rect", "w": 400, "h": 300, "fill": "#222222"}},
            {"op": "create", "node": {"id": "hero", "type": "group", "x": 100, "y": 50}},
            {"op": "create", "parent": "hero", "node": {"id": "body", "type": "rect", "w": 40, "h": 80, "x": 10, "y": 20, "fill": "#ff0000"}}
        ]}),
    );
    let out = ok(&e, "read", json!({}));
    let head = out.text.lines().next().unwrap();
    assert!(head.starts_with("scene board \"board\" still 400×300"), "{head}");
    assert!(head.contains("rev 1"), "{head}");
    assert!(out.text.contains("[110,70 40×80]"), "{}", out.text);
    assert!(out.text.contains("[0,0 400×300]"), "{}", out.text);
    assert_eq!(out.data["scene"]["id"], "board");
    assert_eq!(out.data["scene"]["width"], 400);
    assert_eq!(out.data["scene"]["rev"], 1);
    let nodes = out.data["nodes"].as_array().unwrap();
    let ids: Vec<&str> = nodes.iter().map(|n| n["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["bg", "hero", "body"]);
    let body = &nodes[2];
    assert_eq!((body["type"].as_str(), body["parent"].as_str()), (Some("rect"), Some("hero")));
    assert_eq!(body["bounds"], json!([110, 70, 40, 80]));
    assert!(out.data.get("doc").is_none());

    // One subtree, full JSON.
    let out = ok(&e, "read", json!({"target": "hero", "full": true}));
    assert!(!out.text.contains("- bg"), "{}", out.text);
    assert_eq!(out.data["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(out.data["doc"]["roots"], json!(["hero"]));
    assert!(out.data["doc"]["nodes"]["body"].is_object());
    let (_, out) = fails(&e, "read", json!({"targets": ["hero", "nobody"]}));
    assert_eq!(at(&out), "targets[1]");

    // Shots are evaluated at the frame asked for; bounds follow the animation.
    ok(
        &e,
        "edit",
        json!({"scene": "walk", "ops": [
            {"op": "create", "node": {"id": "ball", "type": "rect", "w": 20, "h": 20, "x": 0, "y": 100}},
            {"op": "key", "target": "ball", "prop": "x", "frame": 0, "value": 0},
            {"op": "key", "target": "ball", "prop": "x", "frame": 20, "value": 200}
        ]}),
    );
    let out = ok(&e, "read", json!({"scene": "walk", "frame": 10}));
    let head = out.text.lines().next().unwrap();
    assert!(head.starts_with("scene walk \"walk\" shot 640×360 @24fps"), "{head}");
    assert!(head.ends_with(" · frame 10"), "{head}");
    assert_eq!(out.data["frame"], 10);
    assert_eq!(out.data["nodes"][0]["bounds"], json!([100, 100, 20, 20]));
    let out = ok(&e, "read", json!({"scene": "walk", "frame": 500}));
    assert_eq!(out.data["frame"], 23);
    assert!(out.text.contains("past the end"), "{}", out.text);
}

#[test]
fn undo_and_redo_are_per_author() {
    let (_d, e) = setup();
    let agent = e.open_session("claude-code", CallerKind::Agent, None);
    let person = Caller::person();
    ok(&e, "edit", json!({"ops": [{"op": "create", "node": {"id": "mine", "type": "rect", "w": 5, "h": 5}}]}));
    let out = e.call_blocking(&agent, "edit", json!({"project": "edits", "scene": "board", "ops": [{"op": "create", "node": {"id": "theirs", "type": "rect", "w": 5, "h": 5}}]}));
    assert!(!out.is_error(), "{}", out.text);

    // The person's undo skips the agent's later change.
    let out = e.call_blocking(&person, "history", json!({"action": "undo"}));
    assert!(out.text.starts_with("rev 3 · undid #1 \"created mine\" in board"), "{}", out.text);
    let s = scene(&e, "edits", "board");
    assert!(!s.nodes.contains_key("mine") && s.nodes.contains_key("theirs"));

    // The agent's undo takes back only its own.
    let out = e.call_blocking(&agent, "history", json!({"action": "undo", "project": "edits", "scene": "board"}));
    assert!(out.text.starts_with("rev 4 · undid #2 \"created theirs\" in board"), "{}", out.text);
    assert!(scene(&e, "edits", "board").nodes.is_empty());

    // Redo, per author too.
    let out = e.call_blocking(&person, "history", json!({"action": "redo"}));
    assert!(out.text.starts_with("rev 5 · redid \"created mine\" (#1) in board"), "{}", out.text);
    assert_eq!(out.data["redone"], 1);
    let s = scene(&e, "edits", "board");
    assert!(s.nodes.contains_key("mine") && !s.nodes.contains_key("theirs"));
    let out = e.call_blocking(&person, "history", json!({"action": "redo"}));
    assert_eq!(out.error.as_ref().map(|x| x.code.as_str()), Some("not_found"), "{}", out.text);

    // Undo by id: the person can take back the agent's change explicitly.
    e.call_blocking(&agent, "history", json!({"action": "redo", "project": "edits", "scene": "board"}));
    let list = ok(&e, "history", json!({"action": "list", "author": "claude-code"}));
    let id = list.data["changes"][0]["id"].as_i64().unwrap();
    let out = ok(&e, "history", json!({"action": "undo", "id": id}));
    assert!(out.text.contains("by claude-code in board"), "{}", out.text);
    assert!(!scene(&e, "edits", "board").nodes.contains_key("theirs"));

    // History lists everything newest first; author filters, "me" is the caller.
    let all = ok(&e, "history", json!({"action": "list"}));
    assert!(all.text.starts_with("history edits · 7 changes, newest first"), "{}", all.text);
    assert!(all.text.contains("#1 board rev 1 · You · created mine"), "{}", all.text);
    assert!(all.text.contains("undone by #3"), "{}", all.text);
    let mine = e.call_blocking(&agent, "history", json!({"action": "list", "project": "edits", "author": "me"}));
    assert!(mine.text.starts_with("history edits by claude-code · 3 changes"), "{}", mine.text);
    let page = ok(&e, "history", json!({"action": "list", "limit": 3}));
    assert_eq!(page.data["changes"].as_array().unwrap().len(), 3);
    let next = page.data["next"].as_i64().unwrap();
    let older = ok(&e, "history", json!({"action": "list", "limit": 3, "before": next}));
    assert!(older.data["changes"][0]["id"].as_i64().unwrap() < next);
}

#[test]
fn checkpoint_restore_is_undoable() {
    let (_d, e) = setup();
    ok(&e, "edit", json!({"ops": [{"op": "create", "node": {"id": "keep", "type": "rect", "w": 10, "h": 10, "fill": "#00ff00"}}]}));
    ok(&e, "edit", json!({"scene": "walk", "ops": [{"op": "create", "node": {"id": "ball", "type": "ellipse", "rx": 4, "ry": 4}}]}));
    let cp = ok(&e, "history", json!({"action": "checkpoint", "name": "before chaos"}));
    assert!(cp.text.contains("whole project (2 scenes)"), "{}", cp.text);
    let id = cp.data["id"].as_i64().unwrap();

    // Chaos: change a node, add one, rename, delete a scene, add a scene.
    ok(&e, "edit", json!({"ops": [{"op": "update", "target": "keep", "set": {"fill": "#ff0000"}}, {"op": "create", "node": {"id": "junk", "type": "rect", "w": 1, "h": 1}}]}));
    ok(&e, "scene", json!({"action": "update", "id": "board", "name": "Renamed", "width": 800}));
    ok(&e, "scene", json!({"action": "delete", "id": "walk"}));
    ok(&e, "scene", json!({"action": "create", "name": "Newer"}));
    let before = scene(&e, "edits", "board");
    assert_eq!(before.rev, 3);

    let mut rx = e.events().subscribe();
    let out = ok(&e, "history", json!({"action": "restore", "checkpoint": id}));
    assert!(out.text.starts_with(&format!("restored checkpoint #{id} \"before chaos\"")), "{}", out.text);
    assert!(out.text.contains("board rev 4"), "{}", out.text);
    assert!(out.text.contains("walk"), "{}", out.text);
    assert!(out.text.contains("kept 1 newer scene"), "{}", out.text);
    let s = scene(&e, "edits", "board");
    assert_eq!((s.name.as_str(), s.width, s.rev), ("board", 400, 4));
    assert_eq!(s.nodes.len(), 1);
    assert_eq!(s.nodes["keep"].fill, Some(kaer_core::model::Paint::Color("#00ff00".into())));
    assert!(scene(&e, "edits", "walk").nodes.contains_key("ball"), "deleted scene came back");
    let evs = drain(&mut rx);
    assert!(evs.iter().any(|v| v["type"] == "scene.list"), "{evs:?}");
    assert!(evs.iter().any(|v| v["type"] == "scene.changed" && v["scene"] == "board"), "{evs:?}");

    // One undo puts the board back exactly as it was before the restore.
    let out = ok(&e, "history", json!({"action": "undo", "scene": "board"}));
    assert!(out.text.contains("undid") && out.text.contains("restore checkpoint"), "{}", out.text);
    let s = scene(&e, "edits", "board");
    assert_eq!((s.name.as_str(), s.width, s.nodes.len()), ("Renamed", 800, 2));
    assert_eq!(s.nodes["keep"].fill, before.nodes["keep"].fill);

    // Per-scene checkpoints and the listing.
    let one = ok(&e, "history", json!({"action": "checkpoint", "scene": "walk"}));
    assert!(one.text.contains("\"checkpoint 2\" · walk"), "{}", one.text);
    let list = ok(&e, "history", json!({"action": "checkpoints"}));
    assert!(list.text.starts_with("2 checkpoints in edits"), "{}", list.text);
    let (code, out) = fails(&e, "history", json!({"action": "restore"}));
    assert_eq!((code.as_str(), at(&out).as_str()), ("invalid_argument", "checkpoint"));
    let (code, _) = fails(&e, "history", json!({"action": "restore", "checkpoint": 999}));
    assert_eq!(code, "not_found");
}

#[test]
fn restore_recreates_purged_scenes() {
    let (_d, e) = setup();
    ok(&e, "edit", json!({"scene": "walk", "ops": [{"op": "create", "node": {"id": "ball", "type": "ellipse", "rx": 4, "ry": 4}}]}));
    // A whole-project checkpoint outlives a purged scene (scene checkpoints go with it).
    let cp = ok(&e, "history", json!({"action": "checkpoint"}));
    let id = cp.data["id"].as_i64().unwrap();
    ok(&e, "scene", json!({"action": "delete", "id": "walk"}));
    let p = e.project("edits").unwrap();
    p.store.purge_scene("walk").unwrap();
    let out = ok(&e, "history", json!({"action": "restore", "checkpoint": id}));
    assert!(out.text.contains("walk recreated"), "{}", out.text);
    let rows = out.data["scenes"].as_array().unwrap();
    let walk = rows.iter().find(|r| r["id"] == "walk").unwrap();
    assert_eq!(walk["recreated"], true);
    assert_eq!(e.project("edits").unwrap().store.scenes().unwrap().len(), 2);
    assert!(scene(&e, "edits", "walk").nodes.contains_key("ball"));
}

#[test]
fn listed_scene_props_announce_scene_list_on_edit_undo_redo() {
    let (_d, e) = setup();
    let list_events = |rx: &mut tokio::sync::broadcast::Receiver<Event>| drain(rx).iter().filter(|v| v["type"] == "scene.list").count();
    let mut rx = e.events().subscribe();

    // A rename / duration change through edit shows in scene lists.
    ok(&e, "edit", json!({"scene": "walk", "ops": [{"op": "scene", "set": {"name": "Walk cycle", "duration": 48}}]}));
    assert_eq!(list_events(&mut rx), 1);
    ok(&e, "edit", json!({"scene": "walk", "ops": [{"op": "scene", "set": {"shot.status": "review"}}]}));
    assert_eq!(list_events(&mut rx), 1);

    // Camera / background / node edits don't; neither does a no-op.
    ok(&e, "edit", json!({"scene": "walk", "ops": [{"op": "scene", "set": {"camera.zoom": 1.5, "background": "#000000"}}]}));
    ok(&e, "edit", json!({"scene": "walk", "ops": [{"op": "scene", "set": {"duration": 48}}]}));
    ok(&e, "edit", json!({"ops": [{"op": "create", "node": {"id": "a", "type": "rect", "w": 10, "h": 10}}]}));
    assert_eq!(list_events(&mut rx), 0);

    // Undo the camera change: nothing listed changes.
    ok(&e, "history", json!({"action": "undo", "scene": "walk"}));
    assert_eq!(list_events(&mut rx), 0);
    // Undo the status change, then redo it: both are announced.
    ok(&e, "history", json!({"action": "undo", "scene": "walk"}));
    assert_eq!(list_events(&mut rx), 1);
    assert_eq!(scene(&e, "edits", "walk").shot.status, Default::default());
    ok(&e, "history", json!({"action": "redo", "scene": "walk"}));
    assert_eq!(list_events(&mut rx), 1);
    let s = scene(&e, "edits", "walk");
    assert_eq!((s.name.as_str(), s.duration), ("Walk cycle", 48));
}

#[test]
fn keys_past_the_end_warn_once_with_the_fix() {
    let (_d, e) = setup();
    // board is a still: one frame
    let out = ok(
        &e,
        "edit",
        json!({"ops": [
            {"op": "create", "node": {"id": "sun", "type": "ellipse", "rx": 20, "ry": 20}},
            {"op": "keys", "target": "sun", "prop": "x", "keys": [{"frame": 0, "value": 0}, {"frame": 6, "value": 50}, {"frame": 24, "value": 200}]},
            {"op": "key", "target": "sun", "prop": "y", "frame": 12, "value": 40}
        ]}),
    );
    let warnings: Vec<&str> = out.text.lines().filter(|l| l.starts_with("warning:")).collect();
    assert_eq!(
        warnings,
        ["warning: keys at 6–24 (sun.x, sun.y) are past the end of board (1 frame) — make it a shot with scene {\"action\":\"update\",\"id\":\"board\",\"duration\":25}"],
        "{}",
        out.text
    );
    // following it makes board a 25-frame shot whose frames render
    let out = ok(&e, "scene", json!({"action": "update", "id": "board", "duration": 25}));
    assert!(out.text.starts_with("rev 2 · updated board: duration, kind"), "{}", out.text);
    assert!(out.text.contains("warning: board is now a shot: stills have one frame; it now plays in the film"), "{}", out.text);
    assert_eq!(out.text.matches("warning:").count(), 1, "25 frames hold every key: {}", out.text);
    assert_eq!(out.data["kind"], "shot");
    let film = ok(&e, "film", json!({"action": "get"}));
    let shots: Vec<&str> = film.data["shots"].as_array().unwrap().iter().filter_map(|s| s["id"].as_str()).collect();
    assert_eq!(shots, ["board", "walk"], "as the warning says, the film plays it now");
    let out = ok(&e, "render", json!({"scene": "board", "frames": [6, 24]}));
    assert_eq!(out.data["frames"], json!([6, 24]));
    let out = ok(&e, "read", json!({"scene": "board", "frame": 6}));
    assert!(out.text.lines().next().unwrap().ends_with(" · frame 6"), "{}", out.text);
    // shortening it with scene update names the keys it leaves past the end, as edit does
    let out = ok(&e, "scene", json!({"action": "update", "id": "board", "duration": 10}));
    assert_eq!(out.text.matches("warning:").count(), 1, "{}", out.text);
    assert!(
        out.text.contains("warning: keys at 12–24 (sun.x, sun.y) are past the end of board (10 frames: 0–9) — lengthen it with scene {\"action\":\"update\",\"id\":\"board\",\"duration\":25}"),
        "{}",
        out.text
    );

    // shots: one line, measured against the batch's final length
    let out = ok(
        &e,
        "edit",
        json!({"scene": "walk", "ops": [
            {"op": "create", "node": {"id": "ball", "type": "rect", "w": 10, "h": 10}},
            {"op": "key", "target": "ball", "prop": "x", "frame": 30, "value": 100}
        ]}),
    );
    assert_eq!(out.text.matches("warning:").count(), 1, "{}", out.text);
    assert!(
        out.text.contains("warning: a key at 30 (ball.x) is past the end of walk (24 frames: 0–23) — lengthen it with scene {\"action\":\"update\",\"id\":\"walk\",\"duration\":31}"),
        "{}",
        out.text
    );
    // a batch that changes nothing still names the late key, once
    let out = ok(&e, "edit", json!({"scene": "walk", "ops": [{"op": "key", "target": "ball", "prop": "x", "frame": 30, "value": 100}]}));
    assert!(out.text.starts_with("rev 1 (no change)"), "{}", out.text);
    assert_eq!(out.text.matches("warning:").count(), 1, "{}", out.text);
    assert!(out.text.contains("warning: a key at 30 (ball.x) is past the end of walk (24 frames: 0–23)"), "{}", out.text);
    let out = ok(
        &e,
        "edit",
        json!({"scene": "walk", "ops": [
            {"op": "key", "target": "ball", "prop": "y", "frame": 40, "value": 5},
            {"op": "scene", "set": {"duration": 48}}
        ]}),
    );
    assert!(!out.text.contains("warning:"), "{}", out.text);
    assert_eq!(out.text, "rev 2 · changed ball · scene: duration 48");
}

#[test]
fn edit_results_name_scene_changes() {
    let (_d, e) = setup();
    let out = ok(&e, "edit", json!({"ops": [{"op": "scene", "set": {"background": "#101820", "fps": 30}}]}));
    assert_eq!(out.text, "rev 1 · scene: background #101820, fps 30");
    assert_eq!(out.data["scene"], json!(["background #101820", "fps 30"]));
    let out = ok(
        &e,
        "edit",
        json!({"ops": [
            {"op": "create", "node": {"id": "sun", "type": "ellipse", "rx": 20, "ry": 20}},
            {"op": "scene", "set": {"background": "none", "fps": 30}}
        ]}),
    );
    assert_eq!(out.text, "rev 2 · created sun · scene: background none", "fps did not change");
    let h = ok(&e, "history", json!({"action": "list", "scene": "board"}));
    assert_eq!(h.data["changes"][0]["summary"], "created sun · scene: background none");
    assert_eq!(h.data["changes"][1]["summary"], "scene: background #101820, fps 30");
}

#[test]
fn targeted_reads_have_a_one_line_header() {
    let (_d, e) = setup();
    ok(
        &e,
        "edit",
        json!({"ops": [
            {"op": "create", "node": {"id": "hero", "type": "group", "x": 100, "y": 50}},
            {"op": "create", "parent": "hero", "node": {"id": "body", "type": "rect", "w": 40, "h": 80}},
            {"op": "create", "node": {"id": "tree", "type": "rect", "w": 10, "h": 10}}
        ]}),
    );
    let out = ok(&e, "read", json!({"targets": ["hero", "tree"]}));
    let lines: Vec<&str> = out.text.lines().collect();
    assert_eq!(lines[0], "scene board rev 1", "{}", out.text);
    assert!(lines[1].starts_with("- hero (group)"), "{}", out.text);
    assert!(lines[2].starts_with("  - body (rect)"), "{}", out.text);
    assert!(lines[3].starts_with("- tree (rect)"), "{}", out.text);
    assert_eq!(lines.len(), 4, "{}", out.text);
    // shots stamp the frame on that line; whole-scene reads keep the full header
    ok(&e, "edit", json!({"scene": "walk", "ops": [{"op": "create", "node": {"id": "ball", "type": "rect", "w": 5, "h": 5}}]}));
    let out = ok(&e, "read", json!({"scene": "walk", "target": "ball", "frame": 3}));
    assert_eq!(out.text.lines().next().unwrap(), "scene walk rev 1 · frame 3");
    let out = ok(&e, "read", json!({"scene": "walk", "frame": 3}));
    assert!(out.text.starts_with("scene walk \"walk\" shot 640×360"), "{}", out.text);
}
