//! Presence and per-session context. Every caller has a session: the person
//! (fixed id `person`), one per MCP agent, one per assistant thread, one per
//! CLI call. See docs/ENGINE.md (Callers and sessions).

use crate::caller::{Caller, CallerKind, SessionId, PERSON_NAME, PERSON_SESSION};
use crate::events::Event;
use indexmap::IndexMap;
use kaer_core::model::now_ms;
use parking_lot::Mutex;
use serde::Serialize;

/// Agent colours (docs/DESIGN.md). The first is the built-in assistant's;
/// MCP agents and CLI calls take the others in order of arrival.
pub const AGENT_COLORS: [&str; 6] = ["#0b9d89", "#d97706", "#7c3aed", "#2563eb", "#e11d48", "#65a30d"];

/// Longest thread title in an assistant session's name.
pub const THREAD_NAME_CHARS: usize = 32;

/// Without a call for this long an active session becomes idle.
pub const IDLE_AFTER_MS: i64 = 30_000;

/// Sessions that left are listed for this long, then forgotten.
pub const FORGET_LEFT_AFTER_MS: i64 = 120_000;

/// Presence state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Joined,
    Active,
    Idle,
    Left,
}

impl SessionState {
    /// `joined`, `active`, `idle`, `left`.
    pub fn as_str(self) -> &'static str {
        match self {
            SessionState::Joined => "joined",
            SessionState::Active => "active",
            SessionState::Idle => "idle",
            SessionState::Left => "left",
        }
    }
}

/// One session (presence chip + context).
#[derive(Clone, Debug, Serialize)]
pub struct Session {
    pub id: SessionId,
    pub name: String,
    pub kind: CallerKind,
    /// Agent colour; `None` for the person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub state: SessionState,
    /// What it is doing ("editing shot-03").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    /// Current project slug.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Current scene id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    /// Client name/version ("claude-code 2.1").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    /// The assistant thread this session runs (assistant sessions).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    pub joined_ms: i64,
    pub last_seen_ms: i64,
    /// Tool calls made.
    pub calls: u64,
}

impl Session {
    /// The presence event for this session.
    pub fn event(&self) -> Event {
        Event::Session {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: self.kind.as_str().to_string(),
            state: self.state.as_str().to_string(),
            activity: self.activity.clone(),
            color: self.color.clone(),
            project: self.project.clone(),
            scene: self.scene.clone(),
            thread: self.thread.clone(),
        }
    }

    /// The caller identity of this session.
    pub fn caller(&self) -> Caller {
        Caller { session: self.id.clone(), name: self.name.clone(), kind: self.kind }
    }
}

struct Inner {
    map: IndexMap<SessionId, Session>,
    next_color: usize,
}

/// The session registry. Methods return the events to emit (the engine emits them).
pub struct Sessions {
    inner: Mutex<Inner>,
}

impl Default for Sessions {
    fn default() -> Self {
        Self::new()
    }
}

impl Sessions {
    /// A registry holding only the person's session.
    pub fn new() -> Sessions {
        let now = now_ms();
        let mut map = IndexMap::new();
        map.insert(
            PERSON_SESSION.to_string(),
            Session {
                id: PERSON_SESSION.to_string(),
                name: PERSON_NAME.to_string(),
                kind: CallerKind::Person,
                color: None,
                state: SessionState::Idle,
                activity: None,
                project: None,
                scene: None,
                client: None,
                thread: None,
                joined_ms: now,
                last_seen_ms: now,
                calls: 0,
            },
        );
        Sessions { inner: Mutex::new(Inner { map, next_color: 0 }) }
    }

    /// Start a session. The assistant always gets the first colour; agents and
    /// CLI calls take the others in turn. `name` is made unique among live
    /// agent sessions only when it would clash ("Claude Code 2").
    /// Returns the caller and the `joined` event.
    pub fn open(&self, name: &str, kind: CallerKind, client: Option<String>) -> (Caller, Event) {
        let mut g = self.inner.lock();
        let id = loop {
            let id = random_session_id();
            if !g.map.contains_key(&id) {
                break id;
            }
        };
        let base = if name.trim().is_empty() { default_name(kind) } else { name.trim() };
        let mut display = base.to_string();
        if kind == CallerKind::Agent {
            let mut n = 2;
            while g.map.values().any(|s| s.state != SessionState::Left && s.kind == CallerKind::Agent && s.name == display) {
                display = format!("{base} {n}");
                n += 1;
            }
        }
        let color = match kind {
            CallerKind::Person => None,
            CallerKind::Assistant => Some(AGENT_COLORS[0].to_string()),
            _ => {
                // Index 0 stays the assistant's, so no agent looks like it.
                let c = AGENT_COLORS[1 + g.next_color % (AGENT_COLORS.len() - 1)];
                g.next_color += 1;
                Some(c.to_string())
            }
        };
        let now = now_ms();
        let session = Session {
            id: id.clone(),
            name: display,
            kind,
            color,
            state: SessionState::Joined,
            activity: None,
            project: None,
            scene: None,
            client,
            thread: None,
            joined_ms: now,
            last_seen_ms: now,
            calls: 0,
        };
        let event = session.event();
        let caller = session.caller();
        g.map.insert(id, session);
        (caller, event)
    }

