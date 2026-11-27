//! [`AssistantState`]: live threads (engine session, the running run's cancel
//! token, approvals waiting for the person) and the provider override.

use crate::caller::Caller;
use crate::engine::Engine;
use kaer_agent::{Approval, Provider};
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// Assistant runs held by the engine.
#[derive(Default)]
pub(crate) struct AssistantState {
    live: Mutex<HashMap<String, Arc<Live>>>,
    /// Thread id → project slug (threads live in project databases).
    locations: Mutex<HashMap<String, String>>,
    /// Serialises thread saves (the per-project index is read-modify-write).
    pub(crate) store_lock: Mutex<()>,
    provider: RwLock<Option<Arc<dyn Provider>>>,
}

/// A thread with an engine session (created on its first send in this process).
pub(crate) struct Live {
    pub id: String,
    /// The thread's engine session (kind assistant, named "Assistant · <title>";
    /// this caller keeps the author name "Assistant" for history).
    pub caller: Caller,
    run: Mutex<Option<CancellationToken>>,
    waiters: Mutex<HashMap<String, Arc<Waiter>>>,
    /// Set by delete: a run still winding down must not save the thread again.
    deleted: AtomicBool,
}

/// One approval the person has not answered yet.
pub(crate) struct Waiter {
    /// The external server the call goes to (for `always`).
    pub server: Option<String>,
    decision: Mutex<Option<Approval>>,
    notify: Notify,
}

impl Waiter {
    /// Record the person's decision and wake the run.
    pub(crate) fn decide(&self, d: Approval) {
        *self.decision.lock() = Some(d);
        self.notify.notify_one();
    }

    /// Wait for the decision (cancel-safe; the caller adds the timeout).
    pub(crate) async fn wait(&self) -> Approval {
        loop {
            if let Some(d) = self.decision.lock().take() {
                return d;
            }
            self.notify.notified().await;
        }
    }
}

impl Live {
    /// Claim the thread for a run; `None` when one is already running.
    pub(crate) fn begin(&self) -> Option<CancellationToken> {
        let mut g = self.run.lock();
        if g.is_some() {
            return None;
        }
        let token = CancellationToken::new();
        *g = Some(token.clone());
        Some(token)
    }

    /// The run ended: release the thread, drop pending approvals.
    pub(crate) fn end(&self) {
        *self.run.lock() = None;
        self.waiters.lock().clear();
    }

    /// Whether a run is active.
    pub(crate) fn running(&self) -> bool {
        self.run.lock().is_some()
    }

    /// Cancel the active run (no-op when idle).
    pub(crate) fn cancel(&self) {
        if let Some(t) = self.run.lock().as_ref() {
            t.cancel();
        }
    }

    /// The waiter for `call`, created on first use.
    pub(crate) fn waiter(&self, call: &str, server: Option<String>) -> Arc<Waiter> {
        self.waiters
            .lock()
            .entry(call.to_string())
            .or_insert_with(|| Arc::new(Waiter { server, decision: Mutex::new(None), notify: Notify::new() }))
            .clone()
    }

    /// The waiter for `call` if one exists.
    pub(crate) fn find_waiter(&self, call: &str) -> Option<Arc<Waiter>> {
        self.waiters.lock().get(call).cloned()
    }

    /// Mark deleted (see the `deleted` field).
    pub(crate) fn mark_deleted(&self) {
        self.deleted.store(true, Ordering::SeqCst);
    }

    /// Whether the thread was deleted.
    pub(crate) fn is_deleted(&self) -> bool {
        self.deleted.load(Ordering::SeqCst)
    }

    /// Forget the waiter for `call`.
    pub(crate) fn drop_waiter(&self, call: &str) {
        self.waiters.lock().remove(call);
    }
}

impl AssistantState {
    /// The provider set by `Engine::assistant_set_provider`.
    pub(crate) fn provider_override(&self) -> Option<Arc<dyn Provider>> {
        self.provider.read().clone()
    }

    pub(crate) fn set_provider(&self, p: Option<Arc<dyn Provider>>) {
        *self.provider.write() = p;
    }

    /// The live thread `id`, if it has run in this process.
    pub(crate) fn live(&self, id: &str) -> Option<Arc<Live>> {
        self.live.lock().get(id).cloned()
    }

    /// The live thread `id`, opening its engine session on first use.
    pub(crate) fn live_or_open(&self, engine: &Engine, id: &str, project: &str) -> Arc<Live> {
        let mut g = self.live.lock();
        if let Some(l) = g.get(id) {
            return l.clone();
        }
        let caller = engine.open_session("Assistant", crate::caller::CallerKind::Assistant, None);
        // The row knows its thread from the start; the send names it after the
        // thread's title and announces that (see `run::finish_prepare`).
        let _ = engine.sessions().name_thread(&caller.session, id, "");
        let live = Arc::new(Live {
            id: id.to_string(),
            caller,
            run: Mutex::new(None),
            waiters: Mutex::new(HashMap::new()),
            deleted: AtomicBool::new(false),
        });
        g.insert(id.to_string(), live.clone());
        self.locations.lock().insert(id.to_string(), project.to_string());
        live
    }

    /// Forget a live thread (delete); returns it so the caller can end its session.
    pub(crate) fn remove(&self, id: &str) -> Option<Arc<Live>> {
        self.locations.lock().remove(id);
        self.live.lock().remove(id)
    }

    /// Remember which project holds a thread.
    pub(crate) fn remember(&self, id: &str, project: &str) {
        self.locations.lock().insert(id.to_string(), project.to_string());
    }

    /// The project that holds thread `id`, when known.
    pub(crate) fn location(&self, id: &str) -> Option<String> {
        self.locations.lock().get(id).cloned()
    }

    fn drain(&self) -> Vec<Arc<Live>> {
        self.live.lock().drain().map(|(_, l)| l).collect()
    }
}

/// Cancel every run and end every assistant session (engine shutdown).
pub(crate) fn shutdown(engine: &Engine) {
    for live in engine.assistant.drain() {
        live.cancel();
        engine.end_session(&live.caller.session);
    }
}
