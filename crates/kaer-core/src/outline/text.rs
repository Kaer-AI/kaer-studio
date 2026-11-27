//! The outline writer behind [`super::outline`]: node lines, and the layout
//! that keeps a read inside its budget (paging, group summaries, the last line
//! that says what was left out).

use super::{count_text, OutlineOptions, OutlineView, GROUP_MAX, KEYS_MAX};
use crate::geom::fmt_num;
use crate::model::{Key, Node, NodeId, NodeKind, Paint, Scene, SceneKind, ShotStatus, Track, CAMERA_TARGET};
use crate::props::NODE_PROPS;
use crate::resolve;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write;

/// Longest text / path preview, in characters.
const PREVIEW: usize = 40;
const DEFAULT_FONT: &str = "Inter, Helvetica, Arial, sans-serif";
/// Child types named in a summary line before "+N other".
const TYPES_SHOWN: usize = 4;
/// Budget bytes kept for a cut read's last lines (the "… N more" and
/// "not shown" lines), which are written after the nodes.
const TAIL: usize = 640;

/// See [`super::outline_view`].
pub(crate) fn view(scene: &Scene, opts: &OutlineOptions, bounds: Option<&HashMap<NodeId, [f64; 4]>>) -> OutlineView {
    let mut out = String::with_capacity(80 * (scene.nodes.len().min(400) + 3));
    if opts.short_header {
        let _ = writeln!(out, "scene {} rev {}", scene.id, scene.rev);
    } else {
        header(scene, &mut out);
    }
    let w = Writer { scene, opts, bounds, tracks: tracks_by_target(scene) };
    let asked: Vec<&str> = opts.root.iter().chain(opts.targets.iter()).map(String::as_str).collect();
    let budget = opts.budget.map_or(usize::MAX, |b| b.saturating_sub(TAIL));
    let mut lay = Layout { budget, used: out.len(), expanded: HashSet::new(), shown: Vec::new() };
    if asked.is_empty() {
        let mut camera = String::new();
        w.camera(&mut camera);
        lay.used += camera.len();
        let page = w.page(&mut lay, None, &scene.roots, 0);
        w.expand(&mut lay, page.items.iter().map(|id| (id.clone(), 0)).collect());
        for id in &page.items {
            w.render(&lay, &mut out, id, 0);
        }
        out.push_str(&page.more);
        out.push_str(&camera);
        let scope = w.in_scope(&scene.roots, 0);
        lay.shown = w.shown_ids(&lay, &page.items, 0);
        return w.finish(out, lay, scope);
    }
    // targets: nodes (resolved) or the camera; a lone node pages its children
    let mut roots: Vec<Option<NodeId>> = Vec::new();
    for t in &asked {
        if t.trim() == CAMERA_TARGET {
            roots.push(None);
            continue;
        }
        match resolve::resolve(scene, t) {
            Ok(id) => roots.push(Some(id)),
            Err(_) => {
                let _ = writeln!(out, "(no node \"{}\")", esc(t));
            }
        }
    }
    let ids: Vec<NodeId> = roots.iter().flatten().cloned().collect();
    let mut camera = String::new();
    if roots.contains(&None) {
        w.camera_block(&mut camera);
    }
    lay.used += camera.len();
    for id in &ids {
        lay.used += w.line(id, 0).len();
    }
    let paged = match (roots.as_slice(), w.deeper(0)) {
        ([Some(id)], true) => scene.nodes.get(id).map(|n| (id.clone(), w.page(&mut lay, Some(n), &n.children, 1))),
        _ => None,
    };
    match &paged {
        Some((_, page)) => w.expand(&mut lay, page.items.iter().map(|id| (id.clone(), 1)).collect()),
        None => {
            for id in &ids {
                lay.used += w.summary_cost(id, 0);
            }
            w.expand(&mut lay, ids.iter().map(|id| (id.clone(), 0)).collect());
        }
    }
    for r in &roots {
        match (r, &paged) {
            (None, _) => out.push_str(&camera),
            (Some(id), Some((p, page))) if p == id => {
                out.push_str(&w.line(id, 0));
                lay.shown.push(id.clone());
                for c in &page.items {
                    w.render(&lay, &mut out, c, 1);
                }
                out.push_str(&page.more);
                let rest = w.shown_ids(&lay, &page.items, 1);
                lay.shown.extend(rest);
            }
            (Some(id), _) => {
                w.render(&lay, &mut out, id, 0);
                let rest = w.shown_ids(&lay, std::slice::from_ref(id), 0);
                lay.shown.extend(rest);
            }
        }
    }
    let scope = w.in_scope(&ids, 0);
    w.finish(out, lay, scope)
}

