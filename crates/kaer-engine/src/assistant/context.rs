//! The assistant's system prompt (frozen per thread) and the per-turn
//! `<context>` block: what the person has open right now.

use crate::catalog;
use crate::projects::ProjectState;
use kaer_agent::ToolSpec;
use kaer_core::model::{Scene, SceneKind};
use kaer_core::outline::{outline, OutlineOptions};
use serde_json::{json, Value};

/// Scenes with at most this many nodes get a full outline in the context.
const OUTLINE_MAX_NODES: usize = 40;
/// Selection ids listed in the context.
const MAX_SELECTION: usize = 24;

/// The system prompt: the agent instructions plus how the built-in assistant works.
pub(crate) fn system_prompt() -> String {
    format!(
        "{}\n\nYou are the assistant built into the Kaer Studio app. The person chats with you in the app's side \
panel while the stage shows the open scene live. Each of their messages carries a <context> block: the open project, \
the scene (with a short outline when it is small), the frame and the ids of selected nodes. Work on those unless \
the person says otherwise. Use the tools to make changes, render to check your work, and keep replies short: say \
what you did and what you suggest next. External tools (ext) may need the person's approval.",
        crate::mcp::INSTRUCTIONS
    )
}

/// The catalog as provider tool specs (agent-facing schemas).
pub(crate) fn tool_specs() -> Vec<ToolSpec> {
    catalog::catalog().into_iter().map(|d| ToolSpec::new(d.name, d.description, d.input_schema)).collect()
}

/// What the person has open for this turn.
pub(crate) struct TurnContext {
    /// Text of the `<context>` block.
    pub text: String,
    /// The same, structured, for the thread display.
    pub display: Value,
}

/// Build the per-turn context. `scene` is the open scene (if any) of `project`.
pub(crate) fn turn_context(project: &ProjectState, scene: Option<&Scene>, frame: u32, selection: &[String]) -> TurnContext {
    let mut lines: Vec<String> = Vec::new();
    let name = project.store.meta().map(|m| m.name).unwrap_or_default();
    if name.is_empty() || name == project.slug {
        lines.push(format!("project: {}", project.slug));
    } else {
        lines.push(format!("project: {} \"{}\"", project.slug, name));
    }
    match scene {
        Some(s) => {
            if s.nodes.len() <= OUTLINE_MAX_NODES {
                lines.push(outline(s, &OutlineOptions::default(), None).trim_end().to_string());
            } else {
                lines.push(scene_line(s));
                lines.push(format!("{} nodes (too many to list: read gives the outline)", s.nodes.len()));
            }
            if s.kind == SceneKind::Shot || frame > 0 {
                lines.push(format!("frame: {frame}"));
            }
        }
        None => lines.push("no scene open".into()),
    }
    if !selection.is_empty() {
        let shown: Vec<&str> = selection.iter().take(MAX_SELECTION).map(String::as_str).collect();
        let more = if selection.len() > MAX_SELECTION { format!(" +{}", selection.len() - MAX_SELECTION) } else { String::new() };
        lines.push(format!("selection: {}{more}", shown.join(", ")));
    }
    let display = json!({
        "project": project.slug,
        "scene": scene.map(|s| s.id.clone()),
        "rev": scene.map(|s| s.rev),
        "frame": frame,
        "selection": selection,
    });
    TurnContext { text: lines.join("\n"), display }
}

/// `scene shot-01 "Rooftop" shot 1920×1080 @24fps 48f rev 7`.
fn scene_line(s: &Scene) -> String {
    let kind = match s.kind {
        SceneKind::Shot => format!("shot {}×{} @{}fps {}f", s.width, s.height, s.fps, s.duration),
        _ => format!("still {}×{}", s.width, s.height),
    };
    format!("scene {} \"{}\" {kind} rev {}", s.id, s.name, s.rev)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_prompt_has_instructions() {
        let s = system_prompt();
        assert!(s.starts_with(crate::mcp::INSTRUCTIONS));
        assert!(s.contains("<context>"));
        assert_eq!(tool_specs().len(), catalog::TOOL_NAMES.len());
    }

    #[test]
    fn large_scenes_get_one_line() {
        let mut s = Scene::new("big", "Big", SceneKind::Shot, 1920, 1080, 24);
        s.duration = 48;
        assert_eq!(scene_line(&s), "scene big \"Big\" shot 1920×1080 @24fps 48f rev 0");
    }
}
