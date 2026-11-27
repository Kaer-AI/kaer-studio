use super::*;
use crate::TxnId;
use kaer_core::ops::{apply_all, Op};
use kaer_core::{AssetKind, ErrorCode, LibraryItem, Node, NodeKind, ProjectSettings};
use serde_json::json;
use std::time::Instant;

fn meta(name: &str) -> ProjectMeta {
    ProjectMeta {
        id: "p_test".into(),
        name: name.into(),
        created: 1,
        updated: 1,
        settings: ProjectSettings::default(),
        film: Default::default(),
        palettes: vec![],
        brief: String::new(),
        meta: Default::default(),
    }
}

fn new_project() -> (tempfile::TempDir, Arc<Project>) {
    let d = tempfile::tempdir().unwrap();
    let p = Project::create(&d.path().join("proj"), &meta("Test")).unwrap();
    (d, p)
}

fn scene(id: &str, order: i64) -> Scene {
    let mut s = Scene::new(id, id, SceneKind::Shot, 640, 360, 24);
    s.order = order;
    s
}

fn rect(id: &str, x: f64) -> Node {
    let mut n = Node::new(id, id, NodeKind::Rect { w: 10.0, h: 10.0, r: 0.0 });
    n.x = x;
    n
}

/// Apply `ops` to `scene`, bump rev and commit as `author`.
fn edit(p: &Project, scene: &mut Scene, ops: Vec<Op>, author: &str, undo_of: Option<TxnId>) -> Result<TxnId> {
    let mut next = scene.clone();
    let inverse = apply_all(&mut next, &ops)?;
    next.rev = scene.rev + 1;
    let txn = NewTxn {
        author: author.into(),
        author_kind: "agent".into(),
        session: Some(format!("s-{author}")),
        summary: format!("{} ops", ops.len()),
        ops,
        inverse,
        focus: Some([1.0, 2.0]),
        undo_of,
    };
    let id = p.commit(&next, scene.rev, &txn)?;
    *scene = next;
    Ok(id)
}

fn insert(id: &str, x: f64) -> Op {
    Op::Insert { nodes: vec![rect(id, x)], parent: None, index: 0, tracks: vec![] }
}

fn set_x(id: &str, x: f64) -> Op {
    let mut values = serde_json::Map::new();
    values.insert("x".into(), json!(x));
    Op::Set { id: id.into(), values }
}

/// Undo `target` the way the engine will: apply its inverse as a new txn.
fn undo(p: &Project, scene: &mut Scene, target: TxnId, author: &str) -> Result<TxnId> {
    let rec = p.txn(target)?;
    edit(p, scene, rec.inverse, author, Some(target))
}

#[test]
fn create_open_reopen() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("proj");
    {
        let p = Project::create(&dir, &meta("Film")).unwrap();
        p.create_scene(&scene("shot-01", 0)).unwrap();
        assert_eq!(Project::create(&dir, &meta("Again")).unwrap_err().code, ErrorCode::Conflict);
    }
    let p = Project::open(&dir).unwrap();
    assert_eq!(p.meta().unwrap().name, "Film");
    assert_eq!(p.scenes().unwrap().len(), 1);
    assert!(dir.join(ASSETS_DIR).is_dir());
    let journal: String = p.conn.lock().query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
    assert_eq!(journal.to_lowercase(), "wal");
    let fk: i64 = p.conn.lock().query_row("PRAGMA foreign_keys", [], |r| r.get(0)).unwrap();
    assert_eq!(fk, 1);
    let v: u32 = p.conn.lock().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(v, SCHEMA_VERSION);
    assert_eq!(Project::open(&d.path().join("nope")).unwrap_err().code, ErrorCode::NotFound);
}

#[test]
fn newer_schema_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("proj");
    let p = Project::create(&dir, &meta("Film")).unwrap();
    p.conn.lock().pragma_update(None, "user_version", SCHEMA_VERSION + 1).unwrap();
    drop(p);
    assert_eq!(Project::open(&dir).unwrap_err().code, ErrorCode::Unsupported);
}

