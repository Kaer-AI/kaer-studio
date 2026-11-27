//! The assistant endpoints and the run task.
//!
//! `send` prepares on a blocking thread (provider, thread, context, first
//! save), then spawns one tokio task per run: `kaer_agent::run` with an
//! executor that calls `Engine::call_with` as the thread's Assistant session,
//! an approver that waits for `assistant_approve`, and a sink that maps every
//! `AgentEvent` to an `assistant` event and the thread display. The thread is
//! saved before `done` is announced, so the next send sees this run.

use super::context::{system_prompt, tool_specs, turn_context};
use super::display::{call_summary, Display};
use super::images;
use super::provider;
use super::state::Live;
use super::store::{self, ThreadDoc};
use super::AssistantSend;
use crate::args::truncate_chars;
use crate::caller::Caller;
use crate::engine::{CallOptions, Engine};
use crate::events::Event;
use crate::projects::ProjectState;
use async_trait::async_trait;
use base64::Engine as _;
use kaer_agent::{AgentEvent, Approval, Approver, ImageData, Message, PendingCall, Provider, RunOptions, StopReason, Thread, ToolExecutor};
use kaer_core::model::now_ms;
use kaer_core::{KaerError, Result};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// How long an approval waits for the person before it counts as denied.
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(600);
/// Images the person may attach to one message.
const MAX_IMAGES: usize = 8;
/// Largest attached image (decoded; an input guard, the provider gets a fitted copy).
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
/// Longest edge of an attached image as sent to the provider.
const ATTACH_PX: u32 = 1568;
/// Longest thread title.
const TITLE_CHARS: usize = 60;
/// Image types every provider accepts.
const IMAGE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/webp", "image/gif"];
/// Most tool text (bytes) one result adds to the transcript. Past it the text
/// is cut with a note: one huge result (an external server can return
/// anything) would otherwise overflow the window, and then it cannot be compacted.
const MAX_TOOL_TEXT: usize = 24 * 1024;

// ───────────────────────────── endpoints ─────────────────────────────

impl Engine {
    /// `GET /api/assistant/threads?project`: `{threads: [{id, title, updated_ms,
    /// model, provider, project, running}]}`, newest first. Without `project`,
    /// threads of every project.
    pub fn assistant_threads(&self, project: Option<&str>) -> Result<Value> {
        let projects: Vec<Arc<ProjectState>> = match project.map(str::trim).filter(|p| !p.is_empty()) {
            Some(p) => vec![self.find_project(p).map_err(|e| e.at("project"))?],
            None => self.workspace().list_projects()?.iter().filter_map(|s| self.project(&s.slug).ok()).collect(),
        };
        let mut rows: Vec<Value> = Vec::new();
        for p in &projects {
            for mut row in store::list(p)? {
                let id = row["id"].as_str().unwrap_or_default().to_string();
                self.assistant.remember(&id, &p.slug);
                row["running"] = json!(self.assistant.live(&id).map(|l| l.running()).unwrap_or(false));
                rows.push(row);
            }
        }
        rows.sort_by(|a, b| {
            let ua = a["updated_ms"].as_i64().unwrap_or(0);
            let ub = b["updated_ms"].as_i64().unwrap_or(0);
            ub.cmp(&ua).then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
        });
        Ok(json!({ "threads": rows }))
    }

    /// `GET /api/assistant/threads/:id`: `{id, title, project, provider, model,
    /// created_ms, updated_ms, running, usage, messages: [display messages]}`.
    pub fn assistant_thread(&self, id: &str) -> Result<Value> {
        let project = locate(self, id)?;
        // One snapshot: a run saves its reply and ends under the store lock,
        // so the doc and `running` read under it agree (never idle without
        // the last reply).
        let (doc, running) = {
            let _g = self.assistant.store_lock.lock();
            let doc = store::load(&project, id)?;
            (doc, self.assistant.live(id).map(|l| l.running()).unwrap_or(false))
        };
        Ok(doc.ok_or_else(|| no_thread(id))?.display(running))
    }

    /// `POST /api/assistant/send`: start or continue a thread; returns its id at once
    /// and streams `assistant` events until `done`.
    pub async fn assistant_send(self: &Arc<Self>, req: AssistantSend) -> Result<String> {
        let engine = self.clone();
        let prepared = tokio::task::spawn_blocking(move || prepare(&engine, req))
            .await
            .map_err(|e| KaerError::internal(format!("the assistant could not start: {e}")))??;
        let id = prepared.doc.id.clone();
        tokio::spawn(drive(self.clone(), prepared));
        Ok(id)
    }

    /// `POST /api/assistant/cancel`: stop the thread's run (it ends with
    /// `done {cancelled: true}`). Idle or unknown threads: nothing to do.
    pub fn assistant_cancel(&self, thread: &str) -> Result<()> {
        if let Some(live) = self.assistant.live(thread) {
            live.cancel();
        }
        Ok(())
    }

