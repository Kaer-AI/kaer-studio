use kaer_core::anim::evaluate;
use kaer_core::edit::{apply_edits, EditOp, KeyInput};
use kaer_core::model::{reveal_cut, Ease, Key, Node, NodeKind, Scene, SceneKind, Track};
use kaer_engine::presets::{compile, Compiled, POP_OVERSHOOT};
use serde_json::{json, Value};

fn add(scene: &mut Scene, parent: Option<&str>, v: Value) {
    let mut n: Node = serde_json::from_value(v).expect("node json");
    n.parent = parent.map(str::to_string);
    let id = n.id.clone();
    match parent {
        Some(p) => scene.nodes.get_mut(p).expect("parent exists").children.push(id.clone()),
        None => scene.roots.push(id.clone()),
    }
    scene.nodes.insert(id, n);
}

fn shot() -> Scene {
    let mut s = Scene::new("shot-01", "Rooftop", SceneKind::Shot, 1920, 1080, 24);
    s.duration = 120;
    add(&mut s, None, json!({"id": "hana", "name": "hana", "type": "rect", "w": 100, "h": 200, "x": 200, "y": 600}));
    add(&mut s, None, json!({"id": "title", "name": "title", "type": "text", "text": "Hello"}));
    add(&mut s, None, json!({"id": "star", "name": "star", "type": "path", "d": "M0 0 L10 0 L5 8 Z"}));
    add(&mut s, None, json!({"id": "wheel", "name": "wheel", "type": "ellipse", "rx": 20, "ry": 20, "rotate": 30}));
    add(&mut s, None, json!({"id": "caption", "name": "caption", "type": "text", "text": "Once upon a time"}));
    add(&mut s, None, json!({"id": "eyes", "name": "eyes", "type": "group", "switch": "open"}));
    add(&mut s, Some("eyes"), json!({"id": "eyes-open", "name": "open", "type": "ellipse", "rx": 4, "ry": 6}));
    add(&mut s, Some("eyes"), json!({"id": "eyes-closed", "name": "closed", "type": "path", "d": "M0 0 L8 0"}));
    add(&mut s, None, json!({"id": "mouth", "name": "mouth", "type": "group", "switch": "closed"}));
    for m in ["closed", "half", "open", "round"] {
        add(&mut s, Some("mouth"), json!({"id": format!("mouth-{m}"), "name": m, "type": "ellipse", "rx": 5, "ry": 3}));
    }
    add(&mut s, None, json!({"id": "legs", "name": "legs", "type": "group", "switch": "a"}));
    for l in ["a", "b", "c"] {
        add(&mut s, Some("legs"), json!({"id": format!("legs-{l}"), "name": l, "type": "rect", "w": 10, "h": 40}));
    }
    s
}

fn run(scene: &Scene, items: Value) -> Compiled {
    let list = items.as_array().cloned().expect("items array");
    compile(scene, &list).unwrap_or_else(|e| panic!("{}", e.to_line()))
}