#[test]
fn meta_roundtrip_and_updated() {
    let (_d, p) = new_project();
    let mut m = p.meta().unwrap();
    m.brief = "A cat on a roof.".into();
    m.palettes.push(kaer_core::Palette { id: "dusk".into(), name: "Dusk".into(), colors: vec![] });
    p.put_meta(&m).unwrap();
    let back = p.meta().unwrap();
    assert_eq!(back.brief, m.brief);
    assert_eq!(back.palettes.len(), 1);
    assert!(back.updated > 1);
}

#[test]
fn scenes_crud_order_and_restore() {
    let (_d, p) = new_project();
    assert_eq!(p.next_order().unwrap(), 0);
    p.create_scene(&scene("b", 1)).unwrap();
    p.create_scene(&scene("a", 0)).unwrap();
    let mut still = Scene::new("c", "Painting", SceneKind::Still, 100, 50, 24);
    still.order = 2;
    still.nodes.insert("x".into(), rect("x", 0.0));
    still.roots.push("x".into());
    p.create_scene(&still).unwrap();
    assert_eq!(p.create_scene(&scene("a", 9)).unwrap_err().code, ErrorCode::Conflict);
    assert_eq!(p.create_scene(&scene("bad id", 9)).unwrap_err().code, ErrorCode::InvalidArgument);
    let ids: Vec<_> = p.scenes().unwrap().into_iter().map(|s| s.id).collect();
    assert_eq!(ids, ["a", "b", "c"]);
    let c = &p.scenes().unwrap()[2];
    assert_eq!((c.name.as_str(), c.kind, c.width, c.height, c.duration, c.nodes), ("Painting", SceneKind::Still, 100, 50, 1, 1));
    assert_eq!(p.next_order().unwrap(), 3);

    let list = p.reorder(&["c", "a"]).unwrap();
    let ids: Vec<_> = list.iter().map(|s| (s.id.as_str(), s.order)).collect();
    assert_eq!(ids, [("c", 0), ("a", 1), ("b", 2)]);
    assert_eq!(p.scene("c").unwrap().order, 0);
    assert_eq!(p.scene("c").unwrap().rev, 0);
    assert_eq!(p.reorder(&["a", "a"]).unwrap_err().code, ErrorCode::InvalidArgument);
    let e = p.reorder(&["zz"]).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
    assert_eq!(e.at.as_deref(), Some("ids[0]"));

    p.delete_scene("a").unwrap();
    assert_eq!(p.scenes().unwrap().len(), 2);
    assert_eq!(p.scene_count().unwrap(), 2);
    let e = p.scene("a").unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
    assert!(e.hint.unwrap().contains("restore"));
    assert_eq!(p.deleted_scenes().unwrap()[0].id, "a");
    assert!(p.deleted_scenes().unwrap()[0].deleted_ms.is_some());
    assert_eq!(p.restore_scene("a").unwrap().id, "a");
    assert!(p.restore_scene("a").is_err());
    p.purge_scene("a").unwrap();
    assert!(!p.scene_exists("a").unwrap());
    let e = p.scene("nope").unwrap_err();
    assert!(e.hint.unwrap().contains("c, b"));
}

#[test]
fn cover_scene_prefers_meta() {
    let (_d, p) = new_project();
    assert_eq!(p.cover_scene().unwrap(), None);
    p.create_scene(&scene("one", 0)).unwrap();
    p.create_scene(&scene("two", 1)).unwrap();
    assert_eq!(p.cover_scene().unwrap().as_deref(), Some("one"));
    let mut m = p.meta().unwrap();
    m.meta.insert("cover".into(), json!("two"));
    p.put_meta(&m).unwrap();
    assert_eq!(p.cover_scene().unwrap().as_deref(), Some("two"));
    p.delete_scene("two").unwrap();
    assert_eq!(p.cover_scene().unwrap().as_deref(), Some("one"));
}

