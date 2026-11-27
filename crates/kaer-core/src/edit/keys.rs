//! Keyframe edits: `key`, `keys`, `unkey`, `move_key` (nodes and the camera).

use super::compile::{relocate, resolve_at, Ctx};
use super::KeyInput;
use crate::anim;
use crate::error::{KaerError, Result};
use crate::geom;
use crate::model::{Ease, Key, NodeId, NodeKind, Scene, SceneKind, CAMERA_TARGET};
use crate::ops::Op;
use crate::props::{self, Anim, PropSpec};
use serde_json::{json, Value};

/// One animatable channel: the track it lives in and how to validate values.
struct Channel {
    /// Track target (`camera` or a node id).
    target: String,
    /// Track prop as stored (`x`, `stroke.width`, camera `zoom`…).
    prop: String,
    spec: &'static PropSpec,
    /// Current static value (default for `key` without `value`).
    current: Value,
    /// The node, when the target is not the camera.
    node: Option<NodeId>,
}

impl Channel {
    fn label(&self) -> String {
        format!("{}.{}", self.target, self.prop)
    }
}

fn is_camera(target: &str) -> bool {
    target.trim() == CAMERA_TARGET
}

fn channel(scene: &Scene, target: &str, prop: &str) -> Result<Channel> {
    let prop = prop.trim();
    if is_camera(target) {
        let full = props::camera_prop(prop).map_err(|e| e.at("prop"))?;
        let spec = props::scene_spec(full).map_err(|e| e.at("prop"))?;
        let current = props::scene_get(scene, full).unwrap_or(Value::Null);
        let short = full.trim_start_matches("camera.");
        let stored = stored_camera_prop(scene, short).unwrap_or_else(|| short.to_string());
        return Ok(Channel { target: CAMERA_TARGET.into(), prop: stored, spec, current, node: None });
    }
    let id = resolve_at(scene, target, "target")?;
    let node = scene.nodes.get(&id).ok_or_else(|| KaerError::internal("resolved node vanished"))?;
    let ty = node.type_name();
    let spec = props::animatable(ty, prop).map_err(|e| with_anim_hint(e, ty).at("prop"))?;
    let current = match spec.name {
        "pivot" if node.pivot.is_none() => json!(geom::pivot_of(node)),
        "parallax" if node.parallax.is_none() => json!(1.0),
        // unset reveal shows every character
        "reveal" => match &node.kind {
            NodeKind::Text { text, reveal: None, .. } => json!(crate::model::reveal_len(text)),
            _ => props::get(node, spec.name).unwrap_or(Value::Null),
        },
        _ => props::get(node, spec.name).unwrap_or(Value::Null),
    };
    Ok(Channel { target: id.clone(), prop: spec.name.to_string(), spec, current, node: Some(id) })
}

/// Camera tracks may be stored as `x` or `camera.x`; reuse whichever exists.
fn stored_camera_prop(scene: &Scene, short: &str) -> Option<String> {
    scene.tracks.iter().find(|t| t.target == CAMERA_TARGET && t.prop.trim_start_matches("camera.") == short).map(|t| t.prop.clone())
}

fn with_anim_hint(e: KaerError, ty: &str) -> KaerError {
    if e.hint.is_some() {
        return e;
    }
    let names: Vec<&str> = props::props_for(ty).iter().filter(|s| s.anim != Anim::No).map(|s| s.name).collect();
    e.with_hint(format!("animatable {ty} props: {}", names.join(", ")))
}

fn existing(scene: &Scene, ch: &Channel) -> Vec<Key> {
    scene.track(&ch.target, &ch.prop).map(|t| t.keys.clone()).unwrap_or_default()
}

fn no_track(scene: &Scene, ch: &Channel) -> KaerError {
    let animated: Vec<&str> = scene.tracks_of(&ch.target).map(|t| t.prop.as_str()).collect();
    let hint = if animated.is_empty() { format!("nothing on {} is animated", ch.target) } else { format!("animated: {}", animated.join(", ")) };
    KaerError::not_found(format!("{} has no keys", ch.label())).with_hint(hint).at("prop")
}

fn frames_hint(keys: &[Key]) -> String {
    let frames: Vec<String> = keys.iter().map(|k| k.frame.to_string()).collect();
    format!("keys at: {}", frames.join(", "))
}

fn check_value(ch: &Channel, v: &Value, at: &str) -> Result<Value> {
    props::check_value(ch.spec, v).map_err(|e| relocate(e, at))
}

/// Warn about frames past the end of a shot and switch values that match no child.
fn notes(ctx: &mut Ctx, ch: &Channel, keys: &[Key]) {
    if ctx.scene.kind == SceneKind::Shot {
        if let Some(max) = keys.iter().map(|k| k.frame).max() {
            if max >= ctx.scene.duration {
                ctx.warn(format!(
                    "{}: frame {max} is past the end of the shot (frames 0-{}); raise duration with a scene op",
                    ch.label(),
                    ctx.scene.duration.saturating_sub(1)
                ));
            }
        }
    }
    if ch.prop != "switch" {
        return;
    }
    let Some(node) = ch.node.as_deref().and_then(|id| ctx.scene.nodes.get(id)) else { return };
    if !matches!(node.kind, NodeKind::Group { .. }) {
        return;
    }
    let names: Vec<&str> = node.children.iter().filter_map(|c| ctx.scene.nodes.get(c)).map(|c| c.name.as_str()).collect();
    let bad: Vec<String> =
        keys.iter().filter_map(|k| k.value.as_str()).filter(|s| !names.contains(s)).map(str::to_string).collect();
    if let Some(b) = bad.first() {
        let msg = format!("{}: switch value \"{b}\" matches no child (children: {})", ch.label(), names.join("|"));
        ctx.warn(msg);
    }
}

