//! Turn an agent-supplied target into a node id.
//! Accepted forms: an id (`sky`), a name path from the top (`/hana/head/mouth`),
//! or a name that is unique in the scene (`mouth`). Case-insensitive fallback.

use crate::error::{KaerError, Result};
use crate::model::{NodeId, Scene};
use crate::props::suggest;

pub fn resolve(scene: &Scene, target: &str) -> Result<NodeId> {
    let t = target.trim();
    if t.is_empty() {
        return Err(KaerError::invalid("empty target").with_hint("pass a node id, a /name/path or a unique name"));
    }
    if scene.nodes.contains_key(t) {
        return Ok(t.to_string());
    }
    if let Some(path) = t.strip_prefix('/') {
        return resolve_path(scene, path, target);
    }
    // unique name (exact, then case-insensitive)
    let exact: Vec<&NodeId> = scene.nodes.iter().filter(|(_, n)| n.name == t).map(|(id, _)| id).collect();
    if exact.len() == 1 {
        return Ok(exact[0].clone());
    }
    if exact.len() > 1 {
        return Err(ambiguous(scene, t, exact));
    }
    let ci: Vec<&NodeId> = scene
        .nodes
        .iter()
        .filter(|(id, n)| n.name.eq_ignore_ascii_case(t) || id.eq_ignore_ascii_case(t))
        .map(|(id, _)| id)
        .collect();
    if ci.len() == 1 {
        return Ok(ci[0].clone());
    }
    if ci.len() > 1 {
        return Err(ambiguous(scene, t, ci));
    }
    Err(not_found(scene, t))
}

fn resolve_path(scene: &Scene, path: &str, original: &str) -> Result<NodeId> {
    let mut level: &[NodeId] = &scene.roots;
    let mut found: Option<&NodeId> = None;
    for part in path.split('/').filter(|p| !p.is_empty()) {
        let hit = level
            .iter()
            .find(|id| scene.nodes.get(*id).is_some_and(|n| n.name == part || *id == part))
            .or_else(|| level.iter().find(|id| scene.nodes.get(*id).is_some_and(|n| n.name.eq_ignore_ascii_case(part))));
        match hit {
            Some(id) => {
                found = Some(id);
                level = &scene.nodes[id].children;
            }
            None => {
                let names: Vec<&str> = level.iter().filter_map(|id| scene.nodes.get(id)).map(|n| n.name.as_str()).collect();
                let mut e = KaerError::not_found(format!("no \"{part}\" in path \"{original}\""));
                e = match suggest(part, &names) {
                    Some(s) => e.with_hint(format!("did you mean \"{s}\"? here: {}", names.join(", "))),
                    None if names.is_empty() => e.with_hint("that level has no children"),
                    None => e.with_hint(format!("here: {}", names.join(", "))),
                };
                return Err(e);
            }
        }
    }
    found.cloned().ok_or_else(|| KaerError::invalid("path \"/\" is the scene itself, not a node"))
}

fn ambiguous(scene: &Scene, name: &str, ids: Vec<&NodeId>) -> KaerError {
    let opts: Vec<String> = ids.iter().take(8).map(|id| format!("{id} ({})", scene.path_of(id))).collect();
    KaerError::invalid(format!("{} nodes are named \"{name}\"", ids.len())).with_hint(format!("use an id or a /path: {}", opts.join(", ")))
}

fn not_found(scene: &Scene, t: &str) -> KaerError {
    let mut cands: Vec<&str> = scene.nodes.keys().map(|k| k.as_str()).collect();
    cands.extend(scene.nodes.values().map(|n| n.name.as_str()));
    let e = KaerError::not_found(format!("no node \"{t}\" in scene \"{}\"", scene.name));
    match suggest(t, &cands) {
        Some(s) => e.with_hint(format!("did you mean \"{s}\"? (read the scene to list nodes)")),
        None if scene.nodes.is_empty() => e.with_hint("the scene is empty"),
        None => {
            let some: Vec<&str> = scene.nodes.keys().take(12).map(|k| k.as_str()).collect();
            e.with_hint(format!("ids include: {}", some.join(", ")))
        }
    }
}

/// Resolve an optional parent target: `None`, `""`, `"/"` or `"root"` mean the top level.
pub fn resolve_parent(scene: &Scene, target: Option<&str>) -> Result<Option<NodeId>> {
    match target.map(str::trim) {
        None | Some("") | Some("/") | Some("root") => Ok(None),
        Some(t) => {
            let id = resolve(scene, t)?;
            if !scene.nodes[&id].is_group() {
                return Err(KaerError::invalid(format!("\"{t}\" is a {}, not a group", scene.nodes[&id].type_name()))
                    .with_hint("only groups can hold children; group it first or pick its parent"));
            }
            Ok(Some(id))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Node, NodeKind, SceneKind};

    fn scene() -> Scene {
        let mut s = Scene::new("s", "test", SceneKind::Still, 100, 100, 24);
        let mut g = Node::group("hana", "hana");
        let mut m = Node::new("mouth-1", "mouth", NodeKind::Rect { w: 1.0, h: 1.0, r: 0.0 });
        m.parent = Some("hana".into());
        g.children.push("mouth-1".into());
        s.roots.push("hana".into());
        s.nodes.insert("hana".into(), g);
        s.nodes.insert("mouth-1".into(), m);
        s
    }

    #[test]
    fn forms() {
        let s = scene();
        assert_eq!(resolve(&s, "mouth-1").unwrap(), "mouth-1");
        assert_eq!(resolve(&s, "/hana/mouth").unwrap(), "mouth-1");
        assert_eq!(resolve(&s, "mouth").unwrap(), "mouth-1");
        assert_eq!(resolve(&s, "MOUTH").unwrap(), "mouth-1");
        let e = resolve(&s, "mouht").unwrap_err();
        assert!(e.hint.unwrap().contains("mouth"));
        assert!(resolve_parent(&s, Some("mouth")).is_err());
        assert_eq!(resolve_parent(&s, Some("/")).unwrap(), None);
    }
}
