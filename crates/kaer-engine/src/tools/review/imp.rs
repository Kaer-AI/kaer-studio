//! `review`: the agent asks the person to look at a frame and (optionally)
//! waits for their decision; the person decides, pins comments on scenes and
//! resolves them (person-only actions, see `engine::PERSON_ACTIONS`).

use crate::args::Args;
use crate::engine::Ctx;
use crate::events::Event;
use crate::media::source::{fit_long_edge, render_frame};
use crate::output::{Page, ToolOutput};
use crate::projects::ProjectState;
use kaer_core::geom::fmt_num;
use kaer_core::{KaerError, Result};
use kaer_render::encode_png;
use kaer_store::{Comment, NewComment, NewReview, Review, ReviewStatus};
use serde_json::{json, Value};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

const KNOWN: &[&str] = &["request", "list", "get", "comments", "decide", "comment", "resolve", "delete_comment"];
const REQUEST_KEYS: &[&str] = &["action", "project", "scene", "frame", "message", "wait", "timeout"];
const LIST_KEYS: &[&str] = &["action", "project", "scene", "status", "offset"];
const GET_KEYS: &[&str] = &["action", "project", "id", "wait", "timeout"];
const COMMENTS_KEYS: &[&str] = &["action", "project", "scene", "unread", "resolved", "offset"];
const DECIDE_KEYS: &[&str] = &["action", "project", "id", "status", "note"];
const COMMENT_KEYS: &[&str] = &["action", "project", "scene", "frame", "x", "y", "text"];
const RESOLVE_KEYS: &[&str] = &["action", "project", "id", "resolved"];
const DELETE_KEYS: &[&str] = &["action", "project", "id"];

/// Default `wait: true`, seconds (10 minutes).
const DEFAULT_WAIT_S: f64 = 600.0;
/// Longest wait, seconds (30 minutes).
const MAX_WAIT_S: f64 = 1800.0;
/// How often a waiter re-checks cancellation, shutdown and the store.
const POLL: Duration = Duration::from_millis(250);
/// Longest edge of the frame shown on the review card, px.
const CARD_EDGE: u32 = 1024;
/// Longest question / note / comment, chars.
const MAX_TEXT: usize = 4000;
/// Reviews / comments listed in the text.
const LIST_LINES: usize = 30;

/// Wakes review waiters when the person decides. One per engine.
#[derive(Default)]
pub(crate) struct ReviewState {
    generation: Mutex<u64>,
    decided: Condvar,
}

impl ReviewState {
    /// Bump the generation and wake every waiter.
    fn notify(&self) {
        let mut g = self.generation.lock().unwrap_or_else(|e| e.into_inner());
        *g = g.wrapping_add(1);
        self.decided.notify_all();
    }

    /// The current generation.
    fn current(&self) -> u64 {
        *self.generation.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Block until the generation moves past `seen` or `timeout` passes.
    fn wait_past(&self, seen: u64, timeout: Duration) {
        let g = self.generation.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self.decided.wait_timeout_while(g, timeout, |g| *g == seen);
    }
}

pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    match args.action("request")? {
        "request" => request(ctx, args),
        "list" => list(ctx, args),
        "get" => get(ctx, args),
        "comments" => comments(ctx, args),
        "decide" => decide(ctx, args),
        "comment" => comment(ctx, args),
        "resolve" => resolve(ctx, args),
        "delete_comment" => delete_comment(ctx, args),
        other => Err(crate::tools::bad_action(other, &KNOWN[..4])),
    }
}

// ───────────────────────────── agent actions ─────────────────────────────

