//! End-to-end use of the public API: workspace → project → scenes, history,
//! assets, trash.

use kaer_core::ops::{apply_all, Op};
use kaer_core::{AssetKind, Node, NodeKind, ProjectSettings, Scene, SceneKind};
use kaer_store::{paths, HistoryQuery, NewTxn, UndoScope, Workspace};
use std::io::Cursor;

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba([200, 100, 50, 255]));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn full_flow() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::open(tmp.path().join("Kaer Studio")).unwrap();
    let (slug, project) = ws.create_project("Rooftop Cat", ProjectSettings::default()).unwrap();
    assert_eq!(slug, "rooftop-cat");

    // A scene and one change.
    let mut scene = Scene::new("shot-01", "Rooftop", SceneKind::Shot, 1920, 1080, 24);
    scene.order = project.next_order().unwrap();
    project.create_scene(&scene).unwrap();
    let mut next = scene.clone();
    let ops = vec![Op::Insert { nodes: vec![Node::new("moon", "moon", NodeKind::Ellipse { rx: 40.0, ry: 40.0 })], parent: None, index: 0, tracks: vec![] }];
    let inverse = apply_all(&mut next, &ops).unwrap();
    next.rev = 1;
    let txn = NewTxn { author: "Claude Code".into(), author_kind: "agent".into(), summary: "add moon".into(), ops, inverse, ..Default::default() };
    let id = project.commit(&next, 0, &txn).unwrap();
    assert_eq!(project.last_undoable("shot-01", UndoScope::Author("Claude Code")).unwrap().unwrap().id, id);
    assert_eq!(project.history(&HistoryQuery::default()).unwrap()[0].summary, "add moon");

    // Assets: image probe, dedupe, cache.
    let bytes = png(64, 32);
    let a = project.import_bytes(&bytes, "moon.png", None, None).unwrap();
    assert_eq!((a.kind, a.width, a.height, a.mime.as_str()), (AssetKind::Image, Some(64), Some(32), "image/png"));
    let file = tmp.path().join("moon-copy.png");
    std::fs::write(&file, &bytes).unwrap();
    let b = project.import_path(&file, Some("Moon")).unwrap();
    assert_eq!(a.hash, b.hash);
    assert_eq!(project.list_assets(Some(AssetKind::Image)).unwrap().len(), 1);
    let got = project.assets().get_bytes(&a.hash).unwrap().unwrap();
    assert_eq!(got.len(), bytes.len());
    let tiles = project.assets().put_many(&[png(4, 4), png(4, 4)]).unwrap();
    assert_eq!(tiles[0], tiles[1]);

    // Exports stay servable inside the workspace.
    let out = paths::unique_file_path(&paths::exports_dir(project.dir()).unwrap(), "Shot 01: final.png");
    std::fs::write(&out, &bytes).unwrap();
    assert!(paths::is_servable_file(ws.root(), &out));

    // Listing reflects the scene and cover.
    let list = ws.list_projects().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].scenes, list[0].cover.as_deref()), (1, Some("shot-01")));
    assert_eq!((list[0].width, list[0].height, list[0].fps, list[0].template.as_deref()), (1920, 1080, 24, None));

    // Trash and restore keep everything.
    drop(project);
    let entry = ws.delete_project(&slug).unwrap();
    assert!(ws.list_projects().unwrap().is_empty());
    let slug = ws.restore_project(&entry.name).unwrap();
    let project = ws.open_project(&slug).unwrap();
    assert_eq!(project.scene("shot-01").unwrap().rev, 1);
    assert!(project.assets().contains(&a.hash));
}
