//! Safe undo / redo: refusing to overwrite later changes to the same tiles,
//! props or nodes (unless `force`), and what plain undo reverts after an
//! undo by id.

mod common;

use common::*;
use kaer_core::model::{Node, NodeKind, Scene};
use kaer_engine::{Caller, CallerKind, Engine, ToolOutput};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

fn add(scene: &mut Scene, v: Value) {
    let n: Node = serde_json::from_value(v).expect("node json");
    scene.roots.push(n.id.clone());
    scene.nodes.insert(n.id.clone(), n);
}

/// A 1536×512 still "art" (6×2 tiles) with an empty paint layer "canvas" and a rect "box".
fn setup() -> (tempfile::TempDir, Arc<Engine>, String, Caller) {
    let (dir, e) = engine();
    let mut s = still("art", 1536, 512);
    add(&mut s, json!({"id": "canvas", "name": "canvas", "type": "paint", "w": 1536, "h": 512, "cels": [{"id": "c1"}]}));
    add(&mut s, json!({"id": "box", "name": "box", "type": "rect", "w": 20, "h": 20}));
    let slug = seed_project(&e, "Undo", vec![s]);
    let agent = e.open_session("claude-code", CallerKind::Agent, None);
    (dir, e, slug, agent)
}

fn call(e: &Arc<Engine>, who: &Caller, slug: &str, tool: &str, mut args: Value) -> ToolOutput {
    args["project"] = json!(slug);
    args["scene"] = json!("art");
    e.call_blocking(who, tool, args)
}

fn done(e: &Arc<Engine>, who: &Caller, slug: &str, tool: &str, args: Value) -> ToolOutput {
    let out = call(e, who, slug, tool, args.clone());
    assert!(!out.is_error(), "{tool} {args} failed: {}", out.text);
    out
}

fn refused(e: &Arc<Engine>, who: &Caller, slug: &str, tool: &str, args: Value) -> kaer_core::KaerError {
    let out = call(e, who, slug, tool, args.clone());
    out.error.unwrap_or_else(|| panic!("{tool} {args} should fail but returned: {}", out.text))
}

fn stroke(color: &str, x0: f64, x1: f64, y: f64, size: f64) -> Value {
    json!({ "strokes": [{ "color": color, "size": size, "hardness": 1, "smoothing": 0, "points": [[x0, y], [x1, y]] }] })
}

fn eraser(x0: f64, x1: f64, y: f64) -> Value {
    json!({ "strokes": [{ "brush": "eraser", "size": 60, "hardness": 1, "points": [[x0, y], [x1, y]] }] })
}

fn tiles(e: &Engine, slug: &str) -> BTreeMap<String, String> {
    match &scene(e, slug, "art").nodes["canvas"].kind {
        NodeKind::Paint { cels, .. } => cels[0].tiles.clone(),
        other => panic!("not a paint layer: {other:?}"),
    }
}

fn txn(out: &ToolOutput) -> i64 {
    out.data["txn"].as_i64().or_else(|| out.data["rev"].as_i64()).expect("txn")
}

#[test]
fn undo_by_id_refuses_to_wipe_later_paint_in_the_same_tiles() {
    let (_d, e, slug, agent) = setup();
    let me = Caller::person();
    // #1: a red band over tiles 0–5 of row 0; #2 (someone else): an eraser pass over tiles 3–5.
    done(&e, &me, &slug, "paint", stroke("#ff0000", 20.0, 1500.0, 100.0, 40.0));
    let erased = done(&e, &agent, &slug, "paint", eraser(900.0, 1400.0, 100.0));
    let before = tiles(&e, &slug);
    let rev = scene(&e, &slug, "art").rev;

    let err = refused(&e, &me, &slug, "history", json!({"action": "undo", "id": 1}));
    assert_eq!(err.code.as_str(), "conflict", "{err:?}");
    assert_eq!(err.at.as_deref(), Some("id"));
    assert!(err.message.starts_with("undoing #1 would wipe 1 later change to the same things (canvas: 3 tiles): #2 claude-code"), "{}", err.message);
    let hint = err.hint.unwrap();
    assert!(hint.contains("{\"action\":\"undo\",\"id\":2}") && hint.contains("\"force\": true"), "{hint}");
    assert_eq!(tiles(&e, &slug), before, "nothing was undone");
    assert_eq!(scene(&e, &slug, "art").rev, rev);
    // the eraser pass is still there
    assert!(erased.data["tiles_changed"].as_u64().unwrap() >= 3);

    // force restores anyway and says what it went over
    let out = done(&e, &me, &slug, "history", json!({"action": "undo", "id": 1, "force": true}));
    assert!(out.text.contains("undid #1") && out.text.contains("forced over later #2"), "{}", out.text);
    assert_eq!(out.data["forced"], json!([2]));
    assert!(tiles(&e, &slug).is_empty(), "every tile is back to before #1");
}

#[test]
fn undo_by_id_without_overlap_works_as_before() {
    let (_d, e, slug, agent) = setup();
    let me = Caller::person();
    done(&e, &me, &slug, "paint", stroke("#ff0000", 20.0, 200.0, 40.0, 10.0));
    done(&e, &agent, &slug, "paint", stroke("#0000ff", 1300.0, 1500.0, 450.0, 10.0));
    let theirs = tiles(&e, &slug)["5,1"].clone();
    let out = done(&e, &me, &slug, "history", json!({"action": "undo", "id": 1}));
    assert!(out.text.contains("undid #1") && out.text.contains("redo reverts this"), "{}", out.text);
    assert_eq!(out.data["forced"], json!([]));
    let now = tiles(&e, &slug);
    assert_eq!(now.keys().cloned().collect::<Vec<_>>(), vec!["5,1".to_string()]);
    assert_eq!(now["5,1"], theirs);
}