/// The keys written for target/prop (each op replaces the whole track).
fn keys<'a>(c: &'a Compiled, target: &str, prop: &str) -> &'a [KeyInput] {
    c.ops
        .iter()
        .find_map(|op| match op {
            EditOp::Keys { target: t, prop: p, keys, replace } if t == target && p == prop => {
                assert!(*replace, "preset ops replace the track");
                Some(keys.as_slice())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no keys for {target}.{prop} in {:?}", c.ops))
}

fn has_keys(c: &Compiled, target: &str, prop: &str) -> bool {
    c.ops.iter().any(|op| matches!(op, EditOp::Keys { target: t, prop: p, .. } if t == target && p == prop))
}

fn num(k: &KeyInput) -> f64 {
    k.value.as_f64().expect("number key")
}

fn names(ks: &[KeyInput]) -> Vec<&str> {
    ks.iter().map(|k| k.value.as_str().expect("name key")).collect()
}

#[test]
fn move_keys_start_and_end() {
    let s = shot();
    let c = run(&s, json!([{ "preset": "move", "target": "hana", "to": [900, 600], "start": 0, "end": 30, "ease": "ease-out" }]));
    let x = keys(&c, "hana", "x");
    assert_eq!(x.len(), 2);
    assert_eq!((x[0].frame, num(&x[0]), x[0].ease), (0, 200.0, Some(Ease::EaseOut)));
    assert_eq!((x[1].frame, num(&x[1]), x[1].ease), (30, 900.0, None));
    assert!(!has_keys(&c, "hana", "y"), "y does not change");
    assert_eq!(c.summary.len(), 1);

    // explicit from; default length is half a second
    let c = run(&s, json!([{ "preset": "move", "target": "hana", "from": [0, 0], "to": [10, 20], "start": 12 }]));
    let y = keys(&c, "hana", "y");
    assert_eq!((y[0].frame, num(&y[0]), y[1].frame, num(&y[1])), (12, 0.0, 24, 20.0));
}

#[test]
fn camera_presets() {
    let s = shot();
    let c = run(
        &s,
        json!([
            { "preset": "pan", "from": [700, 540], "to": [1200, 540], "start": 0, "end": 72, "ease": "ease-in-out" },
            { "preset": "zoom", "to": 1.3, "start": 0, "end": 72 },
        ]),
    );
    let x = keys(&c, "camera", "x");
    assert_eq!((num(&x[0]), num(&x[1]), x[1].frame), (700.0, 1200.0, 72));
    let z = keys(&c, "camera", "zoom");
    assert_eq!((num(&z[0]), num(&z[1])), (1.0, 1.3));
    let e = compile(&s, &[json!({ "preset": "pan", "target": "hana", "to": [1, 1] })]).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("items[0].target"));
}

#[test]
fn shake_settles_back_to_rest() {
    let s = shot();
    let c = run(&s, json!([{ "preset": "shake", "target": "camera", "amplitude": 12, "start": 40, "end": 52 }]));
    for (prop, rest) in [("x", 960.0), ("y", 540.0)] {
        let ks = keys(&c, "camera", prop);
        assert!(ks.len() >= 6, "{prop}: {ks:?}");
        assert_eq!((ks[0].frame, num(&ks[0])), (40, rest));
        let last = ks.last().unwrap();
        assert_eq!((last.frame, num(last)), (52, rest));
        assert!(ks.iter().any(|k| (num(k) - rest).abs() > 1.0), "{prop} actually shakes");
        assert!(ks.iter().all(|k| (num(k) - rest).abs() <= 12.0 + 1e-9), "{prop} stays within the amplitude");
    }
    // deterministic, and node shakes default to the node position
    assert_eq!(run(&s, json!([{ "preset": "shake", "start": 40, "end": 52 }])).ops, run(&s, json!([{ "preset": "shake", "start": 40, "end": 52 }])).ops);
    let c = run(&s, json!([{ "preset": "shake", "target": "hana", "axis": "x", "start": 0, "end": 10 }]));
    assert_eq!(num(keys(&c, "hana", "x").last().unwrap()), 200.0);
    assert!(!has_keys(&c, "hana", "y"));
}

#[test]
fn blink_alternates_open_and_closed() {
    let s = shot();
    let c = run(&s, json!([{ "preset": "blink", "target": "eyes", "every": 24, "hold": 3, "start": 0, "end": 119 }]));
    let ks = keys(&c, "eyes", "switch");
    let seq = names(ks);
    assert_eq!(seq[0], "open");
    assert_eq!(ks[0].frame, 0);
    assert!(seq.len() >= 7, "{seq:?}");
    for (i, name) in seq.iter().enumerate() {
        assert_eq!(*name, if i % 2 == 0 { "open" } else { "closed" }, "{seq:?}");
    }
    for pair in ks.windows(2).skip(1).step_by(2) {
        assert_eq!(pair[1].frame - pair[0].frame, 3, "closed for `hold` frames");
    }
    assert!(ks.iter().all(|k| k.ease == Some(Ease::Hold)));
    assert!(ks.windows(2).all(|w| w[0].frame < w[1].frame));
    assert!(ks.last().unwrap().frame <= 119);
    // the summary names the frames each blink starts on
    let closed: Vec<String> = ks.iter().filter(|k| k.value == json!("closed")).map(|k| k.frame.to_string()).collect();
    assert!(closed.len() <= 6, "{closed:?}");
    assert_eq!(c.summary, [format!("blink eyes: {} blinks at {}", closed.len(), closed.join(", "))]);
}

#[test]
fn lipsync_begins_and_ends_closed_with_given_shapes() {
    let s = shot();
    let c = run(&s, json!([{ "preset": "lipsync", "target": "mouth", "text": "Wait for me!", "start": 24, "end": 60, "shapes": ["closed", "half", "open"] }]));
    let ks = keys(&c, "mouth", "switch");
    let seq = names(ks);
    assert_eq!((ks[0].frame, seq[0]), (24, "closed"));
    assert_eq!(*seq.last().unwrap(), "closed");
    assert!(ks.last().unwrap().frame <= 60);
    assert!(seq.iter().all(|n| ["closed", "half", "open"].contains(n)), "only the given shapes: {seq:?}");
    assert!(seq.contains(&"open") && seq.len() >= 4, "{seq:?}");
    assert!(ks.windows(2).all(|w| w[1].frame >= w[0].frame + 2), "mouth shapes hold 2+ frames: {ks:?}");
    assert!(ks.iter().all(|k| k.ease == Some(Ease::Hold)));

    // two shapes: open and half both map to the second one
    let c = run(&s, json!([{ "preset": "lipsync", "target": "mouth", "text": "Hello there", "shapes": ["closed", "open"] }]));
    assert!(names(keys(&c, "mouth", "switch")).iter().all(|n| ["closed", "open"].contains(n)));

    // Japanese text works too
    let c = run(&s, json!([{ "preset": "lipsync", "target": "mouth", "text": "まって！", "start": 0, "end": 30 }]));
    assert_eq!(*names(keys(&c, "mouth", "switch")).last().unwrap(), "closed");
}

#[test]
fn cycle_holds_each_value() {
    let s = shot();
    let c = run(&s, json!([{ "preset": "cycle", "target": "legs", "prop": "switch", "values": ["a", "b", "c", "b"], "every": 3, "start": 0, "end": 23 }]));
    let ks = keys(&c, "legs", "switch");
    assert_eq!(ks.iter().map(|k| k.frame).collect::<Vec<_>>(), [0, 3, 6, 9, 12, 15, 18, 21]);
    assert_eq!(names(ks), ["a", "b", "c", "b", "a", "b", "c", "b"]);
    assert!(ks.iter().all(|k| k.ease == Some(Ease::Hold)));
    let e = compile(&s, &[json!({ "preset": "cycle", "target": "legs", "values": ["a", "d"] })]).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("items[0].values[1]"));
}

