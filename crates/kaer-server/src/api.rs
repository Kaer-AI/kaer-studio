//! `/api/*` JSON routes: tool calls, state, focus, stage views, settings,
//! secrets, the token, connect info, uploads, reveal and the assistant.

use crate::auth::{session_cookie, Auth};
use crate::reply::{self, blocking, Query};
use crate::state::Shared;
use axum::body::Body;
use axum::extract::{Path, RawQuery, State};
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::Extension;
use kaer_engine::{AssistantSend, CallOptions, Caller};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

/// `/api/call` and `/mcp` bodies.
pub(crate) const CALL_LIMIT: usize = 32 * 1024 * 1024;
/// `/api/upload` bodies.
pub(crate) const UPLOAD_LIMIT: usize = 512 * 1024 * 1024;
/// Small JSON bodies (settings, focus, assistant).
const SMALL_LIMIT: usize = 8 * 1024 * 1024;

type R = reply::HttpResult<Response>;

fn done(r: R) -> Response {
    r.unwrap_or_else(IntoResponse::into_response)
}

fn need_person(auth: Auth, what: &str) -> reply::HttpResult<()> {
    if auth.is_person() {
        Ok(())
    } else {
        Err(reply::person_only(what).into())
    }
}

/// The script-caller name: `X-Kaer-Agent`, else "CLI".
fn agent_name(headers: &HeaderMap) -> String {
    let raw = headers.get(kaer_mcp::AGENT_HEADER).and_then(|v| v.to_str().ok()).map(str::trim).unwrap_or("");
    if raw.is_empty() {
        "CLI".to_string()
    } else {
        kaer_engine::mcp::display_name(raw)
    }
}

// ───────────────────────────── tools ─────────────────────────────

/// `POST /api/call/:tool` — the person (cookie) or a script caller (bearer).
/// Tool errors are `200 {ok:false}`; bad JSON is `400`.
pub(crate) async fn call(
    State(s): State<Arc<Shared>>,
    Extension(auth): Extension<Auth>,
    Path(tool): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    done(async {
        let bytes = reply::read_body(&headers, body, CALL_LIMIT).await?;
        let args = reply::parse_json(&bytes)?;
        // A script call keeps its session busy (never swept as idle) until it ends.
        let script = if auth.is_person() { None } else { Some(s.cli_begin(&agent_name(&headers))) };
        let caller = script.as_ref().map(|c| c.caller.clone()).unwrap_or_else(Caller::person);
        // Cancel the call when the client goes away or the server stops.
        let cancel = s.stop.child_token();
        let _guard = cancel.clone().drop_guard();
        let out = s.engine.call_with(&caller, &tool, args, CallOptions { cancel, progress: None }).await;
        Ok(reply::json_ok(&out.to_http_json()))
    }
    .await)
}

// ───────────────────────────── state & focus ─────────────────────────────

/// `GET /api/state`.
pub(crate) async fn state(State(s): State<Arc<Shared>>) -> Response {
    let engine = s.engine.clone();
    match blocking(move || engine.state()).await {
        Ok(v) => reply::json_ok(&v),
        Err(e) => reply::error(e),
    }
}

/// `GET /api/focus`.
pub(crate) async fn get_focus(State(s): State<Arc<Shared>>) -> Response {
    reply::json_ok(&s.engine.focus())
}

#[derive(Deserialize)]
struct FocusBody {
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    scene: Option<String>,
    #[serde(default)]
    frame: Option<u32>,
}

/// `POST /api/focus {project, scene, frame}` (person only).
pub(crate) async fn set_focus(State(s): State<Arc<Shared>>, Extension(auth): Extension<Auth>, headers: HeaderMap, body: Body) -> Response {
    done(async {
        need_person(auth, "setting the app's focus")?;
        let bytes = reply::read_body(&headers, body, SMALL_LIMIT).await?;
        let f: FocusBody = reply::parse_as(&bytes, "{\"project\":\"slug\",\"scene\":\"id\",\"frame\":0}")?;
        let engine = s.engine.clone();
        let project = f.project.filter(|p| !p.is_empty());
        let scene = f.scene.filter(|p| !p.is_empty());
        let focus = blocking(move || engine.set_focus(project, scene, f.frame)).await.map_err(reply::error)?;
        Ok(reply::json_ok(&focus))
    }
    .await)
}