/// Budget bookkeeping while laying out a read.
struct Layout {
    budget: usize,
    /// Bytes the text will have (lines and summary lines chosen so far).
    used: usize,
    /// Groups whose children are listed (the rest show a summary line).
    expanded: HashSet<NodeId>,
    shown: Vec<NodeId>,
}

/// The listed part of a paged list and the "… N more" line for the rest.
struct Page {
    items: Vec<NodeId>,
    more: String,
}

struct Writer<'a> {
    scene: &'a Scene,
    opts: &'a OutlineOptions,
    bounds: Option<&'a HashMap<NodeId, [f64; 4]>>,
    tracks: HashMap<&'a str, Vec<&'a Track>>,
}

/// Tracks per target, ordered by the props table (x before rotate…), then by name.
fn tracks_by_target(scene: &Scene) -> HashMap<&str, Vec<&Track>> {
    let mut map: HashMap<&str, Vec<&Track>> = HashMap::new();
    for t in &scene.tracks {
        if !t.keys.is_empty() {
            map.entry(t.target.as_str()).or_default().push(t);
        }
    }
    for list in map.values_mut() {
        list.sort_by(|a, b| prop_rank(&a.prop).cmp(&prop_rank(&b.prop)).then_with(|| a.prop.cmp(&b.prop)));
    }
    map
}

fn prop_rank(prop: &str) -> usize {
    let p = prop.trim_start_matches("camera.");
    match p {
        "zoom" => 2,
        _ => NODE_PROPS.iter().position(|s| s.name == p).unwrap_or(NODE_PROPS.len()),
    }
}

fn header(scene: &Scene, out: &mut String) {
    let kind = match scene.kind {
        SceneKind::Still => "still",
        SceneKind::Shot => "shot",
    };
    let _ = write!(out, "scene {} \"{}\" {kind} {}×{}", scene.id, esc(&scene.name), scene.width, scene.height);
    if scene.kind == SceneKind::Shot {
        let _ = write!(out, " @{}fps {}f ({:.1}s)", scene.fps, scene.duration, scene.seconds());
    }
    let _ = write!(out, " rev {} bg {}", scene.rev, scene.background.as_deref().unwrap_or("none"));
    let cam = &scene.camera;
    if scene.kind == SceneKind::Shot || !cam.is_identity_for(scene.width, scene.height) {
        let _ = write!(out, " cam {},{} ×{}", fmt_num(cam.x), fmt_num(cam.y), fmt_num(cam.zoom));
        if cam.rotate != 0.0 {
            let _ = write!(out, " rot {}", fmt_num(cam.rotate));
        }
    }
    out.push('\n');
    shot_line(scene, out);
}

fn shot_line(scene: &Scene, out: &mut String) {
    let s = &scene.shot;
    let mut parts = Vec::new();
    for (k, v) in [("number", &s.number), ("action", &s.action), ("dialogue", &s.dialogue), ("camera", &s.camera), ("notes", &s.notes)] {
        if !v.is_empty() {
            parts.push(format!("{k}={}", text_value(v)));
        }
    }
    if s.status != ShotStatus::Todo {
        let st = match s.status {
            ShotStatus::Todo => "todo",
            ShotStatus::Wip => "wip",
            ShotStatus::Review => "review",
            ShotStatus::Done => "done",
        };
        parts.push(format!("status={st}"));
    }
    if !parts.is_empty() {
        let _ = writeln!(out, "shot {}", parts.join(" "));
    }
}

