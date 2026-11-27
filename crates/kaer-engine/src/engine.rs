//! The [`Engine`]: one per workspace. Every surface calls [`Engine::call`].
//! See docs/ENGINE.md.

use crate::args::Args;
use crate::caller::{Caller, CallerKind, PERSON_SESSION};
use crate::catalog;
use crate::events::{Event, EventBus};
use crate::output::ToolOutput;
use crate::projects::{ProjectState, SceneSlot};
use crate::sessions::Sessions;
use kaer_core::model::{now_ms, Scene};
use kaer_core::{KaerError, Result};
use kaer_export::JobManager;
use kaer_render::Renderer;
use kaer_skills::SkillRegistry;
use kaer_store::{ConfigDir, Settings, Workspace};
use parking_lot::{Mutex, RwLock};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use tokio_util::sync::CancellationToken;

/// Engine version (the crate version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How to open an engine.
#[derive(Clone, Debug)]
pub struct EngineOptions {
    /// Workspace root. Default: settings `workspace`, else `$KAER_STUDIO_HOME`, else `~/Kaer Studio`.
    pub workspace: Option<PathBuf>,
    /// Config dir. Default: `$KAER_STUDIO_CONFIG`, else the OS app-config dir.
    pub config: Option<PathBuf>,
    /// Load system fonts for text (false in tests: faster, text not drawn).
    pub fonts: bool,
    /// Connect the person's external MCP servers on [`Engine::start`].
    pub connections: bool,
    /// Export jobs running at once.
    pub max_jobs: usize,
}

impl Default for EngineOptions {
    fn default() -> Self {
        EngineOptions { workspace: None, config: None, fonts: true, connections: true, max_jobs: 2 }
    }
}

impl EngineOptions {
    /// Self-contained options for tests and demos: workspace in `dir/workspace`,
    /// config in `dir/config`, no system fonts, no external connections.
    pub fn isolated(dir: &std::path::Path) -> EngineOptions {
        EngineOptions {
            workspace: Some(dir.join("workspace")),
            config: Some(dir.join("config")),
            fonts: false,
            connections: false,
            max_jobs: 2,
        }
    }
}

/// What the person has open in the app. Agents start on it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Focus {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    pub frame: u32,
}

/// Progress reporter for long calls: `(0..=1, message)`.
pub type ProgressFn = Arc<dyn Fn(f64, &str) + Send + Sync>;

/// Per-call options.
#[derive(Clone, Default)]
pub struct CallOptions {
    /// Fires when the client cancels (MCP `notifications/cancelled`) or disconnects.
    pub cancel: CancellationToken,
    /// Progress for long calls (MCP `notifications/progress`).
    pub progress: Option<ProgressFn>,
}

/// What a handler gets: the engine, the caller and the call's cancel/progress.
pub struct Ctx<'a> {
    pub engine: &'a Arc<Engine>,
    pub caller: &'a Caller,
    pub cancel: CancellationToken,
    pub progress: Option<ProgressFn>,
}

impl Ctx<'_> {
    /// Report progress (no-op without a sink).
    pub fn progress(&self, fraction: f64, message: &str) {
        if let Some(p) = &self.progress {
            p(fraction.clamp(0.0, 1.0), message);
        }
    }

    /// `Err(cancelled)` once the client cancelled.
    pub fn check_cancelled(&self) -> Result<()> {
        if self.cancel.is_cancelled() {
            Err(KaerError::new(kaer_core::ErrorCode::Timeout, "cancelled by the client"))
        } else {
            Ok(())
        }
    }

    /// The caller's project (see [`Engine::resolve_project`]).
    pub fn project(&self, args: &Args) -> Result<Arc<ProjectState>> {
        self.engine.resolve_project(self.caller, args.str("project")?)
    }

    /// The caller's scene in `project` (see [`Engine::resolve_scene`]).
    pub fn scene(&self, project: &ProjectState, args: &Args) -> Result<(Arc<SceneSlot>, Arc<Scene>)> {
        self.engine.resolve_scene(self.caller, project, args.str("scene")?)
    }
}