// ───────────────────────────── stage views ─────────────────────────────

/// `camera` (default true): `false` asks for the layout view (no camera).
fn camera_param(q: &Query) -> reply::HttpResult<bool> {
    match q.get("camera").map(str::trim) {
        None | Some("true") | Some("1") => Ok(true),
        Some("false") | Some("0") => Ok(false),
        Some(other) => Err(reply::error_with(
            axum::http::StatusCode::BAD_REQUEST,
            kaer_core::KaerError::invalid(format!("query parameter \"camera\" must be true or false, got \"{other}\""))
                .at("camera")
                .with_hint("camera=false gives the layout view (no camera); omit it for the camera view"),
        )
        .into()),
    }
}

/// `GET /api/scene?project&scene&frame&camera` (`camera=false`: layout view).
pub(crate) async fn scene(State(s): State<Arc<Shared>>, RawQuery(q): RawQuery) -> Response {
    done(async {
        let q = Query::parse(q.as_deref());
        let (project, scene) = (q.req("project")?.to_string(), q.req("scene")?.to_string());
        let frame = q.num::<u32>("frame")?.unwrap_or(0);
        let camera = camera_param(&q)?;
        let engine = s.engine.clone();
        let v = blocking(move || engine.scene_view_with(&project, &scene, frame, camera)).await.map_err(reply::error)?;
        Ok(reply::json_ok(&v))
    }
    .await)
}

/// `GET /api/frames?project&scene&from&to&camera` → `{frames: [svg…]}` (`camera=false`: layout frames).
pub(crate) async fn frames(State(s): State<Arc<Shared>>, RawQuery(q): RawQuery) -> Response {
    done(async {
        let q = Query::parse(q.as_deref());
        let (project, scene) = (q.req("project")?.to_string(), q.req("scene")?.to_string());
        let from = q.num::<u32>("from")?.unwrap_or(0);
        let to = q.num::<u32>("to")?.unwrap_or(from);
        let camera = camera_param(&q)?;
        let engine = s.engine.clone();
        let frames = blocking(move || engine.frames_with(&project, &scene, from, to, camera)).await.map_err(reply::error)?;
        Ok(reply::json_ok(&json!({ "frames": frames })))
    }
    .await)
}

/// `GET /api/sample?project&scene&frame&x&y` → `{color}`.
pub(crate) async fn sample(State(s): State<Arc<Shared>>, RawQuery(q): RawQuery) -> Response {
    done(async {
        let q = Query::parse(q.as_deref());
        let (project, scene) = (q.req("project")?.to_string(), q.req("scene")?.to_string());
        let frame = q.num::<u32>("frame")?.unwrap_or(0);
        let (x, y) = (q.req_num::<f64>("x")?, q.req_num::<f64>("y")?);
        let engine = s.engine.clone();
        let color = blocking(move || engine.sample_color(&project, &scene, frame, x, y)).await.map_err(reply::error)?;
        Ok(reply::json_ok(&json!({ "color": color })))
    }
    .await)
}

/// `GET /api/activity?project&limit&before`.
pub(crate) async fn activity(State(s): State<Arc<Shared>>, RawQuery(q): RawQuery) -> Response {
    done(async {
        let q = Query::parse(q.as_deref());
        let project = q.get("project").map(str::to_string);
        let limit = q.num::<usize>("limit")?.unwrap_or(50).clamp(1, 500);
        let before = q.num::<i64>("before")?;
        let engine = s.engine.clone();
        let v = blocking(move || engine.activity(project.as_deref(), limit, before)).await.map_err(reply::error)?;
        Ok(reply::json_ok(&v))
    }
    .await)
}

// ───────────────────────────── uploads & reveal ─────────────────────────────

/// `POST /api/upload?project&name` (raw body ≤ 512 MB; person only) → asset meta.
pub(crate) async fn upload(
    State(s): State<Arc<Shared>>,
    Extension(auth): Extension<Auth>,
    RawQuery(q): RawQuery,
    headers: HeaderMap,
    body: Body,
) -> Response {
    done(async {
        need_person(auth, "uploading files")?;
        let q = Query::parse(q.as_deref());
        let project = q.req("project")?.to_string();
        let name = q.get("name").unwrap_or("upload").to_string();
        let bytes = reply::read_body(&headers, body, UPLOAD_LIMIT).await?;
        let engine = s.engine.clone();
        let meta = blocking(move || engine.upload(&project, &name, &bytes)).await.map_err(reply::error)?;
        Ok(reply::json_ok(&meta))
    }
    .await)
}