#[test]
fn commit_and_rev_conflict() {
    let (_d, p) = new_project();
    let mut s = scene("shot", 0);
    p.create_scene(&s).unwrap();
    let stale = s.clone();
    let id = edit(&p, &mut s, vec![insert("sun", 5.0)], "Claude", None).unwrap();
    assert_eq!(p.scene_rev("shot").unwrap(), 1);
    let stored = p.scene("shot").unwrap();
    assert_eq!(stored, s);
    assert_eq!(p.scenes().unwrap()[0].nodes, 1);
    assert_eq!(p.scenes().unwrap()[0].rev, 1);

    // A writer that read rev 0 loses.
    let mut stale = stale;
    let e = edit(&p, &mut stale, vec![insert("moon", 1.0)], "Other", None).unwrap_err();
    assert_eq!(e.code, ErrorCode::Conflict);
    assert!(e.message.contains("rev 1"), "{}", e.message);
    assert_eq!(p.history(&HistoryQuery::default()).unwrap().len(), 1);

    // rev must move forward.
    let txn = NewTxn { author: "x".into(), ..Default::default() };
    assert_eq!(p.commit(&s, 1, &txn).unwrap_err().code, ErrorCode::InvalidArgument);
    // Unknown and deleted scenes.
    let mut ghost = scene("ghost", 0);
    ghost.rev = 1;
    assert_eq!(p.commit(&ghost, 0, &txn).unwrap_err().code, ErrorCode::NotFound);

    let rec = p.txn(id).unwrap();
    assert_eq!(rec.info.kind, TxnKind::Do);
    assert_eq!((rec.info.rev_before, rec.info.rev), (0, 1));
    assert_eq!(rec.info.focus, Some([1.0, 2.0]));
    assert_eq!(rec.info.op_count, 1);
    assert_eq!(rec.ops.len(), 1);
    assert_eq!(rec.inverse, vec![Op::Remove { id: "sun".into() }]);
    let core = rec.to_txn();
    assert_eq!((core.id, core.rev_after, core.undone), (id, 1, false));
    assert_eq!(p.txn(999).unwrap_err().code, ErrorCode::NotFound);
    assert!(p.meta().unwrap().updated >= rec.info.created_ms);
}

#[test]
fn history_paging_and_filters() {
    let (_d, p) = new_project();
    let mut a = scene("a", 0);
    let mut b = scene("b", 1);
    p.create_scene(&a).unwrap();
    p.create_scene(&b).unwrap();
    edit(&p, &mut a, vec![insert("n0", 0.0)], "Ann", None).unwrap();
    for i in 1..12 {
        let who = if i % 2 == 0 { "Ann" } else { "Bob" };
        edit(&p, &mut a, vec![set_x("n0", i as f64)], who, None).unwrap();
        edit(&p, &mut b, vec![insert(&format!("m{i}"), 0.0)], who, None).unwrap();
    }
    let all = p.history(&HistoryQuery { limit: 1000, ..Default::default() }).unwrap();
    assert_eq!(all.len(), 23);
    assert!(all.windows(2).all(|w| w[0].id > w[1].id));

    let mut seen = Vec::new();
    let mut before = None;
    loop {
        let page = p.history(&HistoryQuery { scene: Some("a".into()), before, limit: 5, ..Default::default() }).unwrap();
        if page.is_empty() {
            break;
        }
        assert!(page.len() <= 5);
        before = page.last().map(|t| t.id);
        seen.extend(page.into_iter().map(|t| t.id));
    }
    assert_eq!(seen.len(), 12);
    assert!(seen.windows(2).all(|w| w[0] > w[1]));

    let bob_b = p.history(&HistoryQuery { scene: Some("b".into()), author: Some("Bob".into()), ..Default::default() }).unwrap();
    assert_eq!(bob_b.len(), 6);
    assert!(bob_b.iter().all(|t| t.author == "Bob" && t.scene == "b"));
    let by_session = p.history(&HistoryQuery { session: Some("s-Ann".into()), ..Default::default() }).unwrap();
    assert!(by_session.iter().all(|t| t.author == "Ann"));
    assert_eq!(p.history(&HistoryQuery::default()).unwrap().len(), 23);
}