    /// `POST /api/assistant/approve`: `decision` is `allow` (this call),
    /// `always` (trust the server from now on, saved) or `deny`.
    ///
    /// Trust lives only in the server's `trusted` flag: `always` sets it and
    /// allows this one call, so untrusting the server later makes every thread
    /// ask again (threads never cache the approval).
    pub fn assistant_approve(&self, thread: &str, call: &str, decision: &str) -> Result<()> {
        let (decision, always) = match decision.trim().to_ascii_lowercase().as_str() {
            "allow" | "once" => (Approval::Allow, false),
            "always" => (Approval::Allow, true),
            "deny" => (Approval::Deny(String::new()), false),
            other => {
                return Err(KaerError::invalid(format!("unknown decision \"{other}\"")).at("decision").with_hint("use allow, always or deny"));
            }
        };
        let live = self
            .assistant
            .live(thread)
            .ok_or_else(|| KaerError::not_found(format!("assistant thread \"{thread}\" is not running")).at("thread"))?;
        let waiter = live.find_waiter(call).ok_or_else(|| {
            KaerError::not_found(format!("no approval is waiting for call \"{call}\""))
                .at("call")
                .with_hint("it may have timed out, or the run was cancelled")
        })?;
        if always {
            if let Some(server) = &waiter.server {
                if let Err(e) = self.ext.set_trusted(server, true) {
                    tracing::warn!(server = %server, error = %e, "could not trust the server");
                }
            }
        }
        waiter.decide(decision);
        Ok(())
    }

    /// `DELETE /api/assistant/threads/:id`: cancel any run, end the thread's
    /// session and delete it from its project.
    pub fn assistant_delete(&self, thread: &str) -> Result<()> {
        let live = self.assistant.remove(thread);
        if let Some(l) = &live {
            l.mark_deleted();
            l.cancel();
            self.end_session(&l.caller.session);
        }
        let project = match (locate(self, thread), &live) {
            (Ok(p), _) => p,
            (Err(_), Some(_)) => return Ok(()),
            (Err(e), None) => return Err(e),
        };
        let _g = self.assistant.store_lock.lock();
        store::delete(&project, thread)?;
        Ok(())
    }

    /// Use `provider` for every run instead of the one in settings (tests and
    /// demos, e.g. a scripted `kaer_agent::MockProvider`); `None` restores settings.
    pub fn assistant_set_provider(&self, provider: Option<Arc<dyn Provider>>) {
        self.assistant.set_provider(provider);
    }
}

fn no_thread(id: &str) -> KaerError {
    KaerError::not_found(format!("no assistant thread \"{id}\"")).at("thread").with_hint("GET /api/assistant/threads lists them")
}

/// The project holding thread `id`.
fn locate(engine: &Engine, id: &str) -> Result<Arc<ProjectState>> {
    let plausible = !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !plausible {
        return Err(no_thread(id));
    }
    if let Some(slug) = engine.assistant.location(id) {
        if let Ok(p) = engine.project(&slug) {
            if store::contains(&p, id)? {
                return Ok(p);
            }
        }
    }
    for s in engine.workspace().list_projects()? {
        let Ok(p) = engine.project(&s.slug) else { continue };
        if store::contains(&p, id)? {
            engine.assistant.remember(id, &p.slug);
            return Ok(p);
        }
    }
    Err(no_thread(id))
}

// ───────────────────────────── prepare ─────────────────────────────

/// Everything a run needs, ready on the async side.
struct Prepared {
    live: Arc<Live>,
    cancel: CancellationToken,
    doc: ThreadDoc,
    display: Display,
    message: Message,
    provider: Arc<dyn Provider>,
    opts: RunOptions,
    project: Arc<ProjectState>,
}

/// Validated attachments: what the provider gets (longest edge at most
/// [`ATTACH_PX`]) and the display thumbnails.
fn attachments(req: &AssistantSend) -> Result<(Vec<ImageData>, Vec<Value>)> {
    if req.images.len() > MAX_IMAGES {
        return Err(KaerError::invalid(format!("at most {MAX_IMAGES} images per message")).at("images"));
    }
    let mut data = Vec::with_capacity(req.images.len());
    let mut thumbs = Vec::with_capacity(req.images.len());
    for (i, img) in req.images.iter().enumerate() {
        let mime = img.mime.trim().to_ascii_lowercase();
        if !IMAGE_TYPES.contains(&mime.as_str()) {
            return Err(KaerError::invalid(format!("unsupported image type \"{mime}\"")).at(format!("images[{i}].mime")).with_hint("attach PNG, JPEG, WebP or GIF"));
        }
        let b64: String = img.data.chars().filter(|c| !c.is_whitespace()).collect();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.as_bytes())
            .map_err(|_| KaerError::invalid("not valid base64").at(format!("images[{i}].data")))?;
        if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
            return Err(KaerError::invalid("images must be 1 byte to 10 MB").at(format!("images[{i}].data")));
        }
        let fitted = images::fit(&bytes, ATTACH_PX)
            .ok_or_else(|| KaerError::invalid("not a readable image").at(format!("images[{i}].data")).with_hint("attach PNG, JPEG, WebP or GIF"))?;
        thumbs.push(images::thumb_json(&fitted.bytes).unwrap_or_else(|| json!({ "mime": fitted.mime, "data": "" })));
        data.push(ImageData::new(fitted.mime.clone(), base64::engine::general_purpose::STANDARD.encode(&fitted.bytes)));
    }
    Ok((data, thumbs))
}