#[test]
fn fades_pop_bob_spin_typewriter() {
    let s = shot();
    let c = run(
        &s,
        json!([
            { "preset": "fade_in", "target": "title", "start": 0, "end": 12 },
            { "preset": "fade_out", "target": "title", "start": 60, "end": 72 },
            { "preset": "pop", "target": "star", "start": 10, "end": 22 },
            { "preset": "bob", "target": "hana", "amplitude": 6, "period": 24, "start": 0, "end": 48 },
            { "preset": "spin", "target": "wheel", "turns": 2, "start": 0, "end": 48 },
            { "preset": "typewriter", "target": "caption", "start": 0, "end": 36 },
        ]),
    );
    let o = keys(&c, "title", "opacity");
    let pts: Vec<(u32, f64)> = o.iter().map(|k| (k.frame, num(k))).collect();
    assert_eq!(pts, [(0, 0.0), (12, 1.0), (60, 1.0), (72, 0.0)]);

    let p = keys(&c, "star", "scale");
    assert_eq!((p[0].frame, num(&p[0]), num(&p[2]), p[2].frame), (10, 0.0, 1.0, 22));
    assert!((num(&p[1]) - POP_OVERSHOOT).abs() < 1e-9);

    let b = keys(&c, "hana", "y");
    assert_eq!((b[0].frame, num(&b[0])), (0, 600.0));
    assert_eq!((b.last().unwrap().frame, num(b.last().unwrap())), (48, 600.0));
    assert!(b.iter().map(num).fold(f64::MAX, f64::min) < 595.0 && b.iter().map(num).fold(f64::MIN, f64::max) > 605.0);
    // quarter-period keys
    assert_eq!(b[1].frame, 6);

    let r = keys(&c, "wheel", "rotate");
    assert_eq!((num(&r[0]), num(&r[1])), (30.0, 750.0));

    // typewriter keys how many characters show, linear, from none to all 16
    let t = keys(&c, "caption", "reveal");
    let pts: Vec<(u32, f64, Option<Ease>)> = t.iter().map(|k| (k.frame, num(k), k.ease)).collect();
    assert_eq!(pts, [(0, 0.0, None), (36, 16.0, None)]);
    assert!(!has_keys(&c, "caption", "text"), "the text itself is not keyed");
    assert!(!c.ops.iter().any(|op| matches!(op, EditOp::Update { .. })), "the caption already says it");
    assert_eq!(c.summary.len(), 6);
    assert_eq!(c.summary[5], "typewriter caption: reveal 0→16 over 0–36");
}