#[test]
fn undo_redo_linkage() {
    let (_d, p) = new_project();
    let mut s = scene("s", 0);
    p.create_scene(&s).unwrap();
    let d1 = edit(&p, &mut s, vec![insert("a", 0.0)], "Ann", None).unwrap();
    let d2 = edit(&p, &mut s, vec![set_x("a", 50.0)], "Ann", None).unwrap();
    let other = edit(&p, &mut s, vec![insert("b", 0.0)], "Bob", None).unwrap();
    let ann = UndoScope::Author("Ann");

    assert_eq!(p.last_undoable("s", ann).unwrap().unwrap().id, d2);
    assert_eq!(p.last_undoable("s", UndoScope::Author("Bob")).unwrap().unwrap().id, other);
    assert_eq!(p.last_undoable("s", UndoScope::Session("s-Ann")).unwrap().unwrap().id, d2);
    assert!(p.last_redoable("s", ann).unwrap().is_none());

    let u2 = undo(&p, &mut s, d2, "Ann").unwrap();
    assert_eq!(p.txn(u2).unwrap().info.kind, TxnKind::Undo);
    assert_eq!(p.txn(d2).unwrap().info.undone_by, Some(u2));
    assert_eq!(p.txn(u2).unwrap().info.undo_of, Some(d2));
    assert_eq!(s.node("a").unwrap().x, 0.0);
    assert_eq!(p.last_undoable("s", ann).unwrap().unwrap().id, d1);
    // Undoing twice is a conflict and leaves the scene untouched.
    let rev = s.rev;
    let e = undo(&p, &mut s, d2, "Ann").unwrap_err();
    assert_eq!(e.code, ErrorCode::Conflict);
    assert_eq!(p.scene_rev("s").unwrap(), rev);

    let u1 = undo(&p, &mut s, d1, "Ann").unwrap();
    assert!(p.last_undoable("s", ann).unwrap().is_none());
    // Redo walks back: newest undo first.
    assert_eq!(p.last_redoable("s", ann).unwrap().unwrap().id, u1);
    let r1 = undo(&p, &mut s, u1, "Ann").unwrap();
    assert_eq!(p.txn(r1).unwrap().info.kind, TxnKind::Redo);
    assert!(s.node("a").is_some());
    assert_eq!(p.last_redoable("s", ann).unwrap().unwrap().id, u2);
    assert_eq!(p.last_undoable("s", ann).unwrap().unwrap().id, r1);
    // A new forward change clears the redo stack.
    edit(&p, &mut s, vec![set_x("a", 7.0)], "Ann", None).unwrap();
    assert!(p.last_redoable("s", ann).unwrap().is_none());

    // Undo targets must belong to the scene.
    let mut t = scene("t", 1);
    p.create_scene(&t).unwrap();
    let e = edit(&p, &mut t, vec![insert("q", 0.0)], "Ann", Some(other)).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    let e = edit(&p, &mut t, vec![insert("q", 0.0)], "Ann", Some(12345)).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
}