fn title_of(text: &str) -> String {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if first.is_empty() {
        "Image".to_string()
    } else {
        truncate_chars(first, TITLE_CHARS)
    }
}

fn new_thread_id(engine: &Engine) -> String {
    loop {
        let id = kaer_core::ids::random_id("th");
        if engine.assistant.live(&id).is_none() && engine.assistant.location(&id).is_none() {
            return id;
        }
    }
}

fn prepare(engine: &Arc<Engine>, req: AssistantSend) -> Result<Prepared> {
    let text = req.text.trim().to_string();
    if text.is_empty() && req.images.is_empty() {
        return Err(KaerError::invalid("the message is empty").at("text").with_hint("type a message or attach an image"));
    }
    let (image_data, thumbs) = attachments(&req)?;
    let choice = provider::choose(engine)?;
    let person = Caller::person();

    // The thread and the project that stores it (an existing thread's doc is
    // loaded only after the run is claimed, so it includes any run that just ended).
    let existing_id = req.thread.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
    let project = match &existing_id {
        Some(id) => locate(engine, id)?,
        None => engine.resolve_project(&person, req.project.as_deref()).map_err(|e| if e.at.is_none() { e.at("project") } else { e })?,
    };
    let ctx_project = match req.project.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) if p != project.slug => engine.find_project(p).map_err(|e| e.at("project"))?,
        _ => project.clone(),
    };
    let is_new = existing_id.is_none();
    let id = existing_id.clone().unwrap_or_else(|| new_thread_id(engine));
    let live = engine.assistant.live_or_open(engine, &id, &project.slug);
    let cancel = live
        .begin()
        .ok_or_else(|| KaerError::conflict("the assistant is still working on this thread").at("thread").with_hint("wait for it to finish, or cancel it first"))?;
    let existing = match &existing_id {
        Some(id) => match store::load(&project, id) {
            Ok(Some(doc)) => Some(doc),
            Ok(None) => return Err(abandon(engine, &live, no_thread(id))),
            Err(e) => return Err(abandon(engine, &live, e)),
        },
        None => None,
    };
    match finish_prepare(engine, &req, text, image_data, thumbs, choice, project, ctx_project, existing, &live) {
        Ok((doc, display, message, provider, opts, project)) => Ok(Prepared { live, cancel, doc, display, message, provider, opts, project }),
        Err(e) => {
            live.end();
            if is_new {
                // Nothing was stored: forget the thread and its session.
                engine.assistant.remove(&id);
                engine.end_session(&live.caller.session);
            }
            Err(e)
        }
    }
}

/// Release the run claim on a thread whose doc could not be loaded, forget
/// it and end its session; returns `err`.
fn abandon(engine: &Engine, live: &Live, err: KaerError) -> KaerError {
    live.end();
    engine.assistant.remove(&live.id);
    engine.end_session(&live.caller.session);
    err
}

type Ready = (ThreadDoc, Display, Message, Arc<dyn Provider>, RunOptions, Arc<ProjectState>);