impl Writer<'_> {
    /// Nodes at `depth` list their children (within `depth`).
    fn deeper(&self, depth: usize) -> bool {
        self.opts.depth.is_none_or(|d| depth < d)
    }

    /// With a budget, groups this big are summarised.
    fn group_max(&self) -> usize {
        if self.opts.budget.is_some() {
            GROUP_MAX
        } else {
            usize::MAX
        }
    }

    /// One node's line, plus its key lines with `keys`.
    fn line(&self, id: &str, depth: usize) -> String {
        let mut out = String::new();
        let Some(n) = self.scene.nodes.get(id) else { return out };
        let indent = "  ".repeat(depth);
        let _ = write!(out, "{indent}- {}", n.id);
        // the name shows when it differs from the id; `full` shows it always
        if n.name != n.id || self.opts.full {
            let _ = write!(out, " \"{}\"", esc(&n.name));
        }
        let _ = write!(out, " ({})", n.type_name());
        let mut parts = Vec::new();
        if self.opts.full {
            full_props(n, &mut parts);
        } else {
            key_props(self.scene, n, &mut parts);
            if !n.visible {
                parts.push("hidden".into());
            }
            if n.locked {
                parts.push("locked".into());
            }
        }
        if !self.deeper(depth) && !n.children.is_empty() {
            parts.push(format!("children={}", n.children.len()));
        }
        for p in &parts {
            out.push(' ');
            out.push_str(p);
        }
        if let Some(b) = self.bounds.and_then(|m| m.get(id)) {
            let _ = write!(out, " [{},{} {}×{}]", px(b[0]), px(b[1]), px(b[2]), px(b[3]));
        }
        let tracks = self.tracks.get(id).map(Vec::as_slice).unwrap_or(&[]);
        if !tracks.is_empty() && !self.opts.keys {
            let _ = write!(out, " anim: {}", summary(tracks));
        }
        out.push('\n');
        if self.opts.keys {
            for t in tracks {
                let _ = writeln!(out, "{indent}    {}: {}", t.prop, key_list(&t.keys));
            }
        }
        out
    }

    /// The first part of a paged list (the top-level nodes, or the children of
    /// `parent`) that fits the budget, from `offset` up to `limit`. `depth` is
    /// the listed nodes' depth.
    fn page(&self, lay: &mut Layout, parent: Option<&Node>, list: &[NodeId], depth: usize) -> Page {
        let start = self.opts.offset.min(list.len());
        let big = parent.is_some() && list.len() > self.group_max();
        let limit = self.opts.limit.or(big.then_some(GROUP_MAX)).unwrap_or(usize::MAX);
        let end = start.saturating_add(limit).min(list.len());
        let mut items = Vec::new();
        for id in &list[start..end] {
            let cost = self.line(id, depth).len() + self.summary_cost(id, depth);
            if !items.is_empty() && lay.used + cost > lay.budget {
                break;
            }
            lay.used += cost;
            items.push(id.clone());
        }
        let stop = start + items.len();
        let what = match parent {
            Some(p) => format!("children of {}", p.id),
            None => "top-level nodes".to_string(),
        };
        let target = parent.map(|p| (p.id.as_str(), depth.saturating_sub(1)));
        let page_size = self.opts.limit.unwrap_or(GROUP_MAX);
        let indent = "  ".repeat(depth);
        let mut more = String::new();
        if stop < list.len() {
            let listed = if stop > start { format!(" (listed {}–{} of {})", count_text(start + 1), count_text(stop), count_text(list.len())) } else { String::new() };
            let _ = writeln!(
                more,
                "{indent}… {} more {what}{listed}: {} — {}",
                count_text(list.len() - stop),
                self.digest(&list[stop..]),
                self.call(target, stop, Some(page_size))
            );
        } else if self.opts.offset > 0 {
            if stop > start {
                let _ = writeln!(
                    more,
                    "{indent}… listed {}–{} of {} {what}; earlier: {}",
                    count_text(start + 1),
                    count_text(stop),
                    count_text(list.len()),
                    self.call(target, start.saturating_sub(page_size), Some(page_size))
                );
            } else {
                let _ = writeln!(more, "{indent}… offset {} is past the end: {} {what}", self.opts.offset, count_text(list.len()));
            }
        }
        Page { items, more }
    }

    /// Bytes of the summary line a group shows while its children are not listed.
    fn summary_cost(&self, id: &str, depth: usize) -> usize {
        match self.scene.nodes.get(id) {
            Some(n) if !n.children.is_empty() && self.deeper(depth) => self.summary_line(n, depth).len(),
            _ => 0,
        }
    }

    /// Breadth first from `start`: list a group's children when there are at
    /// most [`GROUP_MAX`] (with a budget) and all of their lines fit.
    fn expand(&self, lay: &mut Layout, start: Vec<(NodeId, usize)>) {
        let mut queue: VecDeque<(NodeId, usize)> = start.into();
        while let Some((id, depth)) = queue.pop_front() {
            let Some(n) = self.scene.nodes.get(&id) else { continue };
            if n.children.is_empty() || !self.deeper(depth) || n.children.len() > self.group_max() {
                continue;
            }
            let own = self.summary_line(n, depth).len();
            let cost: usize = n.children.iter().map(|c| self.line(c, depth + 1).len() + self.summary_cost(c, depth + 1)).sum();
            let used = lay.used.saturating_sub(own) + cost;
            if used > lay.budget {
                continue;
            }
            lay.used = used;
            lay.expanded.insert(id.clone());
            queue.extend(n.children.iter().map(|c| (c.clone(), depth + 1)));
        }
    }

    /// A node, then its children (listed or summarised).
    fn render(&self, lay: &Layout, out: &mut String, id: &str, depth: usize) {
        let Some(n) = self.scene.nodes.get(id) else { return };
        out.push_str(&self.line(id, depth));
        if n.children.is_empty() || !self.deeper(depth) {
            return;
        }
        if lay.expanded.contains(id) {
            for c in &n.children {
                self.render(lay, out, c, depth + 1);
            }
        } else {
            out.push_str(&self.summary_line(n, depth));
        }
    }

    /// Ids [`Writer::render`] shows for `ids` at `depth`, in order.
    fn shown_ids(&self, lay: &Layout, ids: &[NodeId], depth: usize) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack: Vec<(&NodeId, usize)> = ids.iter().rev().map(|id| (id, depth)).collect();
        while let Some((id, d)) = stack.pop() {
            let Some(n) = self.scene.nodes.get(id) else { continue };
            out.push(id.clone());
            if self.deeper(d) && lay.expanded.contains(id) {
                stack.extend(n.children.iter().rev().map(|c| (c, d + 1)));
            }
        }
        out
    }

    /// Nodes under `ids` (inclusive) within `depth`.
    fn in_scope(&self, ids: &[NodeId], depth: usize) -> usize {
        let mut n = 0;
        let mut stack: Vec<(&NodeId, usize)> = ids.iter().map(|id| (id, depth)).collect();
        while let Some((id, d)) = stack.pop() {
            let Some(node) = self.scene.nodes.get(id) else { continue };
            n += 1;
            if self.deeper(d) {
                stack.extend(node.children.iter().map(|c| (c, d + 1)));
            }
        }
        n
    }

    /// The outline with its last line: what was left out and how to get it.
    fn finish(&self, mut out: String, mut lay: Layout, scope: usize) -> OutlineView {
        let omitted = scope.saturating_sub(lay.shown.len());
        if omitted > 0 {
            let _ = writeln!(out, "not shown: {} of {} nodes — each … line names the read that lists them", count_text(omitted), count_text(scope));
        }
        OutlineView { text: out, shown: std::mem::take(&mut lay.shown), omitted }
    }

    /// `  … 1,200 children: 1,200 path, 1,200 animated; streak-1 … streak-1200 — read {…}`.
    fn summary_line(&self, g: &Node, depth: usize) -> String {
        let indent = "  ".repeat(depth + 1);
        let n = g.children.len();
        let limit = (n > GROUP_MAX || self.opts.limit.is_some()).then(|| self.opts.limit.unwrap_or(GROUP_MAX));
        let word = if n == 1 { "child" } else { "children" };
        format!("{indent}… {} {word}: {} — {}\n", count_text(n), self.digest(&g.children), self.call(Some((&g.id, depth)), 0, limit))
    }

    /// `290 path, 10 group, 300 animated; first … last`.
    fn digest(&self, ids: &[NodeId]) -> String {
        let mut types: Vec<(&str, usize)> = Vec::new();
        let mut animated = 0;
        for id in ids {
            let Some(n) = self.scene.nodes.get(id) else { continue };
            match types.iter_mut().find(|(t, _)| *t == n.type_name()) {
                Some((_, k)) => *k += 1,
                None => types.push((n.type_name(), 1)),
            }
            if self.tracks.contains_key(id.as_str()) {
                animated += 1;
            }
        }
        types.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let mut parts: Vec<String> = types.iter().take(TYPES_SHOWN).map(|(t, k)| format!("{} {t}", count_text(*k))).collect();
        if types.len() > TYPES_SHOWN {
            parts.push(format!("+{} other", count_text(types[TYPES_SHOWN..].iter().map(|t| t.1).sum())));
        }
        if animated > 0 {
            parts.push(format!("{} animated", count_text(animated)));
        }
        let span = match ids {
            [] => String::new(),
            [one] => one.clone(),
            [first, .., last] => format!("{first} … {last}"),
        };
        format!("{}; {span}", parts.join(", "))
    }

    /// `read {"scene":"s","target":"rain","offset":40,"limit":40}` with the
    /// call's extra args. `target` is a node and its depth in this outline;
    /// `depth` carries over as the levels still to show below it.
    fn call(&self, target: Option<(&str, usize)>, offset: usize, limit: Option<usize>) -> String {
        let mut members = vec![format!("\"scene\":{}", quoted(&self.scene.id))];
        if let Some((t, _)) = target {
            members.push(format!("\"target\":{}", quoted(t)));
        }
        if offset > 0 {
            members.push(format!("\"offset\":{offset}"));
        }
        if let Some(l) = limit {
            members.push(format!("\"limit\":{l}"));
        }
        if let Some(d) = self.opts.depth {
            // read's depth: levels below the target, or below the scene (top level = 1)
            let levels = match target {
                Some((_, at)) => d.saturating_sub(at),
                None => d + 1,
            };
            members.push(format!("\"depth\":{levels}"));
        }
        let extra = self.opts.call_args.trim().trim_matches(',');
        if !extra.is_empty() {
            members.push(extra.to_string());
        }
        format!("read {{{}}}", members.join(","))
    }

    /// The camera at this frame: `camera x=960 y=540 zoom=1 rotate=0`, its
    /// animated props, and with `keys` one line per track.
    fn camera_block(&self, out: &mut String) {
        let c = &self.scene.camera;
        let _ = write!(out, "camera x={} y={} zoom={} rotate={}", fmt_num(c.x), fmt_num(c.y), fmt_num(c.zoom), fmt_num(c.rotate));
        let tracks = self.tracks.get(CAMERA_TARGET).map(Vec::as_slice).unwrap_or(&[]);
        if !tracks.is_empty() && !self.opts.keys {
            let _ = write!(out, " anim: {}", summary(tracks));
        }
        out.push('\n');
        if self.opts.keys {
            self.camera(out);
        }
    }

    fn camera(&self, out: &mut String) {
        let Some(tracks) = self.tracks.get(CAMERA_TARGET) else { return };
        if self.opts.keys {
            for t in tracks {
                let _ = writeln!(out, "camera {}: {}", t.prop.trim_start_matches("camera."), key_list(&t.keys));
            }
        } else {
            let _ = writeln!(out, "camera anim: {}", summary(tracks));
        }
    }
}