#[test]
fn a_later_change_that_was_undone_again_does_not_block() {
    let (_d, e, slug, agent) = setup();
    let me = Caller::person();
    done(&e, &me, &slug, "paint", stroke("#ff0000", 20.0, 200.0, 40.0, 10.0));
    done(&e, &agent, &slug, "paint", stroke("#0000ff", 20.0, 200.0, 40.0, 30.0));
    done(&e, &agent, &slug, "history", json!({"action": "undo"}));
    let out = done(&e, &me, &slug, "history", json!({"action": "undo", "id": 1}));
    assert!(out.text.contains("undid #1"), "{}", out.text);
    assert!(tiles(&e, &slug).is_empty());
}

#[test]
fn vector_props_are_checked_too() {
    let (_d, e, slug, agent) = setup();
    let me = Caller::person();
    let update = |set: Value| json!({"ops": [{"op": "update", "target": "box", "set": set}]});
    done(&e, &me, &slug, "edit", update(json!({"x": 10})));
    done(&e, &agent, &slug, "edit", update(json!({"x": 50, "fill": "#00ff00"})));
    // plain undo targets my #1, which the agent's #2 moved again
    let err = refused(&e, &me, &slug, "history", json!({"action": "undo"}));
    assert_eq!(err.code.as_str(), "conflict");
    assert_eq!(err.at.as_deref(), Some("action"), "a plain undo passed no id");
    assert!(err.message.contains("(box.x)") && err.message.contains("#2 claude-code"), "{}", err.message);
    assert_eq!(scene(&e, &slug, "art").nodes["box"].x, 50.0);
    // a different prop is fine
    done(&e, &me, &slug, "edit", update(json!({"opacity": 0.5})));
    done(&e, &agent, &slug, "edit", update(json!({"y": 7})));
    let out = done(&e, &me, &slug, "history", json!({"action": "undo"}));
    assert!(out.text.contains("undid #3"), "{}", out.text);
    let b = scene(&e, &slug, "art").nodes["box"].clone();
    assert_eq!((b.opacity, b.x, b.y), (1.0, 50.0, 7.0));
}

#[test]
fn plain_undo_after_an_undo_by_id_says_what_it_skipped() {
    let (_d, e, slug, agent) = setup();
    // #1 and #2 paint different tiles; #3 undoes #1 by id.
    done(&e, &agent, &slug, "paint", stroke("#ff0000", 20.0, 200.0, 40.0, 10.0));
    let first = tiles(&e, &slug)["0,0"].clone();
    done(&e, &agent, &slug, "paint", stroke("#0000ff", 1300.0, 1500.0, 450.0, 10.0));
    let out = done(&e, &agent, &slug, "history", json!({"action": "undo", "id": 1}));
    assert_eq!(txn(&out), 3);
    // Plain undo steps back through the agent's own changes: #2, not the undo entry #3.
    let out = done(&e, &agent, &slug, "history", json!({"action": "undo"}));
    assert!(out.text.starts_with("rev 4 · undid #2 "), "{}", out.text);
    assert!(
        out.text.contains("skipped your undo #3 (of #1)") && out.text.contains("history {\"action\":\"undo\",\"id\":3} brings #1 back"),
        "{}",
        out.text
    );
    assert_eq!(out.data["skipped"], json!([3]));
    assert!(tiles(&e, &slug).is_empty());
    // ... and undoing the undo entry brings #1 back.
    let out = done(&e, &agent, &slug, "history", json!({"action": "undo", "id": 3}));
    assert!(out.text.contains("undid #3"), "{}", out.text);
    assert_eq!(tiles(&e, &slug).get("0,0"), Some(&first));
    // Consecutive plain undos say nothing about undo entries they step over.
    done(&e, &agent, &slug, "paint", stroke("#00ff00", 20.0, 200.0, 300.0, 10.0));
    done(&e, &agent, &slug, "paint", stroke("#00ff00", 400.0, 500.0, 300.0, 10.0));
    done(&e, &agent, &slug, "history", json!({"action": "undo"}));
    let out = done(&e, &agent, &slug, "history", json!({"action": "undo"}));
    assert!(!out.text.contains("skipped"), "{}", out.text);
}

#[test]
fn redo_refuses_to_wipe_a_later_change() {
    let (_d, e, slug, agent) = setup();
    let me = Caller::person();
    done(&e, &me, &slug, "paint", stroke("#ff0000", 20.0, 200.0, 40.0, 10.0));
    done(&e, &me, &slug, "history", json!({"action": "undo"}));
    done(&e, &agent, &slug, "paint", stroke("#0000ff", 30.0, 220.0, 40.0, 20.0));
    let theirs = tiles(&e, &slug);
    let err = refused(&e, &me, &slug, "history", json!({"action": "redo"}));
    assert_eq!(err.code.as_str(), "conflict");
    assert!(err.message.starts_with("redoing #1 would wipe 1 later change to the same things (canvas: 1 tile): #3 claude-code"), "{}", err.message);
    assert_eq!(tiles(&e, &slug), theirs);
    let out = done(&e, &me, &slug, "history", json!({"action": "redo", "force": true}));
    assert!(out.text.contains("redid") && out.text.contains("forced over later #3"), "{}", out.text);
    assert_ne!(tiles(&e, &slug), theirs);
}

#[test]
fn force_is_in_the_schema() {
    let h = kaer_engine::catalog::tool("history").unwrap();
    assert!(h.check(&json!({"action": "undo", "id": 3, "force": true})).is_ok());
    assert!(h.description.contains("force"), "{}", h.description);
}