#[derive(Deserialize)]
struct PathBody {
    path: String,
}

/// `POST /api/reveal {path}` (person only).
pub(crate) async fn reveal(State(s): State<Arc<Shared>>, Extension(auth): Extension<Auth>, headers: HeaderMap, body: Body) -> Response {
    done(async {
        need_person(auth, "revealing files")?;
        let bytes = reply::read_body(&headers, body, SMALL_LIMIT).await?;
        let b: PathBody = reply::parse_as(&bytes, "{\"path\":\"/abs/path\"}")?;
        let engine = s.engine.clone();
        blocking(move || engine.reveal(&b.path)).await.map_err(reply::error)?;
        Ok(reply::ok())
    }
    .await)
}

// ───────────────────────────── settings, secrets, token, connect ─────────────────────────────

/// `GET /api/settings`.
pub(crate) async fn get_settings(State(s): State<Arc<Shared>>) -> Response {
    reply::json_ok(&s.engine.settings())
}

/// `POST /api/settings` — deep-merge a patch (person only) → the new settings.
pub(crate) async fn patch_settings(State(s): State<Arc<Shared>>, Extension(auth): Extension<Auth>, headers: HeaderMap, body: Body) -> Response {
    done(async {
        need_person(auth, "changing settings")?;
        let bytes = reply::read_body(&headers, body, SMALL_LIMIT).await?;
        let patch = reply::parse_json(&bytes)?;
        let engine = s.engine.clone();
        let next = blocking(move || engine.patch_settings(&patch)).await.map_err(reply::error)?;
        Ok(reply::json_ok(&next))
    }
    .await)
}

/// `GET /api/secrets` → `{secrets: {name: true}}` (person only; values never leave the engine).
pub(crate) async fn get_secrets(State(s): State<Arc<Shared>>, Extension(auth): Extension<Auth>) -> Response {
    done(async {
        need_person(auth, "reading which secrets are set")?;
        let engine = s.engine.clone();
        let v = blocking(move || engine.secrets_status()).await.map_err(reply::error)?;
        Ok(reply::json_ok(&json!({ "secrets": v })))
    }
    .await)
}

#[derive(Deserialize)]
struct SecretBody {
    name: String,
    #[serde(default)]
    value: Option<String>,
}

/// `POST /api/secrets {name, value|null}` (person only).
pub(crate) async fn set_secret(State(s): State<Arc<Shared>>, Extension(auth): Extension<Auth>, headers: HeaderMap, body: Body) -> Response {
    done(async {
        need_person(auth, "changing secrets")?;
        let bytes = reply::read_body(&headers, body, SMALL_LIMIT).await?;
        let b: SecretBody = reply::parse_as(&bytes, "{\"name\":\"anthropic_api_key\",\"value\":\"…\"}")?;
        let engine = s.engine.clone();
        blocking(move || engine.set_secret(&b.name, b.value.as_deref())).await.map_err(reply::error)?;
        Ok(reply::ok())
    }
    .await)
}

/// `POST /api/token/regenerate` → `{token}` plus a fresh session cookie (person only).
pub(crate) async fn regenerate_token(State(s): State<Arc<Shared>>, Extension(auth): Extension<Auth>) -> Response {
    done(async {
        need_person(auth, "regenerating the token")?;
        let shared = s.clone();
        let token = blocking(move || shared.regenerate_token()).await.map_err(reply::error)?;
        let mut resp = reply::json_ok(&json!({ "token": token }));
        resp.headers_mut().insert(header::SET_COOKIE, session_cookie(s.port, &s.session_secret()));
        Ok(resp)
    }
    .await)
}

/// `GET /api/connect` → `{url, port, mcp_url, token, stdio}` (person only).
pub(crate) async fn connect(State(s): State<Arc<Shared>>, Extension(auth): Extension<Auth>) -> Response {
    done(async {
        need_person(auth, "reading the connection token")?;
        let url = s.url();
        Ok(reply::json_ok(&json!({
            "url": url,
            "port": s.port,
            "mcp_url": format!("{url}/mcp"),
            "token": s.token(),
            "stdio": "kaer-studio mcp",
        })))
    }
    .await)
}