/// `"id"` as a JSON string.
fn quoted(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""))
}

/// `x(3) rotate(2)`.
fn summary(tracks: &[&Track]) -> String {
    tracks.iter().map(|t| format!("{}({})", t.prop.trim_start_matches("camera."), t.keys.len())).collect::<Vec<_>>().join(" ")
}

/// `0=200 ease-out, 24=900` (the first [`KEYS_MAX`], then `+N more (frames a–b)`).
fn key_list(keys: &[Key]) -> String {
    let mut text = keys
        .iter()
        .take(KEYS_MAX)
        .map(|k| {
            let mut s = format!("{}={}", k.frame, value_text(&k.value));
            if !k.ease.is_linear() {
                s.push(' ');
                s.push_str(&k.ease.name());
            }
            s
        })
        .collect::<Vec<_>>()
        .join(", ");
    if let (Some(first), Some(last)) = (keys.get(KEYS_MAX), keys.last()) {
        let _ = write!(text, ", +{} more (frames {}–{})", count_text(keys.len() - KEYS_MAX), first.frame, last.frame);
    }
    text
}

/// Bounds numbers: one decimal at most.
fn px(v: f64) -> String {
    fmt_num((v * 10.0).round() / 10.0)
}

/// Escape quotes, backslashes and newlines for a quoted string.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out
}