/// The scene after applying compiled ops (one batch, as the animate tool does).
fn applied(scene: &Scene, c: &Compiled) -> Scene {
    let mut s = scene.clone();
    apply_edits(&mut s, &c.ops).unwrap_or_else(|e| panic!("{}", e.to_line()));
    s
}

/// Characters shown at `frame`: `None` = the whole text.
fn shown_at(scene: &Scene, id: &str, frame: f64) -> Option<usize> {
    match &evaluate(scene, frame).nodes[id].kind {
        NodeKind::Text { text, reveal, .. } => reveal_cut(text, *reveal),
        _ => panic!("{id} is not text"),
    }
}

fn base_text(scene: &Scene, id: &str) -> String {
    match &scene.nodes[id].kind {
        NodeKind::Text { text, .. } => text.clone(),
        _ => panic!("{id} is not text"),
    }
}

/// What the old typewriter wrote: growing prefixes on hold, from "".
fn old_typewriter(scene: &mut Scene, id: &str, text: &str, every: u32) {
    let mut keys = vec![Key { frame: 0, value: json!(""), ease: Ease::Hold }];
    for (i, (b, _)) in text.char_indices().skip(1).chain([(text.len(), ' ')]).enumerate() {
        keys.push(Key { frame: (i as u32 + 1) * every, value: json!(&text[..b]), ease: Ease::Hold });
    }
    scene.tracks.push(Track { target: id.into(), prop: "text".into(), keys });
}

#[test]
fn typewriter_reveals_centred_text_in_place() {
    let mut s = shot();
    add(&mut s, None, json!({"id": "sign", "name": "sign", "type": "text", "text": "Open late", "align": "middle", "x": 960}));
    // default length: 8 letters × 2 frames at 24 fps
    let c = run(&s, json!([{ "preset": "typewriter", "target": "sign", "start": 10 }]));
    let r = keys(&c, "sign", "reveal");
    assert_eq!(r.iter().map(|k| (k.frame, num(k), k.ease)).collect::<Vec<_>>(), [(10, 0.0, None), (26, 9.0, None)]);
    assert_eq!(c.ops.len(), 1, "{:?}", c.ops);
    assert_eq!(c.summary, ["typewriter sign: reveal 0→9 over 10–26"]);
    let done = applied(&s, &c);
    assert_eq!(base_text(&done, "sign"), "Open late", "the text is laid out whole from the start");
    // linear 0 → 9 over 16 frames, floored
    let at: Vec<Option<usize>> = [0.0, 10.0, 11.0, 12.0, 17.0, 18.0, 25.0, 26.0, 40.0].iter().map(|f| shown_at(&done, "sign", *f)).collect();
    assert_eq!(at, [Some(0), Some(0), Some(0), Some(1), Some(3), Some(4), Some(8), None, None]);

    // an old-style typewriter track goes, so its prefixes do not fight the reveal keys
    let mut old = s.clone();
    old_typewriter(&mut old, "sign", "Open late", 2);
    old.tracks.push(Track { target: "sign".into(), prop: "opacity".into(), keys: vec![Key { frame: 0, value: json!(1), ease: Ease::Linear }] });
    let c = run(&old, json!([{ "preset": "typewriter", "target": "sign", "start": 0, "end": 18 }]));
    assert_eq!(keys(&c, "sign", "text"), &[] as &[KeyInput], "the old text track is emptied");
    assert_eq!(keys(&c, "sign", "reveal").iter().map(|k| (k.frame, num(k))).collect::<Vec<_>>(), [(0, 0.0), (18, 9.0)]);
    let done = applied(&old, &c);
    assert!(done.track("sign", "text").is_none() && done.track("sign", "opacity").is_some(), "{:?}", done.tracks);
    assert_eq!(base_text(&done, "sign"), "Open late");
    assert_eq!(shown_at(&done, "sign", 9.0), Some(4), "mid-span: ⌊9 × 9/18⌋");
    assert_eq!(shown_at(&done, "sign", 18.0), None);

    // an old track that typed other words leaves those words on the node
    let mut other = s.clone();
    old_typewriter(&mut other, "sign", "Closed", 3);
    let c = run(&other, json!([{ "preset": "typewriter", "target": "sign", "start": 0, "end": 12 }]));
    let done = applied(&other, &c);
    assert_eq!(base_text(&done, "sign"), "Closed");
    assert!(done.track("sign", "text").is_none());
    assert_eq!(c.summary, ["typewriter sign: reveal 0→6 over 0–12"]);
}