/// The application: sessions, projects, tools, events, jobs, skills,
/// external MCP servers and the built-in assistant.
pub struct Engine {
    workspace: Workspace,
    config: ConfigDir,
    settings: RwLock<Settings>,
    projects: Mutex<HashMap<String, Arc<ProjectState>>>,
    renderer: OnceLock<Arc<Renderer>>,
    fonts: bool,
    connections: bool,
    jobs: Arc<JobManager>,
    skills: SkillRegistry,
    /// Serialises `skills.set_project(...)` + the operation that depends on it.
    pub(crate) skills_lock: Mutex<()>,
    sessions: Sessions,
    focus: RwLock<Focus>,
    events: EventBus,
    shutdown: CancellationToken,
    /// UI views: thumbnails, geometry and frame caches (crate::views).
    pub(crate) views: crate::views::ViewState,
    /// Paint engine caches (crate::tools::paint).
    pub(crate) paint: crate::tools::paint::PaintState,
    /// Review waiters (crate::tools::review).
    pub(crate) reviews: crate::tools::review::ReviewState,
    /// External MCP servers (crate::tools::ext).
    pub(crate) ext: crate::tools::ext::ExtState,
    /// Built-in assistant runs (crate::assistant).
    pub(crate) assistant: crate::assistant::AssistantState,
}