/// First `n` characters with an ellipsis when cut.
fn preview(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

/// Bare when simple, quoted otherwise.
fn text_value(s: &str) -> String {
    let simple = !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '#' | '-' | '_' | '.' | '(' | ')' | '%'));
    if simple {
        s.to_string()
    } else {
        format!("\"{}\"", esc(s))
    }
}

/// Compact value text for keys and full props.
fn value_text(v: &Value) -> String {
    match v {
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), fmt_num),
        Value::String(s) => text_value(&preview(s, PREVIEW)),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".into(),
        Value::Array(a) if a.iter().all(Value::is_number) => a.iter().map(value_text).collect::<Vec<_>>().join(","),
        other => preview(&other.to_string(), PREVIEW),
    }
}

fn paint_text(p: &Paint) -> String {
    match p {
        Paint::Color(c) => text_value(c),
        Paint::Gradient(g) => match g.kind {
            crate::model::GradientKind::Linear => "linear-gradient".into(),
            crate::model::GradientKind::Radial => "radial-gradient".into(),
        },
    }
}

fn num(parts: &mut Vec<String>, k: &str, v: f64) {
    parts.push(format!("{k}={}", fmt_num(v)));
}

/// The compact per-type props (see [`super::outline`]).
fn key_props(scene: &Scene, n: &Node, parts: &mut Vec<String>) {
    if n.x != 0.0 {
        num(parts, "x", n.x);
    }
    if n.y != 0.0 {
        num(parts, "y", n.y);
    }
    kind_props(scene, n, parts);
    if n.rotate != 0.0 {
        num(parts, "rotate", n.rotate);
    }
    if n.scale_x != 1.0 || n.scale_y != 1.0 {
        if n.scale_x == n.scale_y {
            num(parts, "scale", n.scale_x);
        } else {
            parts.push(format!("scale={},{}", fmt_num(n.scale_x), fmt_num(n.scale_y)));
        }
    }
    if let Some([px, py]) = n.pivot {
        parts.push(format!("pivot={},{}", fmt_num(px), fmt_num(py)));
    }
    if n.opacity != 1.0 {
        num(parts, "opacity", n.opacity);
    }
    if !n.blend.is_normal() {
        parts.push(format!("blend={}", n.blend.css()));
    }
    if n.kind.is_shape() {
        parts.push(format!("fill={}", n.fill.as_ref().map_or_else(|| "none".to_string(), paint_text)));
        if let Some(s) = &n.stroke {
            parts.push(format!("stroke={}/{}", paint_text(&s.color), fmt_num(s.width)));
        }
    }
    if n.blur != 0.0 {
        num(parts, "blur", n.blur);
    }
    if n.shadow.is_some() {
        parts.push("shadow".into());
    }
    if let Some(p) = n.parallax {
        num(parts, "parallax", p);
    }
}