    /// A copy of one session.
    pub fn get(&self, id: &str) -> Option<Session> {
        self.inner.lock().map.get(id).cloned()
    }

    /// Mark a call: state `active`, activity line, call count. Returns the event to
    /// emit when the state or activity changed.
    pub fn touch(&self, id: &str, activity: Option<String>) -> Option<Event> {
        let mut g = self.inner.lock();
        let s = g.map.get_mut(id)?;
        s.last_seen_ms = now_ms();
        s.calls += 1;
        let changed = s.state != SessionState::Active || (activity.is_some() && activity != s.activity);
        s.state = SessionState::Active;
        if activity.is_some() {
            s.activity = activity;
        }
        changed.then(|| s.event())
    }

    /// Tie an assistant session to its thread and name it after the thread:
    /// "Assistant · <title>" (title clipped to [`THREAD_NAME_CHARS`]), or
    /// "Assistant" while the title is empty. Returns the event to emit when
    /// anything changed.
    pub fn name_thread(&self, id: &str, thread: &str, title: &str) -> Option<Event> {
        let mut g = self.inner.lock();
        let s = g.map.get_mut(id)?;
        let base = default_name(s.kind);
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        let name = if title.is_empty() { base.to_string() } else { format!("{base} · {}", crate::args::truncate_chars(&title, THREAD_NAME_CHARS)) };
        let changed = s.name != name || s.thread.as_deref() != Some(thread);
        s.name = name;
        s.thread = Some(thread.to_string());
        changed.then(|| s.event())
    }

    /// The session's work is over (an assistant run ended): idle now, with no
    /// activity line, instead of after [`IDLE_AFTER_MS`]. Returns the event to
    /// emit when it was joined or active.
    pub fn rest(&self, id: &str) -> Option<Event> {
        let mut g = self.inner.lock();
        let s = g.map.get_mut(id)?;
        if !matches!(s.state, SessionState::Active | SessionState::Joined) {
            return None;
        }
        s.state = SessionState::Idle;
        s.activity = None;
        Some(s.event())
    }

    /// Set the session's current project and/or scene (`Some("")` clears).
    pub fn set_context(&self, id: &str, project: Option<&str>, scene: Option<&str>) {
        let mut g = self.inner.lock();
        if let Some(s) = g.map.get_mut(id) {
            if let Some(p) = project {
                if s.project.as_deref() != Some(p) {
                    s.scene = None;
                }
                s.project = (!p.is_empty()).then(|| p.to_string());
            }
            if let Some(sc) = scene {
                s.scene = (!sc.is_empty()).then(|| sc.to_string());
            }
        }
    }

    /// The session's current (project, scene).
    pub fn context(&self, id: &str) -> (Option<String>, Option<String>) {
        let g = self.inner.lock();
        g.map.get(id).map(|s| (s.project.clone(), s.scene.clone())).unwrap_or((None, None))
    }

    /// Drop a scene from every session's context (scene deleted).
    pub fn forget_scene(&self, project: &str, scene: &str) {
        let mut g = self.inner.lock();
        for s in g.map.values_mut() {
            if s.project.as_deref() == Some(project) && s.scene.as_deref() == Some(scene) {
                s.scene = None;
            }
        }
    }

    /// Drop a project from every session's context (project deleted).
    pub fn forget_project(&self, project: &str) {
        let mut g = self.inner.lock();
        for s in g.map.values_mut() {
            if s.project.as_deref() == Some(project) {
                s.project = None;
                s.scene = None;
            }
        }
    }

    /// End a session (MCP DELETE, stdio EOF, thread done). Returns the `left` event.
    pub fn end(&self, id: &str) -> Option<Event> {
        if id == PERSON_SESSION {
            return None;
        }
        let mut g = self.inner.lock();
        let s = g.map.get_mut(id)?;
        if s.state == SessionState::Left {
            return None;
        }
        s.state = SessionState::Left;
        s.activity = None;
        s.last_seen_ms = now_ms();
        Some(s.event())
    }

    /// Mark sessions idle after [`IDLE_AFTER_MS`] and forget long-gone ones.
    /// Call every few seconds. Returns the events to emit.
    pub fn sweep(&self, now: i64) -> Vec<Event> {
        let mut g = self.inner.lock();
        let mut out = Vec::new();
        for s in g.map.values_mut() {
            if s.state == SessionState::Active && now - s.last_seen_ms > IDLE_AFTER_MS {
                s.state = SessionState::Idle;
                out.push(s.event());
            }
        }
        g.map.retain(|_, s| !(s.state == SessionState::Left && now - s.last_seen_ms > FORGET_LEFT_AFTER_MS));
        out
    }

    /// Every listed session, person first, then in arrival order.
    pub fn list(&self) -> Vec<Session> {
        self.inner.lock().map.values().cloned().collect()
    }