fn commit(ctx: &mut Ctx, ch: Channel, keys: Vec<Key>) -> Result<()> {
    notes(ctx, &ch, &keys);
    let node = ch.node.clone();
    ctx.apply(Op::Track { target: ch.target, prop: ch.prop, keys })?;
    if let Some(id) = node {
        ctx.touch(&id);
    }
    Ok(())
}

/// `key`: set one key; value defaults to the current static value; ease defaults to the
/// replaced key's ease, else linear.
pub(crate) fn key(ctx: &mut Ctx, target: &str, prop: &str, frame: u32, value: Option<&Value>, ease: Option<Ease>) -> Result<()> {
    let ch = channel(&ctx.scene, target, prop)?;
    let value = match value {
        Some(v) => check_value(&ch, v, "value")?,
        None if !ch.current.is_null() => ch.current.clone(),
        None => {
            return Err(KaerError::invalid(format!("{} has no current value to key", ch.label())).with_hint("pass \"value\"").at("value"))
        }
    };
    let mut keys = existing(&ctx.scene, &ch);
    let ease = ease.or_else(|| keys.iter().find(|k| k.frame == frame).map(|k| k.ease)).unwrap_or_default();
    anim::upsert_key(&mut keys, Key { frame, value, ease });
    commit(ctx, ch, keys)
}

/// `keys`: set many keys on one channel (`replace` drops the existing ones first).
pub(crate) fn keys(ctx: &mut Ctx, target: &str, prop: &str, input: &[KeyInput], replace: bool) -> Result<()> {
    let ch = channel(&ctx.scene, target, prop)?;
    if input.is_empty() && !replace {
        return Err(KaerError::invalid("\"keys\" is empty")
            .with_hint(r#"pass [{"frame":0,"value":…}, …], or use unkey to remove keys"#)
            .at("keys"));
    }
    let mut keys = if replace { Vec::with_capacity(input.len()) } else { existing(&ctx.scene, &ch) };
    for (j, k) in input.iter().enumerate() {
        let value = check_value(&ch, &k.value, &format!("keys[{j}].value"))?;
        let ease = k.ease.or_else(|| keys.iter().find(|x| x.frame == k.frame).map(|x| x.ease)).unwrap_or_default();
        anim::upsert_key(&mut keys, Key { frame: k.frame, value, ease });
    }
    commit(ctx, ch, keys)
}

/// `unkey`: one frame of one prop, every key of one prop, or every track of the target.
pub(crate) fn unkey(ctx: &mut Ctx, target: &str, prop: Option<&str>, frame: Option<u32>) -> Result<()> {
    let Some(prop) = prop else {
        if frame.is_some() {
            return Err(KaerError::invalid("\"frame\" needs \"prop\"").with_hint("name the prop whose key to remove").at("frame"));
        }
        return unkey_all(ctx, target);
    };
    let ch = channel(&ctx.scene, target, prop)?;
    let Some(track) = ctx.scene.track(&ch.target, &ch.prop) else { return Err(no_track(&ctx.scene, &ch)) };
    let keys = match frame {
        None => Vec::new(),
        Some(f) => {
            let mut keys = track.keys.clone();
            let before = keys.len();
            keys.retain(|k| k.frame != f);
            if keys.len() == before {
                return Err(KaerError::not_found(format!("{} has no key at frame {f}", ch.label())).with_hint(frames_hint(&track.keys)).at("frame"));
            }
            keys
        }
    };
    commit(ctx, ch, keys)
}

fn unkey_all(ctx: &mut Ctx, target: &str) -> Result<()> {
    let id = if is_camera(target) { CAMERA_TARGET.to_string() } else { resolve_at(&ctx.scene, target, "target")? };
    let props: Vec<String> = ctx.scene.tracks_of(&id).map(|t| t.prop.clone()).collect();
    if props.is_empty() {
        ctx.warn(format!("{id} has no keys"));
        return Ok(());
    }
    for p in props {
        ctx.apply(Op::Track { target: id.clone(), prop: p, keys: Vec::new() })?;
    }
    if id != CAMERA_TARGET {
        ctx.touch(&id);
    }
    Ok(())
}

/// `move_key`: retime one key (a key already at `to` is replaced, with a warning).
pub(crate) fn move_key(ctx: &mut Ctx, target: &str, prop: &str, from: u32, to: u32) -> Result<()> {
    let ch = channel(&ctx.scene, target, prop)?;
    let Some(track) = ctx.scene.track(&ch.target, &ch.prop) else { return Err(no_track(&ctx.scene, &ch)) };
    let mut keys = track.keys.clone();
    let Some(i) = keys.iter().position(|k| k.frame == from) else {
        return Err(KaerError::not_found(format!("{} has no key at frame {from}", ch.label())).with_hint(frames_hint(&keys)).at("from"));
    };
    if from == to {
        return Ok(());
    }
    let mut k = keys.remove(i);
    if keys.iter().any(|x| x.frame == to) {
        ctx.warn(format!("{}: the key at frame {to} was replaced", ch.label()));
    }
    k.frame = to;
    anim::upsert_key(&mut keys, k);
    commit(ctx, ch, keys)
}