fn kind_props(scene: &Scene, n: &Node, parts: &mut Vec<String>) {
    match &n.kind {
        NodeKind::Group { mask, switch } => {
            if let Some(s) = switch {
                let names: Vec<&str> = n.children.iter().filter_map(|c| scene.nodes.get(c)).map(|c| c.name.as_str()).collect();
                parts.push(format!("switch={} of {}", text_value(s), names.join("|")));
            }
            if *mask {
                parts.push("mask".into());
            }
        }
        NodeKind::Rect { w, h, r } => {
            num(parts, "w", *w);
            num(parts, "h", *h);
            if *r != 0.0 {
                num(parts, "r", *r);
            }
        }
        NodeKind::Ellipse { rx, ry } => {
            num(parts, "rx", *rx);
            num(parts, "ry", *ry);
        }
        NodeKind::Path { d, fill_rule } => {
            let len = d.chars().count();
            if len > PREVIEW {
                parts.push(format!("d=\"{}\"({len} chars)", esc(&preview(d, PREVIEW))));
            } else {
                parts.push(format!("d=\"{}\"", esc(d)));
            }
            if *fill_rule == crate::model::FillRule::Evenodd {
                parts.push("fill_rule=evenodd".into());
            }
        }
        NodeKind::Text { text, font, size, weight, italic, align, reveal, .. } => {
            parts.push(format!("\"{}\"", esc(&preview(text, PREVIEW))));
            num(parts, "size", *size);
            let family = font.split(',').next().unwrap_or(font).trim().trim_matches(|c| c == '"' || c == '\'');
            parts.push(format!("font={}", text_value(family)));
            if *weight != 400 {
                parts.push(format!("weight={weight}"));
            }
            if *italic {
                parts.push("italic".into());
            }
            match align {
                crate::model::TextAlign::Start => {}
                crate::model::TextAlign::Middle => parts.push("align=middle".into()),
                crate::model::TextAlign::End => parts.push("align=end".into()),
            }
            if let Some(r) = reveal {
                num(parts, "reveal", *r);
            }
        }
        NodeKind::Image { asset, w, h } => {
            parts.push(format!("asset={}", preview(asset, 8)));
            num(parts, "w", *w);
            num(parts, "h", *h);
        }
        NodeKind::Paint { w, h, cels, cel } => {
            parts.push(format!("w={w}"));
            parts.push(format!("h={h}"));
            parts.push(format!("cel={cel}/{}", cels.len()));
        }
    }
}