#[test]
fn typewriter_text_becomes_the_nodes_text() {
    let s = shot();
    // new words: the node's text is set in the same batch, before the keys
    let c = run(&s, json!([{ "preset": "typewriter", "target": "title", "text": "Hi there", "start": 4, "end": 12 }]));
    assert!(matches!(&c.ops[0], EditOp::Update { target: Some(t), set, .. } if t == "title" && set["text"] == json!("Hi there")), "{:?}", c.ops);
    assert!(!has_keys(&c, "title", "text"));
    let done = applied(&s, &c);
    assert_eq!(base_text(&done, "title"), "Hi there");
    assert_eq!(shown_at(&done, "title", 8.0), Some(4));
    assert_eq!(c.summary, ["typewriter title: reveal 0→8 over 4–12"]);

    // a text track that is not a typewriter's keeps deciding what shows: the new words are keyed there
    let mut keyed = s.clone();
    keyed.tracks.push(Track {
        target: "title".into(),
        prop: "text".into(),
        keys: vec![Key { frame: 0, value: json!("Hello"), ease: Ease::Hold }, Key { frame: 30, value: json!("Bye"), ease: Ease::Hold }],
    });
    let c = run(&keyed, json!([{ "preset": "typewriter", "target": "title", "text": "See you", "start": 40, "end": 50 }]));
    let t = keys(&c, "title", "text");
    assert_eq!(t.iter().map(|k| (k.frame, k.value.clone())).collect::<Vec<_>>(), [(0, json!("Hello")), (30, json!("Bye")), (40, json!("See you"))]);
    assert!(!c.ops.iter().any(|op| matches!(op, EditOp::Update { .. })));
    assert_eq!(c.summary, ["typewriter title: reveal 0→7 over 40–50"]);
    // without text it types what that track shows at the start
    let c = run(&keyed, json!([{ "preset": "typewriter", "target": "title", "start": 30, "end": 36 }]));
    assert_eq!(c.summary, ["typewriter title: reveal 0→3 over 30–36"]);
    assert!(!has_keys(&c, "title", "text"));

    let e = compile(&s, &[json!({ "preset": "typewriter", "target": "title", "text": " \n " })]).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("items[0].text"));
    let e = compile(&s, &[json!({ "preset": "typewriter", "target": "hana" })]).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("items[0].target"));
}

#[test]
fn errors_are_located() {
    let s = shot();
    let cases = [
        (json!({ "preset": "move", "target": "hanna", "to": [1, 2] }), "items[0].target"),
        (json!({ "preset": "wobble", "target": "hana" }), "items[0].preset"),
        (json!({ "preset": "move", "target": "hana" }), "items[0].to"),
        (json!({ "preset": "fade_in", "target": "title", "start": 20, "end": 10 }), "items[0].end"),
        (json!({ "preset": "fade_in", "target": "title", "start": 500 }), "items[0].start"),
        (json!({ "preset": "blink", "target": "hana" }), "items[0].target"),
        (json!({ "preset": "lipsync", "target": "mouth", "text": "hi", "shapes": ["closed", "opn"] }), "items[0].shapes[1]"),
        (json!({ "preset": "spin", "target": "wheel", "turns": 0 }), "items[0].turns"),
        (json!({ "preset": "fade_in", "target": "title", "strat": 0 }), "items[0].strat"),
    ];
    for (item, at) in cases {
        let e = compile(&s, std::slice::from_ref(&item)).unwrap_err();
        assert_eq!(e.at.as_deref(), Some(at), "{item}: {}", e.to_line());
    }
    // the second item is reported with its index
    let e = compile(&s, &[json!({ "preset": "fade_in", "target": "title" }), json!({ "preset": "fade_out", "target": "title", "end": -3 })]).unwrap_err();
    assert_eq!(e.at.as_deref(), Some("items[1].end"));
    let hint = compile(&s, &[json!({ "preset": "move", "target": "hanna", "to": [1, 2] })]).unwrap_err().hint.unwrap_or_default();
    assert!(hint.contains("hana"), "{hint}");
    // stills cannot be animated (the hint gives the scene update that makes a
    // shot); past-the-end frames are clamped with a warning that says how to lengthen
    let still = Scene::new("sheet", "Sheet", SceneKind::Still, 800, 600, 24);
    let e = compile(&still, &[json!({ "preset": "fade_in", "target": "x" })]).unwrap_err();
    let hint = e.hint.unwrap_or_default();
    assert!(hint.contains("scene {\"action\":\"update\",\"id\":\"sheet\",\"duration\":72}"), "{hint}");
    let c = run(&s, json!([{ "preset": "spin", "target": "wheel", "start": 100, "end": 500 }]));
    assert_eq!(keys(&c, "wheel", "rotate")[1].frame, 119);
    assert_eq!(c.warnings.len(), 1, "{:?}", c.warnings);
    assert!(c.warnings[0].contains("clamped to 119") && c.warnings[0].contains("\"id\":\"shot-01\",\"duration\":501"), "{:?}", c.warnings);
}