#[allow(clippy::too_many_arguments)]
fn finish_prepare(
    engine: &Arc<Engine>,
    req: &AssistantSend,
    text: String,
    image_data: Vec<ImageData>,
    thumbs: Vec<Value>,
    choice: provider::Choice,
    project: Arc<ProjectState>,
    ctx_project: Arc<ProjectState>,
    existing: Option<ThreadDoc>,
    live: &Live,
) -> Result<Ready> {
    // Per-turn context: the open scene of the context project.
    let focus = engine.focus();
    let focus_here = focus.project.as_deref() == Some(ctx_project.slug.as_str());
    let scene_id = req.scene.clone().filter(|s| !s.trim().is_empty()).or_else(|| if focus_here { focus.scene.clone() } else { None });
    let scene = scene_id.as_deref().and_then(|s| engine.find_scene_id(&ctx_project, s).ok()).and_then(|s| ctx_project.scene(&s).ok());
    let frame = if focus_here && scene.as_ref().map(|s| Some(&s.id) == focus.scene.as_ref()).unwrap_or(false) { focus.frame } else { 0 };
    engine.sessions().set_context(&live.caller.session, Some(&ctx_project.slug), Some(scene.as_ref().map(|s| s.id.as_str()).unwrap_or("")));
    let ctx = turn_context(&ctx_project, scene.as_deref(), frame, &req.selection);
    let body = if text.is_empty() { "(see the attached image)".to_string() } else { text.clone() };
    let message = Message::user_with_context(body, Some(&ctx.text), image_data);

    let provider_id = choice.provider.id().to_string();
    let now = now_ms();
    let mut doc = match existing {
        Some(mut d) => {
            d.agent.model = choice.model.clone();
            d.agent.provider = provider_id.clone();
            let tools = tool_specs();
            let fp = kaer_agent::transcript::tools_fingerprint(&tools);
            if fp != d.agent.tools_fingerprint {
                d.agent.tools = tools;
                d.agent.tools_fingerprint = fp;
            }
            d.model = choice.model.clone();
            d.provider = provider_id;
            d
        }
        None => {
            let mut agent = Thread::new(live.id.clone(), provider_id.clone(), choice.model.clone(), system_prompt(), tool_specs());
            agent.title = title_of(&text);
            ThreadDoc {
                id: live.id.clone(),
                title: agent.title.clone(),
                project: project.slug.clone(),
                provider: provider_id,
                model: choice.model.clone(),
                created_ms: now,
                updated_ms: now,
                messages: Vec::new(),
                agent,
            }
        }
    };
    // The Agents list tells threads apart by their session's name.
    if let Some(ev) = engine.sessions().name_thread(&live.caller.session, &doc.id, &doc.title) {
        engine.emit(ev);
    }
    let mut display = Display::new(std::mem::take(&mut doc.messages));
    display.user(&text, thumbs, ctx.display, now);
    doc.messages = display.messages.clone();
    doc.updated_ms = now;
    {
        let _g = engine.assistant.store_lock.lock();
        store::save(&project, &doc)?;
    }
    doc.messages.clear();
    let mut opts = RunOptions { effort: choice.effort, ..RunOptions::default() };
    if let Some(budget) = choice.context_budget {
        opts.context_budget_tokens = budget;
    }
    Ok((doc, display, message, choice.provider, opts, project))
}

// ───────────────────────────── the run ─────────────────────────────

/// State shared by the sink, the executor and the run task.
#[derive(Default)]
struct Shared {
    display: Mutex<Display>,
    /// Thumbnails the executor made, waiting for their `tool_result`, by the
    /// fingerprint of the image each shows ([`image_key`]). A result takes
    /// the thumbnails of exactly the images it carries and files them under
    /// its call id, so it never picks up another call's (calls may overlap).
    thumbs: Mutex<HashMap<String, Vec<Value>>>,
    /// The `done` payload, announced after the thread is saved.
    done: Mutex<Option<Map<String, Value>>>,
}

/// Fingerprint of a tool image: blake3 of its base64 payload.
fn image_key(img: &ImageData) -> String {
    blake3::hash(img.data_b64.as_bytes()).to_hex().to_string()
}

impl Shared {
    /// Hold `thumbs[i]` (when made) for `images[i]` until its result arrives.
    fn put_thumbs(&self, images: &[ImageData], thumbs: Vec<Option<Value>>) {
        let mut map = self.thumbs.lock();
        for (img, thumb) in images.iter().zip(thumbs) {
            if let Some(t) = thumb {
                map.entry(image_key(img)).or_default().push(t);
            }
        }
    }

    /// Take the held thumbnails of `images`, in order (images without one
    /// are skipped).
    fn take_thumbs(&self, images: &[ImageData]) -> Vec<Value> {
        if images.is_empty() {
            return Vec::new();
        }
        let mut map = self.thumbs.lock();
        images
            .iter()
            .filter_map(|img| match map.entry(image_key(img)) {
                Entry::Occupied(mut e) => {
                    let t = e.get_mut().pop();
                    if e.get().is_empty() {
                        e.remove();
                    }
                    t
                }
                Entry::Vacant(_) => None,
            })
            .collect()
    }
}

/// Releases the thread and announces `done {stop_reason: "error"}` if a run
/// task ends without reaching its normal end (a panic, or the runtime dropping
/// it), so the thread never stays `running` and the panel's spinner stops.
struct RunGuard {
    engine: Arc<Engine>,
    live: Arc<Live>,
    armed: bool,
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        tracing::warn!(thread = %self.live.id, "assistant run stopped unexpectedly");
        // Rest before releasing the thread: a run started right after must
        // not be marked idle by this one.
        rest(&self.engine, &self.live);
        self.live.end();
        let done = done_payload(&StopReason::Error, Some("the assistant stopped unexpectedly"));
        self.engine.emit(Event::Assistant { thread: self.live.id.clone(), event: "done".into(), data: done });
    }
}