    /// Live agent/assistant sessions (not left).
    pub fn live_agents(&self) -> Vec<Session> {
        self.inner
            .lock()
            .map
            .values()
            .filter(|s| s.kind != CallerKind::Person && s.state != SessionState::Left)
            .cloned()
            .collect()
    }
}

fn default_name(kind: CallerKind) -> &'static str {
    match kind {
        CallerKind::Person => PERSON_NAME,
        CallerKind::Agent => "Agent",
        CallerKind::Assistant => "Assistant",
        CallerKind::Cli => "CLI",
    }
}

fn random_session_id() -> String {
    let mut s = String::with_capacity(17);
    s.push('s');
    for _ in 0..16 {
        let d = fastrand::u8(0..16);
        s.push(char::from_digit(u32::from(d), 16).unwrap_or('0'));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_get_colours_in_order_and_unique_names() {
        let s = Sessions::new();
        let colour = |c: &Caller| s.get(&c.session).unwrap().color;
        let (assistant, _) = s.open("Assistant", CallerKind::Assistant, None);
        let (a, _) = s.open("Claude Code", CallerKind::Agent, None);
        let (b, _) = s.open("Claude Code", CallerKind::Agent, None);
        assert_eq!(colour(&assistant).as_deref(), Some(AGENT_COLORS[0]));
        // The assistant's colour is never handed to an agent or a script.
        assert_eq!(colour(&a).as_deref(), Some(AGENT_COLORS[1]));
        assert_eq!(colour(&b).as_deref(), Some(AGENT_COLORS[2]));
        assert_eq!(b.name, "Claude Code 2");
        let rest: Vec<Option<String>> = (0..7).map(|_| colour(&s.open("Script", CallerKind::Cli, None).0)).collect();
        assert!(rest.iter().all(|c| c.as_deref() != Some(AGENT_COLORS[0])), "{rest:?}");
        assert_eq!(rest[3].as_deref(), Some(AGENT_COLORS[1]), "the rotation wraps over the agent colours");
        let (second, _) = s.open("Assistant", CallerKind::Assistant, None);
        assert_eq!(colour(&second).as_deref(), Some(AGENT_COLORS[0]));
    }

    #[test]
    fn assistant_sessions_carry_their_thread_and_rest() {
        let s = Sessions::new();
        let (a, _) = s.open("Assistant", CallerKind::Assistant, None);
        let ev = serde_json::to_value(s.name_thread(&a.session, "th_1", "  Paint a quiet harbour at dawn with boats ").unwrap()).unwrap();
        assert_eq!(ev["name"], "Assistant · Paint a quiet harbour at dawn w…");
        assert_eq!(ev["thread"], "th_1");
        assert_eq!(ev["kind"], "assistant");
        assert!(s.name_thread(&a.session, "th_1", "Paint a quiet harbour at dawn with boats").is_none(), "unchanged");
        let row = serde_json::to_value(s.get(&a.session).unwrap()).unwrap();
        assert_eq!((row["thread"].as_str(), row["name"].as_str()), (Some("th_1"), Some("Assistant · Paint a quiet harbour at dawn w…")));
        assert_eq!(s.name_thread(&a.session, "th_1", "").map(|e| serde_json::to_value(e).unwrap()["name"].clone()), Some(serde_json::json!("Assistant")));

        // A finished run rests at once (no 30 s wait), activity cleared.
        assert!(s.touch(&a.session, Some("rendering shot-02".into())).is_some());
        let ev = serde_json::to_value(s.rest(&a.session).unwrap()).unwrap();
        assert_eq!(ev["state"], "idle");
        assert!(ev.get("activity").is_none(), "{ev}");
        assert_eq!(s.get(&a.session).unwrap().state, SessionState::Idle);
        assert!(s.rest(&a.session).is_none(), "already idle");
        // Agents and the person have no thread.
        let (m, _) = s.open("Cursor", CallerKind::Agent, None);
        assert!(serde_json::to_value(s.get(&m.session).unwrap()).unwrap().get("thread").is_none());
    }

    #[test]
    fn touch_sweep_end() {
        let s = Sessions::new();
        let (a, _) = s.open("Cursor", CallerKind::Agent, None);
        assert!(s.touch(&a.session, Some("editing shot-01".into())).is_some());
        assert!(s.touch(&a.session, Some("editing shot-01".into())).is_none());
        let later = now_ms() + IDLE_AFTER_MS + 1;
        let evs = s.sweep(later);
        assert_eq!(evs.len(), 1);
        assert_eq!(s.get(&a.session).unwrap().state, SessionState::Idle);
        assert!(s.end(&a.session).is_some());
        assert!(s.end(&a.session).is_none());
        assert!(s.end(PERSON_SESSION).is_none());
    }

    #[test]
    fn context_switch_clears_scene() {
        let s = Sessions::new();
        s.set_context(PERSON_SESSION, Some("a"), Some("shot-01"));
        assert_eq!(s.context(PERSON_SESSION), (Some("a".into()), Some("shot-01".into())));
        s.set_context(PERSON_SESSION, Some("b"), None);
        assert_eq!(s.context(PERSON_SESSION), (Some("b".into()), None));
    }
}