/// A rope path and its two ends: a kite flying right (its box centre goes
/// from (120, 60) at frame 0 to (520, 60) at frame 24) and a hand at (300, 600).
fn tether_scene() -> Scene {
    let mut s = shot();
    add(&mut s, None, json!({"id": "rope", "name": "rope", "type": "path", "d": "M0 0 L1 0", "stroke": "#333"}));
    add(&mut s, None, json!({"id": "kite", "name": "kite", "type": "rect", "w": 40, "h": 20, "x": 100, "y": 50}));
    add(&mut s, None, json!({"id": "hand", "name": "hand", "type": "ellipse", "rx": 5, "ry": 5, "x": 300, "y": 600}));
    let track = json!({"target": "kite", "prop": "x", "keys": [{"frame": 0, "value": 100}, {"frame": 24, "value": 500}]});
    s.tracks.push(serde_json::from_value(track).expect("track json"));
    s
}

/// The numbers of path data (`M300 600 Q…` or `M 300 600 Q …`).
fn path_nums(v: &Value) -> Vec<f64> {
    v.as_str().expect("path data").split(|c: char| c == ' ' || c.is_ascii_alphabetic()).filter(|t| !t.is_empty()).map(|t| t.parse().expect("number")).collect()
}

#[test]
fn tether_spans_two_moving_ends() {
    let s = tether_scene();
    let c = run(&s, json!([{ "preset": "tether", "target": "rope", "from": "hand", "to": "kite", "start": 0, "end": 24 }]));
    let ks = keys(&c, "rope", "d");
    assert_eq!(ks.len(), 2, "a steady pull needs only its two ends: {ks:?}");
    assert_eq!((ks[0].frame, ks[1].frame), (0, 24));
    assert_eq!(ks[0].value, json!("M300 600 Q210 330 120 60"));
    assert_eq!(ks[1].value, json!("M300 600 Q410 330 520 60"));
    assert_eq!(c.summary, ["tether rope: d 0–24, 2 keys"]);
    assert_eq!(c.spans, [(0, 24)]);
    assert!(c.hints.iter().any(|h| h.contains("run tether again")), "{:?}", c.hints);
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);

    // sag drops the middle by that many px; {node, at} is a point in the node; [x, y] is fixed
    let c = run(&s, json!([{ "preset": "tether", "target": "rope", "from": [0, 0], "to": {"node": "kite", "at": [0, 0]}, "sag": 30, "start": 0, "end": 0 }]));
    let d = path_nums(&keys(&c, "rope", "d")[0].value);
    assert_eq!(d, [0.0, 0.0, 50.0, 85.0, 100.0, 50.0]);
    let mid = 0.25 * d[1] + 0.5 * d[3] + 0.25 * d[5];
    assert_eq!(mid, 25.0 + 30.0, "the curve's middle hangs sag px below the chord");

    // a rope inside a moved, turned group is written in the group's own space
    let mut g = tether_scene();
    add(&mut g, None, json!({"id": "rig", "name": "rig", "type": "group", "x": 10, "y": 20, "rotate": 90, "pivot": [0, 0]}));
    add(&mut g, Some("rig"), json!({"id": "line", "name": "line", "type": "path", "d": "M0 0 L1 0", "stroke": "#333"}));
    let c = run(&g, json!([{ "preset": "tether", "target": "line", "from": "hand", "to": "kite", "start": 0, "end": 0 }]));
    assert_eq!(keys(&c, "line", "d")[0].value, json!("M580 -290 Q310 -200 40 -110"));

    // an eased end needs in-between keys; once the kite stops, two keys hold it
    let mut eased = tether_scene();
    eased.tracks[0].keys[0].ease = Ease::EaseInOut;
    let c = run(&eased, json!([{ "preset": "tether", "target": "rope", "from": "hand", "to": "kite" }]));
    let ks = keys(&c, "rope", "d");
    assert!((3..=26).contains(&ks.len()), "{}", ks.len());
    assert_eq!((ks[0].frame, ks.last().unwrap().frame), (0, 119), "the default span is the rest of the shot");
    assert!(ks.iter().all(|k| k.frame <= 24 || k.frame == 119), "{ks:?}");
}

