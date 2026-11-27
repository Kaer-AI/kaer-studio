//! `Project::txns_after`: the changes an undo would land on top of.

use kaer_core::ops::{apply_all, Op};
use kaer_core::{Node, NodeKind, ProjectSettings, Scene, SceneKind};
use kaer_store::{NewTxn, Project, TxnKind, Workspace};
use serde_json::json;

fn commit(p: &Project, scene: &mut Scene, ops: Vec<Op>, summary: &str, undo_of: Option<i64>) -> i64 {
    let mut next = scene.clone();
    let inverse = apply_all(&mut next, &ops).unwrap();
    next.rev = scene.rev + 1;
    let txn = NewTxn { author: "a".into(), author_kind: "agent".into(), summary: summary.into(), ops, inverse, undo_of, ..Default::default() };
    let id = p.commit(&next, scene.rev, &txn).unwrap();
    *scene = next;
    id
}

fn set_x(id: &str, x: f64) -> Op {
    let mut values = serde_json::Map::new();
    values.insert("x".into(), json!(x));
    Op::Set { id: id.into(), values }
}

#[test]
fn later_txns_come_oldest_first_with_their_ops() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::open(tmp.path().join("ws")).unwrap();
    let (_, p) = ws.create_project("After", ProjectSettings::default()).unwrap();
    let mut s = Scene::new("s", "s", SceneKind::Still, 100, 100, 24);
    let mut other = Scene::new("o", "o", SceneKind::Still, 100, 100, 24);
    other.order = 1;
    p.create_scene(&s).unwrap();
    p.create_scene(&other).unwrap();

    let node = Node::new("box", "box", NodeKind::Rect { w: 5.0, h: 5.0, r: 0.0 });
    let first = commit(&p, &mut s, vec![Op::Insert { nodes: vec![node.clone()], parent: None, index: 0, tracks: vec![] }], "add box", None);
    let moved = commit(&p, &mut s, vec![set_x("box", 10.0)], "move box", None);
    commit(&p, &mut other, vec![Op::Insert { nodes: vec![node], parent: None, index: 0, tracks: vec![] }], "elsewhere", None);
    let inverse = p.txn(moved).unwrap().inverse;
    let undo = commit(&p, &mut s, inverse, "undo: move box", Some(moved));

    let later = p.txns_after("s", first, 0).unwrap();
    let ids: Vec<i64> = later.iter().map(|t| t.info.id).collect();
    assert_eq!(ids, vec![moved, undo], "only scene s, oldest first");
    assert_eq!(later[0].ops, vec![set_x("box", 10.0)]);
    assert_eq!(later[0].info.undone_by, Some(undo));
    assert_eq!((later[1].info.kind, later[1].info.undo_of), (TxnKind::Undo, Some(moved)));
    assert_eq!(p.txns_after("s", first, 1).unwrap().len(), 1, "limit caps the page");
    assert!(p.txns_after("s", undo, 0).unwrap().is_empty());
}