#[test]
fn checkpoints_restore() {
    let (_d, p) = new_project();
    let mut a = scene("a", 0);
    let mut b = scene("b", 1);
    p.create_scene(&a).unwrap();
    p.create_scene(&b).unwrap();
    edit(&p, &mut a, vec![insert("n", 1.0)], "Ann", None).unwrap();
    let all = p.create_checkpoint(None, "before lighting").unwrap();
    let only_b = p.create_checkpoint(Some("b"), "b only").unwrap();
    assert_eq!((all.scenes, only_b.scenes), (2, 1));
    assert_eq!(p.create_checkpoint(Some("zz"), "x").unwrap_err().code, ErrorCode::NotFound);

    edit(&p, &mut a, vec![set_x("n", 99.0)], "Ann", None).unwrap();
    edit(&p, &mut b, vec![insert("m", 0.0)], "Ann", None).unwrap();

    let list = p.checkpoints(None).unwrap();
    assert_eq!(list.iter().map(|c| c.id).collect::<Vec<_>>(), vec![only_b.id, all.id]);
    assert_eq!(p.checkpoints(Some("a")).unwrap().len(), 1);

    let cp = p.checkpoint(all.id).unwrap();
    assert_eq!(cp.info.name, "before lighting");
    let saved_a = cp.scenes.iter().find(|s| s.id == "a").unwrap();
    assert_eq!(saved_a.node("n").unwrap().x, 1.0);
    assert_eq!(saved_a.rev, 1);
    assert!(cp.scenes.iter().find(|s| s.id == "b").unwrap().nodes.is_empty());

    // Write it back as a new txn on top of the current rev (the engine's restore).
    let mut restored = saved_a.clone();
    restored.rev = a.rev + 1;
    let txn = NewTxn { author: "You".into(), author_kind: "person".into(), summary: "restore checkpoint".into(), ..Default::default() };
    p.commit(&restored, a.rev, &txn).unwrap();
    assert_eq!(p.scene("a").unwrap().node("n").unwrap().x, 1.0);

    p.delete_checkpoint(only_b.id).unwrap();
    assert_eq!(p.checkpoint(only_b.id).unwrap_err().code, ErrorCode::NotFound);
    // Purging a scene drops its own checkpoints and history.
    p.purge_scene("b").unwrap();
    assert!(p.history(&HistoryQuery { scene: Some("b".into()), ..Default::default() }).unwrap().is_empty());
}

#[test]
fn library_assets_reviews_comments_threads_kv() {
    let (_d, p) = new_project();
    p.create_scene(&scene("s", 0)).unwrap();

    let item = LibraryItem {
        id: "hana".into(),
        name: "Hana".into(),
        tags: vec!["character".into()],
        notes: String::new(),
        roots: vec!["a".into()],
        nodes: [("a".to_string(), rect("a", 0.0))].into_iter().collect(),
        tracks: vec![],
        bounds: Some([0.0, 0.0, 10.0, 10.0]),
        thumb: None,
        created: 5,
    };
    p.put_library_item(&item).unwrap();
    let mut renamed = item.clone();
    renamed.name = "Hana v2".into();
    p.put_library_item(&renamed).unwrap();
    assert_eq!(p.library().unwrap(), vec![renamed.clone()]);
    assert_eq!(p.library_item("hana").unwrap(), renamed);
    p.delete_library_item("hana").unwrap();
    assert_eq!(p.library_item("hana").unwrap_err().code, ErrorCode::NotFound);

    let m = p.import_bytes(b"hello", "notes.txt", None, Some("render")).unwrap();
    assert_eq!(m.kind, AssetKind::File);
    let again = p.import_bytes(b"hello", "other.txt", None, None).unwrap();
    assert_eq!(again, m);
    assert_eq!(p.list_assets(None).unwrap().len(), 1);
    assert!(p.list_assets(Some(AssetKind::Image)).unwrap().is_empty());
    assert_eq!(p.asset_meta(&m.hash).unwrap().unwrap().source.as_deref(), Some("render"));
    assert!(p.assets().contains(&m.hash));
    assert!(p.delete_asset_meta(&m.hash).unwrap());
    assert!(p.asset_meta(&m.hash).unwrap().is_none());

    let rv = p.create_review(&NewReview { scene: "s".into(), frame: 3, message: "ok?".into(), author: "Claude".into(), image: None }).unwrap();
    assert!(rv.id.starts_with("rv_"));
    assert_eq!(p.reviews(Some(ReviewStatus::Pending), None).unwrap().len(), 1);
    assert_eq!(p.decide_review(&rv.id, ReviewStatus::Pending, None).unwrap_err().code, ErrorCode::InvalidArgument);
    let done = p.decide_review(&rv.id, ReviewStatus::Changes, Some("bigger sun")).unwrap();
    assert_eq!((done.status, done.note.as_deref()), (ReviewStatus::Changes, Some("bigger sun")));
    assert!(done.decided_ms.is_some());
    assert!(p.reviews(Some(ReviewStatus::Pending), Some("s")).unwrap().is_empty());
    let e = p.create_review(&NewReview { scene: "nope".into(), ..Default::default() }).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);

    let c = p.add_comment(&NewComment { scene: "s".into(), frame: Some(2), x: Some(1.5), y: None, text: "hi".into(), author: "You".into() }).unwrap();
    assert_eq!(p.comments(Some("s"), true).unwrap(), vec![c.clone()]);
    p.resolve_comment(&c.id, true).unwrap();
    assert!(p.comments(None, true).unwrap().is_empty());
    assert!(p.comments(None, false).unwrap()[0].resolved);
    p.delete_comment(&c.id).unwrap();
    assert_eq!(p.delete_comment(&c.id).unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(p.add_comment(&NewComment { scene: "zz".into(), ..Default::default() }).unwrap_err().code, ErrorCode::NotFound);

    p.put_thread("t1", "Lighting", &json!({"messages": [1, 2]})).unwrap();
    p.put_thread("t1", "Lighting pass", &json!({"messages": [1, 2, 3]})).unwrap();
    let (info, body) = p.thread("t1").unwrap().unwrap();
    assert_eq!(info.title, "Lighting pass");
    assert_eq!(body["messages"].as_array().unwrap().len(), 3);
    assert_eq!(p.threads().unwrap().len(), 1);
    assert!(p.delete_thread("t1").unwrap());
    assert!(p.thread("t1").unwrap().is_none());

    assert_eq!(p.kv_get("focus").unwrap(), None);
    p.kv_put("focus", &json!({"frame": 3})).unwrap();
    assert_eq!(p.kv_get("focus").unwrap(), Some(json!({"frame": 3})));
    assert!(p.kv_delete("focus").unwrap());
    assert!(!p.kv_delete("focus").unwrap());
}