async fn drive(engine: Arc<Engine>, p: Prepared) {
    let Prepared { live, cancel, mut doc, display, message, provider, opts, project } = p;
    let mut guard = RunGuard { engine: engine.clone(), live: live.clone(), armed: true };
    let shared = Arc::new(Shared { display: Mutex::new(display), ..Shared::default() });
    let sink = {
        let (engine, live, shared) = (engine.clone(), live.clone(), shared.clone());
        move |ev: AgentEvent| on_event(&engine, &live, &shared, ev)
    };
    let exec = Exec { engine: engine.clone(), caller: live.caller.clone(), shared: shared.clone() };
    let approver = Approve { live: live.clone() };
    let result = kaer_agent::run(provider.as_ref(), &mut doc.agent, message, &exec, &approver, &sink, opts, cancel).await;
    if let Err(e) = &result {
        tracing::warn!(thread = %live.id, error = %e, "assistant run failed");
        if shared.done.lock().is_none() {
            let msg = e.message().to_string();
            shared.display.lock().error(&msg);
            emit(&engine, &live.id, "error", json!({ "message": msg }));
            shared.display.lock().done(StopReason::Error.as_str(), Some(&msg));
            *shared.done.lock() = Some(done_payload(&StopReason::Error, Some(&msg)));
        }
    }
    {
        let mut d = shared.display.lock();
        d.settle();
        doc.messages = std::mem::take(&mut d.messages);
    }
    doc.updated_ms = now_ms();
    // The run is over: rest the session before the thread is released below,
    // so a run started right after is not marked idle by this one.
    rest(&engine, &live);
    // Save and release the thread under one store lock (see `assistant_thread`).
    let (e2, live2) = (engine.clone(), live.clone());
    let saved = tokio::task::spawn_blocking(move || {
        let _g = e2.assistant.store_lock.lock();
        let saved = if live2.is_deleted() { Ok(0) } else { store::save(&project, &doc) };
        live2.end();
        saved
    })
    .await;
    match saved {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => tracing::warn!(thread = %live.id, error = %e, "could not save the assistant thread"),
        Err(e) => {
            tracing::warn!(thread = %live.id, error = %e, "saving the assistant thread stopped");
            live.end();
        }
    }
    guard.armed = false;
    let done = shared.done.lock().take().unwrap_or_else(|| done_payload(&StopReason::Error, Some("the run stopped unexpectedly")));
    engine.emit(Event::Assistant { thread: live.id.clone(), event: "done".into(), data: done });
}

/// The run is over (done, error or cancelled): the thread's session goes idle
/// now, not after the idle sweep, so the app stops showing it as working.
fn rest(engine: &Engine, live: &Live) {
    if let Some(ev) = engine.sessions().rest(&live.caller.session) {
        engine.emit(ev);
    }
}

fn done_payload(stop: &StopReason, message: Option<&str>) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("stop_reason".into(), json!(stop.as_str()));
    m.insert("cancelled".into(), json!(*stop == StopReason::Cancelled));
    m.insert("message".into(), json!(message));
    m
}

fn emit(engine: &Engine, thread: &str, event: &str, data: Value) {
    let data = match data {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    engine.emit(Event::Assistant { thread: thread.to_string(), event: event.to_string(), data });
}

/// `(server, tool)` of an `ext call`, trimmed exactly as the `ext` handler
/// reads them (so the approval check and the call see the same server).
fn ext_target(name: &str, input: &Value) -> Option<(String, String)> {
    if name != "ext" || input.get("action").and_then(Value::as_str) != Some("call") {
        return None;
    }
    let field = |k: &str| input.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    Some((field("server")?, field("tool")?))
}

/// Status word of a finished call for the display.
fn result_status(is_error: bool, text: &str) -> &'static str {
    if !is_error {
        "done"
    } else if text.starts_with("The person declined") {
        "denied"
    } else if text == kaer_agent::agent::CANCELLED_TEXT {
        "cancelled"
    } else {
        "error"
    }
}

/// Map one run event to an `assistant` event and the display.
fn on_event(engine: &Engine, live: &Live, shared: &Shared, ev: AgentEvent) {
    let (kind, data) = match ev {
        AgentEvent::TextDelta { text, .. } => {
            shared.display.lock().delta(false, &text);
            ("text", json!({ "text": text }))
        }
        AgentEvent::ThinkingDelta { text, .. } => {
            shared.display.lock().delta(true, &text);
            ("thinking", json!({ "text": text }))
        }
        AgentEvent::ToolCall { id, name, input, .. } => {
            let summary = call_summary(&name, &input);
            let target = ext_target(&name, &input);
            shared.display.lock().tool_call(&id, &name, summary.clone(), input.clone(), target);
            ("tool_call", json!({ "call": id, "name": name, "summary": summary, "input": input }))
        }
        AgentEvent::ToolResult { id, name, is_error, text_preview, images, .. } => {
            let thumbs = shared.take_thumbs(&images);
            let status = result_status(is_error, &text_preview);
            shared.display.lock().tool_result(&id, status, &text_preview, thumbs.clone());
            ("tool_result", json!({ "call": id, "name": name, "is_error": is_error, "status": status, "text": text_preview, "images": thumbs }))
        }
        AgentEvent::Approval { id, name, input, reason, .. } => {
            let target = ext_target(&name, &input);
            // The waiter exists before anyone can see the event.
            live.waiter(&id, target.as_ref().map(|t| t.0.clone()));
            shared.display.lock().approval(&id);
            let (server, tool) = match target {
                Some((s, t)) => (Some(s), Some(t)),
                None => (None, None),
            };
            ("approval", json!({ "call": id, "name": name, "server": server, "tool": tool, "summary": reason, "input": input }))
        }
        AgentEvent::Usage { turn, total, .. } => ("usage", json!({ "turn": turn, "total": total })),
        AgentEvent::Superseded { .. } => {
            shared.display.lock().superseded();
            ("superseded", json!({}))
        }
        AgentEvent::Notice { message, .. } => ("notice", json!({ "message": message })),
        AgentEvent::Error { message, .. } => {
            shared.display.lock().error(&message);
            ("error", json!({ "message": message }))
        }
        AgentEvent::Done { stop_reason, message, .. } => {
            shared.display.lock().done(stop_reason.as_str(), message.as_deref());
            *shared.done.lock() = Some(done_payload(&stop_reason, message.as_deref()));
            return;
        }
    };
    emit(engine, &live.id, kind, data);
}