impl Engine {
    /// Open the engine: config dir, settings, workspace, job manager, skills.
    /// Fonts load on a background thread. Call [`Engine::start`] inside a tokio
    /// runtime to start background tasks and external connections.
    pub fn open(opts: EngineOptions) -> Result<Arc<Engine>> {
        let config = match &opts.config {
            Some(p) => ConfigDir::open(p.clone())?,
            None => ConfigDir::open_default()?,
        };
        let settings = config.load_settings().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "settings unreadable; using defaults");
            Settings::default()
        });
        let root = match (&opts.workspace, &settings.workspace) {
            (Some(p), _) => p.clone(),
            (None, Some(p)) => p.clone(),
            (None, None) => Workspace::default_root()?,
        };
        // Imports never read the server token (.kaer) or the config dir's keys.
        let private = kaer_store::assets::PrivateRoots::new([root.join(kaer_store::workspace::KAER_DIR), config.path().to_path_buf()]);
        let assets = kaer_store::AssetLimits::default().with_private(private);
        let workspace = Workspace::open_with(root, kaer_store::ProjectOptions { assets })?;
        let events = EventBus::new();
        let jobs = Arc::new(JobManager::new(opts.max_jobs.max(1)));
        {
            let ev = events.clone();
            jobs.subscribe(move |info| ev.emit(Event::Job(info.clone())));
        }
        let skills = SkillRegistry::new(config.skills_dir(), config.path().join("skills-state.json"));
        let ext = crate::tools::ext::ExtState::new(&config, &events);
        let engine = Arc::new(Engine {
            workspace,
            config,
            settings: RwLock::new(settings),
            projects: Mutex::new(HashMap::new()),
            renderer: OnceLock::new(),
            fonts: opts.fonts,
            connections: opts.connections,
            jobs,
            skills,
            skills_lock: Mutex::new(()),
            sessions: Sessions::new(),
            focus: RwLock::new(Focus::default()),
            events,
            shutdown: CancellationToken::new(),
            views: Default::default(),
            paint: Default::default(),
            reviews: Default::default(),
            ext,
            assistant: Default::default(),
        });
        // Warm the renderer (system fonts) off the caller's thread.
        if opts.fonts {
            let e = engine.clone();
            let _ = std::thread::Builder::new().name("kaer-fonts".into()).spawn(move || {
                let _ = e.renderer();
            });
        }
        // Start where the person left off.
        let recent = engine.settings.read().recent_projects.clone();
        if let Some(slug) = recent.iter().find(|s| engine.workspace.project_dir(s).map(|d| d.exists()).unwrap_or(false)) {
            engine.focus.write().project = Some(slug.clone());
        }
        Ok(engine)
    }

    /// Start background work: presence sweeps and external MCP connections.
    /// Needs a tokio runtime.
    pub async fn start(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let stop = self.shutdown.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(5));
            loop {
                tokio::select! {
                    _ = stop.cancelled() => break,
                    _ = tick.tick() => {
                        let Some(engine) = weak.upgrade() else { break };
                        for ev in engine.sessions.sweep(now_ms()) {
                            engine.events.emit(ev);
                        }
                    }
                }
            }
        });
        if self.connections {
            crate::tools::ext::start(self).await;
        }
    }

    /// Stop background work, external servers and assistant runs.
    pub async fn shutdown(self: &Arc<Self>) {
        self.shutdown.cancel();
        crate::assistant::shutdown(self);
        crate::tools::ext::shutdown(self).await;
    }

    // ---------------------------------------------------------------- accessors

    /// Engine version.
    pub fn version(&self) -> &'static str {
        VERSION
    }

    /// The workspace.
    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    /// The config dir.
    pub fn config(&self) -> &ConfigDir {
        &self.config
    }

    /// Event fan-out.
    pub fn events(&self) -> &EventBus {
        &self.events
    }

    /// Emit an event.
    pub fn emit(&self, event: Event) {
        self.events.emit(event);
    }

    /// Presence registry.
    pub fn sessions(&self) -> &Sessions {
        &self.sessions
    }

    /// Export job manager.
    pub fn jobs(&self) -> &Arc<JobManager> {
        &self.jobs
    }

    /// Skill registry (call `set_project` under [`Engine::skills_for`]).
    pub fn skills(&self) -> &SkillRegistry {
        &self.skills
    }

    /// Run `f` with the skill registry pointed at `project`'s skills folder.
    pub fn skills_for<R>(&self, project: Option<&ProjectState>, f: impl FnOnce(&SkillRegistry) -> R) -> R {
        let _g = self.skills_lock.lock();
        // The registry appends "skills/" to the project dir itself.
        self.skills.set_project(project.map(|p| p.dir()));
        f(&self.skills)
    }

    /// The shared renderer (loads system fonts on first use unless disabled).
    pub fn renderer(&self) -> Arc<Renderer> {
        self.renderer
            .get_or_init(|| Arc::new(if self.fonts { Renderer::new() } else { Renderer::without_fonts() }))
            .clone()
    }

    /// Engine-wide cancellation (fires on shutdown).
    pub fn shutdown_token(&self) -> CancellationToken {
        self.shutdown.clone()
    }

    // ---------------------------------------------------------------- settings

    /// Current settings.
    pub fn settings(&self) -> Settings {
        self.settings.read().clone()
    }

    /// Replace settings (validated by type), save and announce.
    pub fn save_settings(&self, settings: Settings) -> Result<Settings> {
        self.config.save_settings(&settings)?;
        *self.settings.write() = settings.clone();
        self.emit(Event::SettingsChanged {});
        Ok(settings)
    }

    /// Merge a JSON patch (objects merge recursively; `null` resets a key to its
    /// default) into the settings, validate, save, announce.
    pub fn patch_settings(&self, patch: &Value) -> Result<Settings> {
        let mut cur = serde_json::to_value(self.settings())?;
        merge_json(&mut cur, patch);
        let next: Settings = serde_json::from_value(cur)
            .map_err(|e| KaerError::invalid(format!("invalid settings: {e}")).with_hint("see GET /api/settings for the shape"))?;
        self.save_settings(next)
    }

    /// Which secrets are set (names only; values never leave the engine).
    pub fn secrets_status(&self) -> Result<Value> {
        let secrets = self.config.secrets()?;
        let mut out = serde_json::Map::new();
        for (k, v) in secrets {
            out.insert(k, Value::Bool(!v.is_empty()));
        }
        Ok(Value::Object(out))
    }

    /// Set (or with `None`/empty, remove) one secret, e.g. `anthropic_api_key`.
    pub fn set_secret(&self, name: &str, value: Option<&str>) -> Result<()> {
        if name.is_empty() || name.len() > 64 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
            return Err(KaerError::invalid("secret names are 1–64 chars of a-z, 0-9, _ and -").at("name"));
        }
        self.config.set_secret(name, value.filter(|v| !v.is_empty()))?;
        self.emit(Event::SettingsChanged {});
        Ok(())
    }

    /// A secret's value (engine-internal: provider keys).
    pub(crate) fn secret(&self, name: &str) -> Result<Option<String>> {
        self.config.secret(name)
    }

    /// The bearer token for the local server.
    pub fn token(&self) -> Result<String> {
        self.config.token()
    }

    /// Make a new bearer token.
    pub fn regenerate_token(&self) -> Result<String> {
        self.config.regenerate_token()
    }

    // ---------------------------------------------------------------- sessions & focus

    /// Start a session (MCP agent, assistant thread, CLI call). It starts on the
    /// person's focus. Emits `session joined`.
    pub fn open_session(&self, name: &str, kind: CallerKind, client: Option<String>) -> Caller {
        let (caller, event) = self.sessions.open(name, kind, client);
        let f = self.focus();
        self.sessions.set_context(&caller.session, f.project.as_deref(), f.scene.as_deref());
        self.emit(event);
        caller
    }

    /// End a session. Emits `session left`.
    pub fn end_session(&self, id: &str) {
        if let Some(ev) = self.sessions.end(id) {
            self.emit(ev);
        }
    }

    /// What the person has open.
    pub fn focus(&self) -> Focus {
        self.focus.read().clone()
    }

    /// Set the person's focus (`POST /api/focus`). Remembers the project as recent.
    pub fn set_focus(&self, project: Option<String>, scene: Option<String>, frame: Option<u32>) -> Result<Focus> {
        if let Some(p) = &project {
            self.project(p)?;
            self.remember_project(p);
        }
        let mut f = self.focus.write();
        if project != f.project {
            f.scene = None;
            f.frame = 0;
        }
        f.project = project.clone();
        if scene.is_some() {
            f.scene = scene;
        }
        if let Some(fr) = frame {
            f.frame = fr;
        }
        self.sessions.set_context(PERSON_SESSION, Some(f.project.as_deref().unwrap_or("")), Some(f.scene.as_deref().unwrap_or("")));
        Ok(f.clone())
    }

    /// An agent asks the UI to look at a project/scene/frame (`focus` event).
    pub fn request_focus(&self, by: &Caller, project: Option<String>, scene: Option<String>, frame: Option<u32>) {
        self.emit(Event::Focus { project, scene, frame, by: by.name.clone() });
    }

    fn remember_project(&self, slug: &str) {
        let mut s = self.settings.write();
        if s.recent_projects.first().map(String::as_str) == Some(slug) {
            return;
        }
        s.push_recent(slug);
        if let Err(e) = self.config.save_settings(&s) {
            tracing::warn!(error = %e, "could not save recent projects");
        }
    }

    // ---------------------------------------------------------------- projects & scenes

    /// An open project by slug (opened lazily and kept warm).
    pub fn project(&self, slug: &str) -> Result<Arc<ProjectState>> {
        if let Some(p) = self.projects.lock().get(slug) {
            return Ok(p.clone());
        }
        let store = self.workspace.open_project(slug)?;
        let mut g = self.projects.lock();
        let p = g.entry(slug.to_string()).or_insert_with(|| Arc::new(ProjectState::new(slug, store)));
        Ok(p.clone())
    }

    /// Register a project the caller just created (store already open).
    pub(crate) fn adopt_project(&self, slug: &str, store: Arc<kaer_store::Project>) -> Arc<ProjectState> {
        let p = Arc::new(ProjectState::new(slug, store));
        self.projects.lock().insert(slug.to_string(), p.clone());
        self.remember_project(slug);
        p
    }

    /// Close a project (before deleting or after it was renamed on disk).
    pub(crate) fn forget_project(&self, slug: &str) {
        self.projects.lock().remove(slug);
        self.sessions.forget_project(slug);
        let mut f = self.focus.write();
        if f.project.as_deref() == Some(slug) {
            *f = Focus::default();
        }
    }

    /// The project a call works on: `explicit` (slug, or exact name ignoring
    /// case) → the session's project → the person's focus → the most recent
    /// project → the most recently updated project. `not_found` with a hint when
    /// there is none yet.
    pub fn resolve_project(&self, caller: &Caller, explicit: Option<&str>) -> Result<Arc<ProjectState>> {
        if let Some(p) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
            return self.find_project(p).map_err(|e| e.at("project"));
        }
        let (sp, _) = self.sessions.context(&caller.session);
        let focus = self.focus().project;
        for slug in sp.iter().chain(focus.iter()) {
            if let Ok(p) = self.project(slug) {
                return Ok(p);
            }
        }
        let recent = self.settings.read().recent_projects.clone();
        for slug in &recent {
            if let Ok(p) = self.project(slug) {
                return Ok(p);
            }
        }
        let all = self.workspace.list_projects()?;
        match all.first() {
            Some(s) => self.project(&s.slug),
            None => Err(KaerError::not_found("there are no projects yet")
                .with_hint("create one: project {\"action\":\"create\",\"name\":\"My piece\",\"template\":\"painting\"}")),
        }
    }

    /// A project by slug or exact name (case-insensitive).
    pub fn find_project(&self, key: &str) -> Result<Arc<ProjectState>> {
        if kaer_store::workspace::valid_slug(key) {
            if let Ok(p) = self.project(key) {
                return Ok(p);
            }
        }
        let all = self.workspace.list_projects()?;
        let lower = key.to_lowercase();
        if let Some(s) = all.iter().find(|s| s.name.to_lowercase() == lower || s.id == key) {
            return self.project(&s.slug);
        }
        let slugs: Vec<&str> = all.iter().map(|s| s.slug.as_str()).collect();
        let mut err = KaerError::not_found(format!("no project \"{key}\""));
        err = match kaer_core::props::suggest(key, &slugs) {
            Some(s) => err.with_hint(format!("did you mean \"{s}\"?")),
            None if slugs.is_empty() => err.with_hint("there are no projects yet; create one with project {\"action\":\"create\",\"name\":\"…\"}"),
            None => err.with_hint(format!("projects: {}", slugs.join(", "))),
        };
        Err(err)
    }

    /// The scene a call works on in `project`: `explicit` (id, or exact name
    /// ignoring case) → the session's scene → the person's focus → the first
    /// scene in storyboard order. `not_found` with a hint when there is none.
    pub fn resolve_scene(&self, caller: &Caller, project: &ProjectState, explicit: Option<&str>) -> Result<(Arc<SceneSlot>, Arc<Scene>)> {
        if let Some(s) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
            let id = self.find_scene_id(project, s).map_err(|e| e.at("scene"))?;
            let slot = project.slot(&id)?;
            let doc = slot.get();
            return Ok((slot, doc));
        }
        let (sp, ss) = self.sessions.context(&caller.session);
        let f = self.focus();
        let mut candidates: Vec<String> = Vec::new();
        if sp.as_deref() == Some(project.slug.as_str()) {
            candidates.extend(ss);
        }
        if f.project.as_deref() == Some(project.slug.as_str()) {
            candidates.extend(f.scene);
        }
        for id in candidates {
            if let Ok(slot) = project.slot(&id) {
                let doc = slot.get();
                return Ok((slot, doc));
            }
        }
        let scenes = project.store.scenes()?;
        match scenes.first() {
            Some(info) => {
                let slot = project.slot(&info.id)?;
                let doc = slot.get();
                Ok((slot, doc))
            }
            None => Err(KaerError::not_found(format!("project \"{}\" has no scenes", project.slug))
                .with_hint("create one: scene {\"action\":\"create\",\"name\":\"Shot 1\",\"kind\":\"shot\"}")),
        }
    }

    /// A live scene id by id or exact name (case-insensitive).
    pub fn find_scene_id(&self, project: &ProjectState, key: &str) -> Result<String> {
        let scenes = project.store.scenes()?;
        if let Some(s) = scenes.iter().find(|s| s.id == key) {
            return Ok(s.id.clone());
        }
        let lower = key.to_lowercase();
        let by_name: Vec<&kaer_store::SceneInfo> = scenes.iter().filter(|s| s.name.to_lowercase() == lower).collect();
        if by_name.len() == 1 {
            return Ok(by_name[0].id.clone());
        }
        let ids: Vec<&str> = scenes.iter().map(|s| s.id.as_str()).collect();
        let mut err = KaerError::not_found(format!("no scene \"{key}\" in project \"{}\"", project.slug));
        err = match kaer_core::props::suggest(key, &ids) {
            Some(s) => err.with_hint(format!("did you mean \"{s}\"?")),
            None if ids.is_empty() => err.with_hint("the project has no scenes yet; create one with scene {\"action\":\"create\"}"),
            None => err.with_hint(format!("scenes: {}", ids.join(", "))),
        };
        Err(err)
    }

    // ---------------------------------------------------------------- tool calls

    /// Call a tool. Validates the arguments against the catalog schema, runs the
    /// handler on a blocking thread, marks the caller active, never panics.
    pub async fn call(self: &Arc<Self>, caller: &Caller, tool: &str, args: Value) -> ToolOutput {
        self.call_with(caller, tool, args, CallOptions::default()).await
    }

    /// [`Engine::call`] with cancel/progress.
    pub async fn call_with(self: &Arc<Self>, caller: &Caller, tool: &str, args: Value, opts: CallOptions) -> ToolOutput {
        let (name, args) = match self.prepare(caller, tool, args) {
            Ok(v) => v,
            Err(e) => return ToolOutput::error(e),
        };
        let engine = self.clone();
        let caller = caller.clone();
        match tokio::task::spawn_blocking(move || engine.run_handler(&caller, name, args, opts)).await {
            Ok(out) => out,
            Err(e) => ToolOutput::error(KaerError::internal(format!("tool {name} stopped unexpectedly: {e}"))),
        }
    }

    /// Call a tool on the current thread (CLI, tests, other blocking contexts).
    pub fn call_blocking(self: &Arc<Self>, caller: &Caller, tool: &str, args: Value) -> ToolOutput {
        match self.prepare(caller, tool, args) {
            Ok((name, args)) => self.run_handler(caller, name, args, CallOptions::default()),
            Err(e) => ToolOutput::error(e),
        }
    }

    fn prepare(&self, caller: &Caller, tool: &str, args: Value) -> Result<(&'static str, Args)> {
        let def = catalog::find_tool(tool)?;
        let action = args.get("action").and_then(Value::as_str);
        match action.filter(|a| is_person_action(&def.name, a)) {
            // Person-only actions are not in the agent-facing schema; their
            // handlers validate the arguments themselves.
            Some(a) => caller.require_person(&format!("{} {a}", def.name))?,
            None => def.check(&args)?,
        }
        let name = catalog::TOOL_NAMES.iter().copied().find(|n| *n == def.name).unwrap_or("guide");
        let args = Args::new(args)?;
        if let Some(ev) = self.sessions.touch(&caller.session, Some(activity_line(name, &args, &self.sessions, caller))) {
            self.emit(ev);
        }
        Ok((name, args))
    }

    fn run_handler(self: &Arc<Self>, caller: &Caller, name: &'static str, args: Args, opts: CallOptions) -> ToolOutput {
        let ctx = Ctx { engine: self, caller, cancel: opts.cancel, progress: opts.progress };
        let handler = crate::tools::handler(name);
        match std::panic::catch_unwind(AssertUnwindSafe(|| handler(&ctx, &args))) {
            Ok(Ok(out)) => out,
            Ok(Err(e)) => ToolOutput::error(e),
            Err(panic) => {
                let msg = panic
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown panic".into());
                tracing::error!(tool = name, panic = %msg, "tool handler panicked");
                ToolOutput::error(KaerError::internal(format!("{name} failed unexpectedly: {msg}"))
                    .with_hint("this is a bug in Kaer Studio; try a smaller request or report it"))
            }
        }
    }

    // ---------------------------------------------------------------- state

    /// `GET /api/state`: version, workspace, projects, focus, sessions, ffmpeg,
    /// fonts, settings (no secrets), connections and recent jobs.
    pub fn state(&self) -> Result<Value> {
        let projects = self.workspace.list_projects()?;
        let ffmpeg = kaer_export::ffmpeg::locate(self.settings.read().rendering.ffmpeg_path.as_deref());
        let ffmpeg = ffmpeg.map(|p| json!({ "path": p.display().to_string() })).unwrap_or(Value::Null);
        Ok(json!({
            "version": VERSION,
            "workspace": self.workspace.root().display().to_string(),
            "config": self.config.path().display().to_string(),
            "projects": projects,
            "focus": self.focus(),
            "sessions": self.sessions.list(),
            "ffmpeg": ffmpeg,
            "fonts": self.renderer.get().map(|r| r.font_count()),
            "settings": self.settings(),
            "connections": crate::tools::ext::snapshot(self),
            "jobs": self.jobs.list().into_iter().take(20).collect::<Vec<_>>(),
        }))
    }
}