#[test]
fn concurrent_commits_on_different_scenes() {
    let (_d, p) = new_project();
    let ids = ["left", "right", "third", "fourth"];
    for (i, id) in ids.iter().enumerate() {
        p.create_scene(&scene(id, i as i64)).unwrap();
    }
    let handles: Vec<_> = ids
        .iter()
        .map(|id| {
            let p = Arc::clone(&p);
            let id = id.to_string();
            std::thread::spawn(move || {
                let mut s = p.scene(&id).unwrap();
                for i in 0..40 {
                    edit(&p, &mut s, vec![insert(&format!("n{i}"), i as f64)], &id, None).unwrap();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    for id in ids {
        assert_eq!(p.scene_rev(id).unwrap(), 40);
        assert_eq!(p.scene(id).unwrap().nodes.len(), 40);
    }
    assert_eq!(p.history(&HistoryQuery { limit: 500, ..Default::default() }).unwrap().len(), 160);
}

#[test]
fn commit_is_fast_for_a_200_node_scene() {
    let (_d, p) = new_project();
    let mut s = scene("big", 0);
    for i in 0..200 {
        let id = format!("n{i}");
        let mut n = rect(&id, i as f64);
        n.fill = Some(kaer_core::Paint::Color("#ff8800".into()));
        n.meta.insert("role".into(), json!("prop"));
        s.nodes.insert(id.clone(), n);
        s.roots.push(id);
    }
    p.create_scene(&s).unwrap();
    // Warm up the statement cache.
    edit(&p, &mut s, vec![set_x("n0", 1.0)], "Ann", None).unwrap();
    let rounds = 50;
    let start = Instant::now();
    for i in 0..rounds {
        let mut next = s.clone();
        let ops = vec![set_x("n1", i as f64)];
        let inverse = apply_all(&mut next, &ops).unwrap();
        next.rev = s.rev + 1;
        let txn = NewTxn { author: "Ann".into(), author_kind: "agent".into(), summary: "move".into(), ops, inverse, ..Default::default() };
        p.commit(&next, s.rev, &txn).unwrap();
        s = next;
    }
    let per = start.elapsed() / rounds;
    eprintln!("commit of a 200-node scene: {per:?} per txn");
    // Generous bound: debug builds on shared CI; release target is < 2 ms.
    assert!(per.as_millis() < 50, "commit took {per:?}");
}
