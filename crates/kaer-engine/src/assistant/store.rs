//! Assistant threads in the project database (`threads` table), plus a small
//! per-project index in the kv table (`assistant.threads`: id → model,
//! provider, created) so lists do not load whole transcripts.

use super::display::DisplayMessage;
use crate::projects::ProjectState;
use kaer_agent::Thread;
use kaer_core::{KaerError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// kv key of the per-project index.
const INDEX_KEY: &str = "assistant.threads";

/// A stored thread: display form plus what the provider needs to continue.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ThreadDoc {
    pub id: String,
    pub title: String,
    pub project: String,
    pub provider: String,
    pub model: String,
    pub created_ms: i64,
    pub updated_ms: i64,
    /// What the app shows.
    #[serde(default)]
    pub messages: Vec<DisplayMessage>,
    /// The provider transcript (kaer_agent's append-only thread).
    pub agent: Thread,
}

impl ThreadDoc {
    /// The display JSON for `GET /api/assistant/threads/:id`.
    pub(crate) fn display(&self, running: bool) -> Value {
        json!({
            "id": self.id,
            "title": self.title,
            "project": self.project,
            "provider": self.provider,
            "model": self.model,
            "created_ms": self.created_ms,
            "updated_ms": self.updated_ms,
            "running": running,
            "usage": self.agent.usage,
            "messages": self.messages,
        })
    }
}

/// Save a thread (insert or replace) and update the index.
pub(crate) fn save(project: &ProjectState, doc: &ThreadDoc) -> Result<i64> {
    let body = serde_json::to_value(doc)?;
    let info = project.store.put_thread(&doc.id, &doc.title, &body)?;
    let mut index = load_index(project);
    let entry = json!({ "model": doc.model, "provider": doc.provider, "created_ms": doc.created_ms });
    if index.get(&doc.id) != Some(&entry) {
        index.insert(doc.id.clone(), entry);
        project.store.kv_put(INDEX_KEY, &Value::Object(index))?;
    }
    Ok(info.updated_ms)
}

/// Load a thread; `None` when the project has no such thread.
pub(crate) fn load(project: &ProjectState, id: &str) -> Result<Option<ThreadDoc>> {
    match project.store.thread(id)? {
        None => Ok(None),
        Some((info, body)) => {
            let mut doc: ThreadDoc = serde_json::from_value(body)
                .map_err(|e| KaerError::internal(format!("assistant thread {id} is unreadable: {e}")).with_hint("delete the thread"))?;
            doc.updated_ms = info.updated_ms;
            Ok(Some(doc))
        }
    }
}

/// Whether `project` holds thread `id`.
pub(crate) fn contains(project: &ProjectState, id: &str) -> Result<bool> {
    Ok(project.store.threads()?.iter().any(|t| t.id == id))
}

/// List rows `{id, title, updated_ms, model, provider, project}`, newest first.
pub(crate) fn list(project: &ProjectState) -> Result<Vec<Value>> {
    let index = load_index(project);
    let rows = project
        .store
        .threads()?
        .into_iter()
        .map(|t| {
            let meta = index.get(&t.id);
            json!({
                "id": t.id,
                "title": t.title,
                "updated_ms": t.updated_ms,
                "model": meta.and_then(|m| m.get("model")).cloned().unwrap_or(Value::Null),
                "provider": meta.and_then(|m| m.get("provider")).cloned().unwrap_or(Value::Null),
                "project": project.slug,
            })
        })
        .collect();
    Ok(rows)
}

/// Delete a thread and its index entry; `false` when it did not exist.
pub(crate) fn delete(project: &ProjectState, id: &str) -> Result<bool> {
    let gone = project.store.delete_thread(id)?;
    let mut index = load_index(project);
    if index.remove(id).is_some() {
        project.store.kv_put(INDEX_KEY, &Value::Object(index))?;
    }
    Ok(gone)
}

fn load_index(project: &ProjectState) -> Map<String, Value> {
    match project.store.kv_get(INDEX_KEY) {
        Ok(Some(Value::Object(m))) => m,
        Ok(_) => Map::new(),
        Err(e) => {
            tracing::warn!(error = %e, project = %project.slug, "assistant thread index unreadable");
            Map::new()
        }
    }
}