/// Runs catalog tools as the thread's Assistant session.
struct Exec {
    engine: Arc<Engine>,
    caller: Caller,
    shared: Arc<Shared>,
}

#[async_trait]
impl ToolExecutor for Exec {
    async fn call(&self, name: &str, input: Value, cancel: CancellationToken) -> kaer_agent::ToolOutput {
        let ext = ext_target(name, &input);
        let action = input.get("action").and_then(Value::as_str).map(str::to_string);
        let out = self.engine.call_with(&self.caller, name, input, CallOptions { cancel, progress: None }).await;
        let pics: Vec<ImageData> = out.images.iter().map(|img| ImageData::new(img.mime.clone(), img.base64())).collect();
        if !pics.is_empty() {
            let bytes: Vec<Vec<u8>> = out.images.iter().map(|i| i.bytes.clone()).collect();
            let thumbs = tokio::task::spawn_blocking(move || bytes.iter().map(|b| images::thumb_json(b)).collect::<Vec<Option<Value>>>()).await.unwrap_or_default();
            self.shared.put_thumbs(&pics, thumbs);
        }
        let text = cap_tool_text(name, action.as_deref(), ext.as_ref(), out.text.clone());
        let mut r = if out.is_error() { kaer_agent::ToolOutput::error(text) } else { kaer_agent::ToolOutput::text(text) };
        for img in pics {
            r = r.with_image(img);
        }
        r
    }

    /// Fails closed: only a call to a server the person trusted runs without asking.
    fn needs_approval(&self, name: &str, input: &Value) -> Option<String> {
        let (server, tool) = ext_target(name, input)?;
        match self.engine.ext.is_trusted(&server) {
            Some(true) => None,
            Some(false) => Some(format!("{server}/{tool} is an external tool on a server you have not trusted")),
            None => Some(format!("{server}/{tool} goes to an external server that is not set up")),
        }
    }

    /// Never cached per thread: `assistant_approve` answers `always` by
    /// trusting the server and allowing once, so this scope is never stored
    /// (and is distinct from the `ext:<server>` scope older threads may hold).
    fn approval_scope(&self, name: &str, input: &Value) -> String {
        match ext_target(name, input) {
            Some((server, _)) => format!("ext-server:{server}"),
            None => name.to_string(),
        }
    }
}

/// `text` cut to [`MAX_TOOL_TEXT`] bytes (at a line break when one is near the
/// end) plus a last line saying how much was cut and how to get the rest.
fn cap_tool_text(tool: &str, action: Option<&str>, ext: Option<&(String, String)>, text: String) -> String {
    if text.len() <= MAX_TOOL_TEXT {
        return text;
    }
    let mut cut = MAX_TOOL_TEXT;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    if let Some(nl) = text[..cut].rfind('\n').filter(|nl| *nl >= cut / 4 * 3) {
        cut = nl;
    }
    let total = text.chars().count();
    let left = total - text[..cut].chars().count();
    let how = match ext {
        Some((server, t)) => format!("{server}/{t} returned {total} chars; ask it for less (a narrower query or a smaller page)"),
        None => format!("for the rest, {}", narrower(tool, action)),
    };
    let unit = if left == 1 { "char" } else { "chars" };
    format!("{}\n… cut {left} {unit} of {total}; {how}", text[..cut].trim_end())
}

/// How to ask an engine tool for less.
fn narrower(tool: &str, action: Option<&str>) -> &'static str {
    match (tool, action.unwrap_or("")) {
        ("read", _) => "read one target (or targets) with a depth",
        ("history", _) => "pass a smaller limit",
        ("library", "list") => "list one kind (items, assets or palettes)",
        ("film", "audio_levels") => "pass from/to for a shorter range",
        ("skills", "file") => "read the skill's other files, or ask the person for the part you need",
        ("guide", _) => "read one topic",
        _ => "repeat the call with narrower arguments",
    }
}