fn request(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(REQUEST_KEYS)?;
    let wait = wait_for(args)?;
    let project = ctx.project(args)?;
    let (_, scene) = ctx.scene(&project, args)?;
    let frame = args.u32("frame")?.unwrap_or(0);
    if frame >= scene.duration.max(1) {
        return Err(KaerError::invalid(format!("frame {frame} is past the end of {} ({} frames)", scene.id, scene.duration.max(1)))
            .with_hint(format!("frames run 0–{}", scene.duration.max(1) - 1))
            .at("frame"));
    }
    let message = text_arg(args, "message")?.ok_or_else(|| {
        crate::args::missing("message").with_hint("say what you want them to judge, e.g. \"Is the run readable?\"")
    })?;
    ctx.check_cancelled()?;
    let size = fit_long_edge((scene.width, scene.height), CARD_EDGE.min(scene.width.max(scene.height).max(1)));
    let img = render_frame(&ctx.engine.renderer(), &scene, &project.assets, frame, size, false)?;
    let image = project.store.assets().put_bytes(&encode_png(&img), &format!("review-{}-f{frame}.png", scene.id), Some("image/png"))?;
    let review = project.store.create_review(&NewReview {
        scene: scene.id.clone(),
        frame,
        message,
        author: ctx.caller.name.clone(),
        image: Some(image.hash),
    })?;
    announce(ctx, &project, &review);
    let Some(timeout) = wait else {
        let text = format!(
            "{}\nthe person sees it in the app; check later with review {{\"action\":\"get\",\"id\":\"{}\",\"wait\":300}}",
            review_line(&review),
            review.id
        );
        return Ok(ToolOutput::json(text, review_json(&review)));
    };
    let started = Instant::now();
    let review = wait_decision(ctx, &project, &review.id, timeout)?;
    Ok(decision_output(&review, started.elapsed(), timeout))
}

fn list(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(LIST_KEYS)?;
    let project = ctx.project(args)?;
    let scene = scene_filter(ctx, &project, args)?;
    let status = match args.nonempty("status")? {
        None => None,
        Some(s) => Some(parse_status(s, &["pending", "approved", "changes"]).map_err(|e| e.at("status"))?),
    };
    let page = Page::from_args(args, LIST_LINES, false)?;
    let reviews = project.store.reviews(status, scene.as_deref())?;
    let pending = reviews.iter().filter(|r| r.status == ReviewStatus::Pending).count();
    let mut lines = vec![format!("{} review{} ({pending} pending)", reviews.len(), plural(reviews.len()))];
    let range = page.range(reviews.len());
    for r in &reviews[range.clone()] {
        lines.push(format!("- {}", review_line(r)));
    }
    lines.extend(page.more(reviews.len(), |o| page_call(args, "list", o)));
    // the app lists every review; agents get the page the text shows
    let shown = if ctx.caller.is_person() { &reviews[..] } else { &reviews[range] };
    let data: Vec<Value> = shown.iter().map(review_json).collect();
    Ok(ToolOutput::json(lines.join("\n"), json!({ "reviews": data, "pending": pending })))
}

fn get(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(GET_KEYS)?;
    let wait = wait_for(args)?;
    let project = ctx.project(args)?;
    let id = id_arg(args, "review {\"action\":\"list\"} shows review ids")?;
    let review = project.store.review(id).map_err(|e| e.at("id"))?;
    match wait {
        Some(timeout) if review.status == ReviewStatus::Pending => {
            let started = Instant::now();
            let review = wait_decision(ctx, &project, id, timeout)?;
            Ok(decision_output(&review, started.elapsed(), timeout))
        }
        _ => Ok(ToolOutput::json(review_text(&review), review_json(&review))),
    }
}

fn comments(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(COMMENTS_KEYS)?;
    let project = ctx.project(args)?;
    let scene = scene_filter(ctx, &project, args)?;
    let unread = args.flag("unread", false)?;
    let with_resolved = args.flag("resolved", false)?;
    let page = Page::from_args(args, LIST_LINES, false)?;
    let key = seen_key(&ctx.caller.name);
    let seen = project.store.kv_get(&key)?.and_then(|v| v.as_i64()).unwrap_or(0);
    let mut all = project.store.comments(scene.as_deref(), !with_resolved)?;
    let new_count = all.iter().filter(|c| c.created_ms > seen).count();
    if unread {
        all.retain(|c| c.created_ms > seen);
    }
    if let Some(latest) = all.iter().map(|c| c.created_ms).max() {
        if latest > seen {
            project.store.kv_put(&key, &json!(latest))?;
        }
    }
    let place = scene.as_deref().map(|s| format!(" on {s}")).unwrap_or_default();
    let head = if all.is_empty() {
        match (unread, with_resolved) {
            (true, _) => format!("no new comments{place}"),
            (false, true) => format!("no comments{place}"),
            (false, false) => format!("no open comments{place}"),
        }
    } else if unread {
        format!("{} new comment{}{place}", all.len(), plural(all.len()))
    } else {
        format!("{} {}comment{}{place} ({new_count} new)", all.len(), if with_resolved { "" } else { "open " }, plural(all.len()))
    };
    let mut lines = vec![head];
    let range = page.range(all.len());
    for c in &all[range.clone()] {
        lines.push(format!("- {}", comment_line(c)));
    }
    lines.extend(page.more(all.len(), |o| page_call(args, "comments", o)));
    let shown = if ctx.caller.is_person() { &all[..] } else { &all[range] };
    let data: Vec<Value> = shown.iter().map(|c| comment_json(c, c.created_ms > seen)).collect();
    Ok(ToolOutput::json(lines.join("\n"), json!({ "comments": data, "new": new_count })))
}