#[test]
fn tether_errors_and_warnings() {
    let s = tether_scene();
    let cases = [
        (json!({ "preset": "tether", "target": "kite", "from": "hand", "to": "kite" }), "items[0].target"),
        (json!({ "preset": "tether", "target": "rope", "to": "kite" }), "items[0].from"),
        (json!({ "preset": "tether", "target": "rope", "from": 5, "to": "kite" }), "items[0].from"),
        (json!({ "preset": "tether", "target": "rope", "from": {"node": "hnad"}, "to": "kite" }), "items[0].from.node"),
        (json!({ "preset": "tether", "target": "rope", "from": {"nod": "hand"}, "to": "kite" }), "items[0].from.nod"),
        (json!({ "preset": "tether", "target": "rope", "from": {"node": "hand", "at": [1]}, "to": "kite" }), "items[0].from.at"),
        (json!({ "preset": "tether", "target": "rope", "from": {"node": 5}, "to": "kite" }), "items[0].from.node"),
        (json!({ "preset": "tether", "target": "rope", "from": "hand", "to": "rope" }), "items[0].to"),
        (json!({ "preset": "tether", "target": "rope", "from": "hand", "to": "kite", "step": 0 }), "items[0].step"),
        (json!({ "preset": "tether", "target": "rope", "from": "hand", "to": "kite", "step": 1.5 }), "items[0].step"),
        (json!({ "preset": "tether", "target": "rope", "from": "hand", "to": "kite", "sag": "10px" }), "items[0].sag"),
    ];
    for (item, at) in cases {
        let e = compile(&s, std::slice::from_ref(&item)).unwrap_err();
        assert_eq!(e.at.as_deref(), Some(at), "{item}: {}", e.to_line());
        assert!(e.hint.as_deref().is_some_and(|h| !h.is_empty()), "{item}: every error says how to fix it: {}", e.to_line());
    }
    let e = compile(&s, &[json!({ "preset": "tether", "target": "kite", "from": "hand", "to": "kite" })]).unwrap_err();
    assert!(e.hint.unwrap_or_default().contains("\"type\":\"path\""));

    // a filled, unstroked path and an end in a parallax layer are reported
    let mut w = tether_scene();
    add(&mut w, None, json!({"id": "far", "name": "far", "type": "ellipse", "rx": 5, "ry": 5, "parallax": 0.5}));
    add(&mut w, None, json!({"id": "blob", "name": "blob", "type": "path", "d": "M0 0 L1 0", "fill": "#f00"}));
    let c = run(&w, json!([{ "preset": "tether", "target": "blob", "from": "far", "to": "hand", "end": 10, "step": 5 }]));
    let all = c.warnings.join("\n");
    assert!(all.contains("parallax 0.5") && all.contains("has a fill") && all.contains("no stroke"), "{all}");
    assert_eq!(keys(&c, "blob", "d").len(), 2, "still ends need two keys");

    // frames where the path is scaled to 0 get no key (and its default pivot is warned about)
    let mut z = tether_scene();
    let track = json!({"target": "rope", "prop": "scale", "keys": [{"frame": 0, "value": 0}, {"frame": 5, "value": 0}, {"frame": 10, "value": 1}]});
    z.tracks.push(serde_json::from_value(track).expect("track json"));
    let c = run(&z, json!([{ "preset": "tether", "target": "rope", "from": "hand", "to": "kite", "end": 10, "step": 5 }]));
    let all = c.warnings.join("\n");
    assert!(all.contains("rope is scaled to 0 at frames 0, 5; no tether keys there") && all.contains("default pivot"), "{all}");
    let ks = keys(&c, "rope", "d");
    assert_eq!((ks.len(), ks[0].frame), (1, 10), "{ks:?}");
}