// ───────────────────────────── assistant ─────────────────────────────

/// `GET /api/assistant/threads?project`.
pub(crate) async fn assistant_threads(State(s): State<Arc<Shared>>, Extension(auth): Extension<Auth>, RawQuery(q): RawQuery) -> Response {
    done(async {
        need_person(auth, "using the built-in assistant")?;
        let project = Query::parse(q.as_deref()).get("project").map(str::to_string);
        let engine = s.engine.clone();
        let v = blocking(move || engine.assistant_threads(project.as_deref())).await.map_err(reply::error)?;
        Ok(reply::json_ok(&v))
    }
    .await)
}

/// `GET /api/assistant/threads/:id`.
pub(crate) async fn assistant_thread(State(s): State<Arc<Shared>>, Extension(auth): Extension<Auth>, Path(id): Path<String>) -> Response {
    done(async {
        need_person(auth, "using the built-in assistant")?;
        let engine = s.engine.clone();
        let v = blocking(move || engine.assistant_thread(&id)).await.map_err(reply::error)?;
        Ok(reply::json_ok(&v))
    }
    .await)
}

/// `DELETE /api/assistant/threads/:id`.
pub(crate) async fn assistant_delete(State(s): State<Arc<Shared>>, Extension(auth): Extension<Auth>, Path(id): Path<String>) -> Response {
    done(async {
        need_person(auth, "using the built-in assistant")?;
        let engine = s.engine.clone();
        blocking(move || engine.assistant_delete(&id)).await.map_err(reply::error)?;
        Ok(reply::ok())
    }
    .await)
}

/// `POST /api/assistant/send {thread?, project, scene, text, images?, selection?}` → `{thread}`.
pub(crate) async fn assistant_send(State(s): State<Arc<Shared>>, Extension(auth): Extension<Auth>, headers: HeaderMap, body: Body) -> Response {
    done(async {
        need_person(auth, "using the built-in assistant")?;
        let bytes = reply::read_body(&headers, body, CALL_LIMIT).await?;
        let req: AssistantSend = reply::parse_as(&bytes, "{\"project\":\"slug\",\"text\":\"…\"}")?;
        let thread = s.engine.assistant_send(req).await.map_err(reply::error)?;
        Ok(reply::json_ok(&json!({ "thread": thread })))
    }
    .await)
}

#[derive(Deserialize)]
struct ThreadBody {
    thread: String,
}

/// `POST /api/assistant/cancel {thread}`.
pub(crate) async fn assistant_cancel(State(s): State<Arc<Shared>>, Extension(auth): Extension<Auth>, headers: HeaderMap, body: Body) -> Response {
    done(async {
        need_person(auth, "using the built-in assistant")?;
        let bytes = reply::read_body(&headers, body, SMALL_LIMIT).await?;
        let b: ThreadBody = reply::parse_as(&bytes, "{\"thread\":\"id\"}")?;
        s.engine.assistant_cancel(&b.thread).map_err(reply::error)?;
        Ok(reply::ok())
    }
    .await)
}

#[derive(Deserialize)]
struct ApproveBody {
    thread: String,
    call: String,
    decision: String,
}

/// `POST /api/assistant/approve {thread, call, decision: allow|always|deny}`.
pub(crate) async fn assistant_approve(State(s): State<Arc<Shared>>, Extension(auth): Extension<Auth>, headers: HeaderMap, body: Body) -> Response {
    done(async {
        need_person(auth, "using the built-in assistant")?;
        let bytes = reply::read_body(&headers, body, SMALL_LIMIT).await?;
        let b: ApproveBody = reply::parse_as(&bytes, "{\"thread\":\"id\",\"call\":\"id\",\"decision\":\"allow\"}")?;
        let engine = s.engine.clone();
        blocking(move || engine.assistant_approve(&b.thread, &b.call, &b.decision)).await.map_err(reply::error)?;
        Ok(reply::ok())
    }
    .await)
}

/// Unknown `/api/*` path.
pub(crate) fn unknown_api(path: &str) -> Response {
    reply::error(
        kaer_core::KaerError::not_found(format!("no API route {path}")).with_hint("see docs/ARCHITECTURE.md (HTTP API) for the routes"),
    )
}