/// `review {"action":"list","status":"pending","offset":30}`: the same filters, the next page.
fn page_call(args: &Args, action: &str, offset: usize) -> String {
    let mut members = vec![("action", json!(action))];
    for k in ["project", "scene", "status", "unread", "resolved"] {
        if let Some(v) = args.get(k) {
            members.push((k, v.clone()));
        }
    }
    members.push(("offset", json!(offset)));
    crate::output::call_text("review", &members)
}

// ───────────────────────────── person-only actions ─────────────────────────────

fn decide(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    ctx.caller.require_person("deciding reviews")?;
    args.only(DECIDE_KEYS)?;
    let project = ctx.project(args)?;
    let id = id_arg(args, "the review card's id")?;
    let status = parse_status(args.nonempty("status")?.ok_or_else(|| crate::args::missing("status"))?, &["approved", "changes"])
        .map_err(|e| e.at("status"))?;
    let note = text_arg(args, "note")?;
    let review = project.store.decide_review(id, status, note.as_deref()).map_err(|e| e.at("id"))?;
    ctx.engine.reviews.notify();
    announce(ctx, &project, &review);
    Ok(ToolOutput::json(review_text(&review), review_json(&review)))
}

fn comment(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    ctx.caller.require_person("pinning comments")?;
    args.only(COMMENT_KEYS)?;
    let project = ctx.project(args)?;
    let (_, scene) = ctx.scene(&project, args)?;
    let text = text_arg(args, "text")?.ok_or_else(|| crate::args::missing("text"))?;
    let frame = args.u32("frame")?;
    let (x, y) = (args.f64("x")?, args.f64("y")?);
    for (k, v) in [("x", x), ("y", y)] {
        if v.is_some_and(|v| !v.is_finite()) {
            return Err(KaerError::invalid("expected a finite number").at(k));
        }
    }
    let c = project.store.add_comment(&NewComment { scene: scene.id.clone(), frame, x, y, text, author: ctx.caller.name.clone() })?;
    ctx.engine.emit(Event::Comment { project: project.slug.clone(), scene: c.scene.clone(), id: c.id.clone() });
    Ok(ToolOutput::json(format!("pinned {}", comment_line(&c)), comment_json(&c, true)))
}

fn resolve(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    ctx.caller.require_person("resolving comments")?;
    args.only(RESOLVE_KEYS)?;
    let project = ctx.project(args)?;
    let id = id_arg(args, "review {\"action\":\"comments\"} shows comment ids")?;
    let resolved = args.flag("resolved", true)?;
    let mut c = find_comment(&project, id)?;
    project.store.resolve_comment(id, resolved).map_err(|e| e.at("id"))?;
    c.resolved = resolved;
    ctx.engine.emit(Event::Comment { project: project.slug.clone(), scene: c.scene.clone(), id: c.id.clone() });
    let text = format!("{} {} on {}", if resolved { "resolved" } else { "reopened" }, c.id, c.scene);
    Ok(ToolOutput::json(text, comment_json(&c, false)))
}

fn delete_comment(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    ctx.caller.require_person("deleting comments")?;
    args.only(DELETE_KEYS)?;
    let project = ctx.project(args)?;
    let id = id_arg(args, "review {\"action\":\"comments\"} shows comment ids")?;
    let c = find_comment(&project, id)?;
    project.store.delete_comment(id).map_err(|e| e.at("id"))?;
    ctx.engine.emit(Event::Comment { project: project.slug.clone(), scene: c.scene.clone(), id: c.id.clone() });
    Ok(ToolOutput::json(format!("deleted comment {} on {}", c.id, c.scene), json!({ "deleted": c.id, "scene": c.scene })))
}

// ───────────────────────────── waiting ─────────────────────────────