/// Tool actions only the person may call (the UI). They are not in the
/// agent-facing catalog; agents calling them get `denied`.
pub const PERSON_ACTIONS: &[(&str, &[&str])] = &[
    ("project", &["delete"]),
    ("review", &["decide", "comment", "resolve", "delete_comment"]),
    ("skills", &["update", "delete", "enable", "disable", "copy", "import"]),
    ("ext", &["add", "update", "remove", "enable", "disable", "restart", "import", "trust", "untrust", "log"]),
];

/// True when `tool {action}` is person-only.
pub fn is_person_action(tool: &str, action: &str) -> bool {
    PERSON_ACTIONS.iter().any(|(t, actions)| *t == tool && actions.contains(&action))
}

/// "editing shot-03", "rendering shot-01", "browsing projects".
fn activity_line(tool: &str, args: &Args, sessions: &Sessions, caller: &Caller) -> String {
    let verb = match tool {
        "edit" => "editing",
        "draw" => "drawing",
        "paint" => "painting",
        "animate" => "animating",
        "render" => "rendering",
        "read" => "reading",
        "export" => "exporting",
        "history" => "checking history",
        "review" => review_activity(args),
        "library" => "using the library",
        "scene" => "arranging scenes",
        "project" => "managing projects",
        "skills" => "reading skills",
        "guide" => "reading the guide",
        "ext" => "using external tools",
        "film" => "editing the film",
        "job" => "watching jobs",
        other => other,
    };
    let scene_tools = ["edit", "draw", "paint", "animate", "render", "read"];
    if scene_tools.contains(&tool) {
        let scene = args.str("scene").ok().flatten().map(str::to_string).or_else(|| sessions.context(&caller.session).1);
        if let Some(s) = scene {
            return format!("{verb} {s}");
        }
    }
    verb.to_string()
}

/// What a `review` call is doing, by action (`request` when none is given).
fn review_activity(args: &Args) -> &'static str {
    match args.action("request").unwrap_or("request") {
        "request" => "requesting a review",
        "list" => "reading reviews",
        "get" => "reading a review",
        "comments" => "reading review comments",
        "decide" => "deciding a review",
        "comment" => "commenting on a review",
        "resolve" => "resolving a review comment",
        "delete_comment" => "deleting a review comment",
        _ => "reviewing",
    }
}

/// Merge `patch` into `base`: objects merge recursively, other values replace,
/// `null` removes the key (serde defaults then apply).
pub fn merge_json(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                if v.is_null() {
                    b.remove(k);
                } else {
                    merge_json(b.entry(k.clone()).or_insert(Value::Null), v);
                }
            }
        }
        (b, p) => *b = p.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_json_recursive() {
        let mut a = json!({"assistant": {"model": "x", "effort": "high"}, "theme": "light"});
        merge_json(&mut a, &json!({"assistant": {"effort": "low"}, "theme": null}));
        assert_eq!(a, json!({"assistant": {"model": "x", "effort": "low"}}));
    }
}