/// Every non-default prop as `k=v` (stroke/shadow flattened to dotted paths).
fn full_props(n: &Node, parts: &mut Vec<String>) {
    let Ok(Value::Object(obj)) = serde_json::to_value(n) else { return };
    for (k, v) in &obj {
        match k.as_str() {
            "id" | "name" | "type" | "parent" | "children" => {}
            "stroke" | "shadow" => flatten(k, v, parts),
            "cels" => {
                let ids: Vec<&str> = v.as_array().map(|a| a.iter().filter_map(|c| c.get("id").and_then(Value::as_str)).collect()).unwrap_or_default();
                parts.push(format!("cels={}", ids.join(",")));
            }
            "text" => parts.push(format!("text=\"{}\"", esc(v.as_str().unwrap_or_default()))),
            "d" => parts.push(format!("d=\"{}\"", esc(v.as_str().unwrap_or_default()))),
            _ if is_default(k, v) => {}
            _ => parts.push(format!("{k}={}", full_value(v))),
        }
    }
    if n.kind.is_shape() && n.fill.is_none() {
        parts.push("fill=none".into());
    }
}

fn flatten(k: &str, v: &Value, parts: &mut Vec<String>) {
    let Value::Object(m) = v else {
        parts.push(format!("{k}={}", full_value(v)));
        return;
    };
    for (ik, iv) in m {
        let skip = matches!((ik.as_str(), iv.as_str()), ("cap", Some("round")) | ("join", Some("round")));
        if !skip {
            parts.push(format!("{k}.{ik}={}", full_value(iv)));
        }
    }
}

fn is_default(k: &str, v: &Value) -> bool {
    match k {
        "font" => v.as_str() == Some(DEFAULT_FONT),
        "size" => v.as_f64() == Some(48.0),
        "weight" => v.as_u64() == Some(400),
        "align" => v.as_str() == Some("start"),
        "line_height" => v.as_f64() == Some(1.2),
        "fill_rule" => v.as_str() == Some("nonzero"),
        _ => false,
    }
}

/// Full (untruncated) value text.
fn full_value(v: &Value) -> String {
    match v {
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), fmt_num),
        Value::String(s) => text_value(s),
        Value::Array(a) if a.iter().all(Value::is_number) => a.iter().map(full_value).collect::<Vec<_>>().join(","),
        other => other.to_string(),
    }
}