/// `wait`: absent/false/0 → None; true → 10 min; seconds → capped at 30 min.
/// `timeout` (seconds) is accepted as an alias that also turns waiting on.
fn wait_for(args: &Args) -> Result<Option<Duration>> {
    let timeout = args.f64("timeout")?;
    if timeout.is_some_and(|t| !t.is_finite() || t < 0.0) {
        return Err(KaerError::invalid("expected seconds ≥ 0").at("timeout"));
    }
    let secs = match args.get("wait") {
        None | Some(Value::Null) => timeout,
        Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) => Some(timeout.unwrap_or(DEFAULT_WAIT_S)),
        Some(v) => match v.as_f64() {
            Some(s) if s.is_finite() && s >= 0.0 => Some(s),
            _ => return Err(KaerError::invalid("expected seconds or true").with_hint(format!("wait up to {MAX_WAIT_S:.0} seconds")).at("wait")),
        },
    };
    Ok(secs.filter(|s| *s > 0.0).map(|s| Duration::from_secs_f64(s.min(MAX_WAIT_S))))
}

/// Block until review `id` is decided, `timeout` passes, the client cancels or
/// the engine shuts down; returns the review as it then stands.
fn wait_decision(ctx: &Ctx, project: &ProjectState, id: &str, timeout: Duration) -> Result<Review> {
    let state = &ctx.engine.reviews;
    let shutdown = ctx.engine.shutdown_token();
    let deadline = Instant::now() + timeout;
    let started = Instant::now();
    loop {
        let seen = state.current();
        let review = project.store.review(id)?;
        if review.status != ReviewStatus::Pending || shutdown.is_cancelled() {
            return Ok(review);
        }
        ctx.check_cancelled()?;
        let now = Instant::now();
        if now >= deadline {
            return Ok(review);
        }
        let waited = started.elapsed().as_secs_f64();
        ctx.progress(waited / timeout.as_secs_f64().max(0.001), &format!("waiting for the person ({waited:.0}s)"));
        state.wait_past(seen, POLL.min(deadline - now));
    }
}

/// The text after a wait: the decision, or "still pending" with a hint.
fn decision_output(review: &Review, waited: Duration, timeout: Duration) -> ToolOutput {
    let after = format!("after {}s", waited.as_secs());
    let text = match review.status {
        ReviewStatus::Pending => format!(
            "{} · still pending {after}\nthe card stays up; wait again with review {{\"action\":\"get\",\"id\":\"{}\",\"wait\":{}}}",
            review_line(review),
            review.id,
            timeout.as_secs().max(60)
        ),
        _ => {
            let mut t = format!("{} · {after}", review_line(review));
            match review.note.as_deref() {
                Some(n) => t.push_str(&format!("\nnote: {n}")),
                None if review.status == ReviewStatus::Changes => t.push_str("\nno note; read review {\"action\":\"comments\"} for pinned notes"),
                None => {}
            }
            t
        }
    };
    let mut data = review_json(review);
    if let Some(o) = data.as_object_mut() {
        o.insert("waited_s".into(), json!(waited.as_secs()));
        o.insert("decided".into(), json!(review.status != ReviewStatus::Pending));
    }
    ToolOutput::json(text, data)
}

// ───────────────────────────── helpers ─────────────────────────────

fn announce(ctx: &Ctx, project: &ProjectState, review: &Review) {
    ctx.engine.emit(Event::Review { project: project.slug.clone(), id: review.id.clone(), status: review.status.as_str().to_string() });
}

fn parse_status(s: &str, allowed: &[&str]) -> Result<ReviewStatus> {
    let status = match s.trim().to_ascii_lowercase().as_str() {
        "pending" => ReviewStatus::Pending,
        "approved" | "approve" => ReviewStatus::Approved,
        "changes" | "changes_requested" => ReviewStatus::Changes,
        _ => return Err(KaerError::invalid(format!("unknown status \"{s}\"")).with_hint(format!("one of: {}", allowed.join(", ")))),
    };
    if !allowed.contains(&status.as_str()) {
        return Err(KaerError::invalid(format!("status must be one of: {}", allowed.join(", "))));
    }
    Ok(status)
}

fn id_arg<'a>(args: &'a Args, hint: &str) -> Result<&'a str> {
    args.nonempty("id")?.ok_or_else(|| crate::args::missing("id").with_hint(hint.to_string()))
}

/// A trimmed, non-empty free-text argument capped at [`MAX_TEXT`] chars.
fn text_arg(args: &Args, key: &str) -> Result<Option<String>> {
    Ok(args.str(key)?.map(str::trim).filter(|s| !s.is_empty()).map(|s| crate::args::truncate_chars(s, MAX_TEXT)))
}