/// Waits for `assistant_approve` (10 minutes, then deny).
struct Approve {
    live: Arc<Live>,
}

#[async_trait]
impl Approver for Approve {
    async fn approve(&self, call: &PendingCall) -> Approval {
        let server = ext_target(&call.name, &call.input).map(|t| t.0);
        let waiter = self.live.waiter(&call.id, server);
        let decision = match tokio::time::timeout(APPROVAL_TIMEOUT, waiter.wait()).await {
            Ok(d) => d,
            Err(_) => Approval::Deny("no answer within 10 minutes".into()),
        };
        self.live.drop_waiter(&call.id);
        decision
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::EngineOptions;

    fn engine_with_project() -> (tempfile::TempDir, Arc<Engine>, String) {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open(EngineOptions::isolated(dir.path())).unwrap();
        let (slug, _) = engine.workspace().create_project("Rooftop", kaer_core::ProjectSettings::default()).unwrap();
        (dir, engine, slug)
    }

    fn result(id: &str, images: Vec<ImageData>) -> AgentEvent {
        AgentEvent::ToolResult { thread: "th_t".into(), id: id.into(), name: "render".into(), is_error: false, text_preview: "ok".into(), images }
    }

    fn call(id: &str) -> AgentEvent {
        AgentEvent::ToolCall { thread: "th_t".into(), id: id.into(), name: "render".into(), input: json!({}) }
    }

    /// The `images` of the next `tool_result` event for `call`.
    fn result_images(rx: &mut tokio::sync::broadcast::Receiver<Event>, call: &str) -> Vec<Value> {
        while let Ok(ev) = rx.try_recv() {
            let v = serde_json::to_value(&ev).unwrap();
            if v["event"] == "tool_result" && v["call"] == call {
                return v["images"].as_array().cloned().unwrap_or_default();
            }
        }
        panic!("no tool_result for {call}");
    }

    #[test]
    fn tool_results_take_only_their_own_thumbnails() {
        let (_d, engine, slug) = engine_with_project();
        let live = engine.assistant.live_or_open(&engine, "th_t", &slug);
        let shared = Shared::default();
        let mut rx = engine.events().subscribe();
        let png = |v: u8| {
            let mut out = Vec::new();
            let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(8, 8, image::Rgb([v, v, v])));
            img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
            out
        };
        let (a, b) = (png(10), png(200));
        let pic = |bytes: &[u8]| ImageData::new("image/png", base64::engine::general_purpose::STANDARD.encode(bytes));
        on_event(&engine, &live, &shared, call("call_a"));
        on_event(&engine, &live, &shared, call("call_b"));
        // Call B's thumbnails are ready before call A (no images) reports.
        shared.put_thumbs(&[pic(&b)], vec![images::thumb_json(&b)]);
        on_event(&engine, &live, &shared, result("call_a", Vec::new()));
        assert!(result_images(&mut rx, "call_a").is_empty(), "call A took call B's thumbnail");
        // A third call reports an image of its own: only its thumbnail.
        on_event(&engine, &live, &shared, call("call_c"));
        shared.put_thumbs(&[pic(&a)], vec![images::thumb_json(&a)]);
        on_event(&engine, &live, &shared, result("call_c", vec![pic(&a)]));
        let c = result_images(&mut rx, "call_c");
        assert_eq!(c, vec![images::thumb_json(&a).unwrap()]);
        on_event(&engine, &live, &shared, result("call_b", vec![pic(&b)]));
        assert_eq!(result_images(&mut rx, "call_b"), vec![images::thumb_json(&b).unwrap()]);
        assert!(shared.thumbs.lock().is_empty(), "every thumbnail went to its own result");
    }

    #[test]
    fn a_thread_read_never_shows_an_idle_thread_without_its_reply() {
        let (_d, engine, slug) = engine_with_project();
        let project = engine.project(&slug).unwrap();
        let live = engine.assistant.live_or_open(&engine, "th_snap", &slug);
        let agent = Thread::new("th_snap", "mock", "mock", system_prompt(), tool_specs());
        let mut doc =
            ThreadDoc { id: "th_snap".into(), title: "asked".into(), project: slug.clone(), provider: "mock".into(), model: "mock".into(), created_ms: 1, updated_ms: 1, messages: Vec::new(), agent };
        store::save(&project, &doc).unwrap();
        live.begin().unwrap();
        // The run saves its reply and ends while a read is in flight (as `drive` does).
        let held = engine.assistant.store_lock.lock();
        let reader = {
            let engine = engine.clone();
            std::thread::spawn(move || engine.assistant_thread("th_snap").unwrap())
        };
        std::thread::sleep(Duration::from_millis(150));
        doc.title = "replied".into();
        store::save(&project, &doc).unwrap();
        live.end();
        drop(held);
        let t = reader.join().unwrap();
        assert_eq!((&t["running"], &t["title"]), (&json!(false), &json!("replied")), "{t}");
    }