/// The `scene` filter of list/comments: resolved when given, else none.
fn scene_filter(ctx: &Ctx, project: &ProjectState, args: &Args) -> Result<Option<String>> {
    if args.nonempty("scene")?.is_none() {
        return Ok(None);
    }
    Ok(Some(ctx.scene(project, args)?.1.id.clone()))
}

fn find_comment(project: &ProjectState, id: &str) -> Result<Comment> {
    project.store.comments(None, false)?.into_iter().find(|c| c.id == id).ok_or_else(|| {
        KaerError::not_found(format!("no comment \"{id}\"")).with_hint("review {\"action\":\"comments\",\"resolved\":true} lists every comment").at("id")
    })
}

fn seen_key(name: &str) -> String {
    format!("review.comments_seen.{name}")
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// `rv_x approved · shot-01 f24 · "Is the run readable?" · by Claude`
fn review_line(r: &Review) -> String {
    let mut s = format!("{} {} · {} f{} · \"{}\"", r.id, r.status.as_str(), r.scene, r.frame, crate::args::truncate_chars(&r.message, 120));
    if !r.author.is_empty() {
        s.push_str(&format!(" · by {}", r.author));
    }
    s
}

fn review_text(r: &Review) -> String {
    match &r.note {
        Some(n) => format!("{}\nnote: {n}", review_line(r)),
        None => review_line(r),
    }
}

/// `cm_x · shot-01 f12 @ 640,360 · "Make her hair darker" · You`
fn comment_line(c: &Comment) -> String {
    let mut s = format!("{} · {}", c.id, c.scene);
    if let Some(f) = c.frame {
        s.push_str(&format!(" f{f}"));
    }
    if let (Some(x), Some(y)) = (c.x, c.y) {
        s.push_str(&format!(" @ {},{}", fmt_num(x), fmt_num(y)));
    }
    s.push_str(&format!(" · \"{}\"", crate::args::truncate_chars(&c.text, 300)));
    if c.resolved {
        s.push_str(" · resolved");
    }
    s
}

/// [`Review`] as stored plus `image_url` (`kaer:asset/<hash>`).
fn review_json(r: &Review) -> Value {
    let mut v = serde_json::to_value(r).unwrap_or(Value::Null);
    if let (Some(o), Some(h)) = (v.as_object_mut(), &r.image) {
        o.insert("image_url".into(), json!(format!("kaer:asset/{h}")));
    }
    v
}

/// [`Comment`] as stored plus `new` (not seen by this caller before).
fn comment_json(c: &Comment, new: bool) -> Value {
    let mut v = serde_json::to_value(c).unwrap_or(Value::Null);
    if let Some(o) = v.as_object_mut() {
        o.insert("new".into(), json!(new));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_parse() {
        let a = |v: Value| Args::new(v).unwrap();
        assert_eq!(wait_for(&a(json!({}))).unwrap(), None);
        assert_eq!(wait_for(&a(json!({"wait": false}))).unwrap(), None);
        assert_eq!(wait_for(&a(json!({"wait": 0}))).unwrap(), None);
        assert_eq!(wait_for(&a(json!({"wait": true}))).unwrap(), Some(Duration::from_secs(600)));
        assert_eq!(wait_for(&a(json!({"wait": 5000}))).unwrap(), Some(Duration::from_secs(1800)));
        assert_eq!(wait_for(&a(json!({"timeout": 2}))).unwrap(), Some(Duration::from_secs(2)));
        assert_eq!(wait_for(&a(json!({"wait": true, "timeout": 2}))).unwrap(), Some(Duration::from_secs(2)));
        assert_eq!(wait_for(&a(json!({"wait": false, "timeout": 2}))).unwrap(), None);
        assert!(wait_for(&a(json!({"wait": "soon"}))).is_err());
        assert!(wait_for(&a(json!({"wait": -1}))).is_err());
    }

    #[test]
    fn statuses() {
        assert_eq!(parse_status("Approved", &["approved", "changes"]).unwrap(), ReviewStatus::Approved);
        assert!(parse_status("pending", &["approved", "changes"]).is_err());
        assert!(parse_status("maybe", &["approved", "changes"]).is_err());
    }

    #[test]
    fn state_wakes() {
        let s = std::sync::Arc::new(ReviewState::default());
        let seen = s.current();
        let t = {
            let s = s.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(20));
                s.notify();
            })
        };
        let start = Instant::now();
        s.wait_past(seen, Duration::from_secs(5));
        assert!(start.elapsed() < Duration::from_secs(4));
        assert_ne!(s.current(), seen);
        t.join().unwrap();
    }
}