    #[test]
    fn titles_and_targets() {
        assert_eq!(title_of("  \nMake the sky pink\nand more"), "Make the sky pink");
        assert_eq!(title_of(""), "Image");
        assert_eq!(title_of(&"x".repeat(100)).chars().count(), TITLE_CHARS);
        assert_eq!(ext_target("ext", &json!({"action": "call", "server": "a", "tool": "b"})), Some(("a".into(), "b".into())));
        assert_eq!(ext_target("ext", &json!({"action": "call", "server": " a\t", "tool": " b "})), Some(("a".into(), "b".into())));
        assert_eq!(ext_target("ext", &json!({"action": "call", "server": "  ", "tool": "b"})), None);
        assert_eq!(ext_target("ext", &json!({"action": "tools", "server": "a"})), None);
        assert_eq!(ext_target("edit", &json!({"action": "call"})), None);
        assert_eq!(result_status(true, "The person declined this tool call."), "denied");
        assert_eq!(result_status(true, kaer_agent::agent::CANCELLED_TEXT), "cancelled");
        assert_eq!(result_status(false, ""), "done");
    }

    #[test]
    fn huge_tool_text_is_cut_with_a_note() {
        assert_eq!(cap_tool_text("read", None, None, "rev 3 · ok".into()), "rev 3 · ok");
        let exact = "x".repeat(MAX_TOOL_TEXT);
        assert_eq!(cap_tool_text("read", None, None, exact.clone()), exact, "at the limit nothing is cut");

        let big: String = (0..4000).map(|i| format!("- node{i} rect [0,0 10×10]\n")).collect();
        let total = big.chars().count();
        let out = cap_tool_text("read", None, None, big.clone());
        assert!(out.len() <= MAX_TOOL_TEXT + 160, "{}", out.len());
        assert!(big.starts_with(out.lines().next().unwrap()));
        let last = out.lines().last().unwrap();
        assert!(last.starts_with("… cut ") && last.contains(&format!(" chars of {total}; ")) && last.contains("target"), "{last}");
        let kept = out.len() - last.len() - 1;
        assert!(out[..kept].ends_with("10×10]"), "cut at a line break");
        let left: usize = last.trim_start_matches("… cut ").split(' ').next().unwrap().parse().unwrap();
        assert_eq!(left, total - out[..kept].chars().count());

        // An external tool's text: multibyte characters are never split.
        let wide = "é".repeat(20_000);
        let target = ("img".to_string(), "gen".to_string());
        let out = cap_tool_text("ext", Some("call"), Some(&target), wide);
        assert!(out.len() <= MAX_TOOL_TEXT + 160);
        assert!(out.ends_with("img/gen returned 20000 chars; ask it for less (a narrower query or a smaller page)"), "{}", &out[out.len() - 120..]);
        assert!(cap_tool_text("film", Some("audio_levels"), None, "1\n".repeat(20_000)).ends_with("pass from/to for a shorter range"));
    }

    #[test]
    fn attachments_are_checked() {
        let bad = AssistantSend { text: "x".into(), images: vec![super::super::AssistantImage { mime: "image/tiff".into(), data: "AA==".into() }], ..Default::default() };
        assert_eq!(attachments(&bad).unwrap_err().at.as_deref(), Some("images[0].mime"));
        let bad = AssistantSend { text: "x".into(), images: vec![super::super::AssistantImage { mime: "image/png".into(), data: "!!".into() }], ..Default::default() };
        assert_eq!(attachments(&bad).unwrap_err().at.as_deref(), Some("images[0].data"));
        let junk = base64::engine::general_purpose::STANDARD.encode(b"not an image at all");
        let bad = AssistantSend { text: "x".into(), images: vec![super::super::AssistantImage { mime: "image/png".into(), data: junk }], ..Default::default() };
        assert_eq!(attachments(&bad).unwrap_err().at.as_deref(), Some("images[0].data"));
    }

    #[test]
    fn big_attachments_are_fitted_for_the_provider() {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(3136, 1568, image::Rgb([10, 20, 30])));
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        let req = AssistantSend { text: "x".into(), images: vec![super::super::AssistantImage { mime: "image/png".into(), data: b64 }], ..Default::default() };
        let (data, thumbs) = attachments(&req).unwrap();
        let bytes = base64::engine::general_purpose::STANDARD.decode(data[0].data_b64.as_bytes()).unwrap();
        let sent = image::load_from_memory(&bytes).unwrap();
        assert_eq!((sent.width(), sent.height()), (ATTACH_PX, ATTACH_PX / 2));
        assert_eq!(data[0].media_type, "image/jpeg");
        assert!(thumbs[0]["data"].as_str().unwrap().len() > 10);
    }
}
