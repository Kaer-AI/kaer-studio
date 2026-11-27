//! Background export jobs.
//!
//! [`JobManager`] runs closures on dedicated worker threads (at most
//! `max_concurrent` at once, the rest queued in submit order), tracks their
//! state and progress, lets callers wait for or cancel them, and notifies
//! subscribers of every state change and (throttled) progress update.

use crate::output::JobResult;
use crate::pipeline::{is_cancelled, Control, ProgressSink};
use kaer_core::{KaerError, Result};
use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Default number of jobs that run at once.
pub const DEFAULT_MAX_CONCURRENT: usize = 2;
/// Default number of finished jobs kept for `get`/`list`.
pub const DEFAULT_HISTORY: usize = 100;
/// Minimum time between two progress events of one job.
pub const PROGRESS_EVENT_INTERVAL: Duration = Duration::from_millis(100);

/// Lifecycle of a job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    /// Waiting for a free worker.
    Queued,
    /// Running.
    Running,
    /// Finished successfully (`result` is set).
    Done,
    /// Finished with an error (`error` is set).
    Failed,
    /// Cancelled before or while running.
    Cancelled,
}

impl JobStatus {
    /// True for done, failed and cancelled.
    pub fn is_terminal(self) -> bool {
        matches!(self, JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled)
    }
}

/// Snapshot of one job. This is also the payload of the `job` event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JobInfo {
    /// `job_1`, `job_2`, … (per manager, in submit order).
    pub id: String,
    /// What it is (`gif`, `video`, `film`, …), free text from the submitter.
    pub kind: String,
    /// Human title ("shot-01.gif").
    pub title: String,
    /// Current state.
    pub status: JobStatus,
    /// 0..=1.
    pub progress: f64,
    /// Latest progress message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Output, when done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<JobResult>,
    /// Failure, when failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<KaerError>,
    /// Unix ms when submitted.
    pub created_ms: i64,
    /// Unix ms when it started running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_ms: Option<i64>,
    /// Unix ms when it reached a terminal state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_ms: Option<i64>,
}

/// Event delivered to subscribers: the job's new snapshot.
pub type JobEvent = JobInfo;

type Task = Box<dyn FnOnce(JobCtx) -> Result<JobResult> + Send + 'static>;
type Subscriber = Arc<dyn Fn(&JobEvent) + Send + Sync + 'static>;

struct Entry {
    info: JobInfo,
    cancel: Arc<AtomicBool>,
    last_emit: Option<Instant>,
}

#[derive(Default)]
struct State {
    jobs: HashMap<String, Entry>,
    /// Every known job id, oldest first.
    order: VecDeque<String>,
    /// Queued jobs, next first.
    queue: VecDeque<(String, Task)>,
    running: usize,
    next_id: u64,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    subs: Mutex<Vec<(u64, Subscriber)>>,
    next_sub: Mutex<u64>,
    max_concurrent: usize,
    history: usize,
}

/// Runs and tracks export jobs. Cheap to clone (shared state); `Send + Sync`.
#[derive(Clone)]
pub struct JobManager {
    shared: Arc<Shared>,
}

impl Default for JobManager {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_CONCURRENT)
    }
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn not_found(id: &str) -> KaerError {
    KaerError::not_found(format!("no job \"{id}\"")).with_hint("list jobs with job {action:\"list\"}")
}

impl JobManager {
    /// A manager running at most `max_concurrent` jobs at once (min 1).
    pub fn new(max_concurrent: usize) -> Self {
        Self::with_history(max_concurrent, DEFAULT_HISTORY)
    }

    /// Like [`JobManager::new`], keeping at most `history` finished jobs.
    pub fn with_history(max_concurrent: usize, history: usize) -> Self {
        JobManager {
            shared: Arc::new(Shared {
                state: Mutex::new(State::default()),
                changed: Condvar::new(),
                subs: Mutex::new(Vec::new()),
                next_sub: Mutex::new(0),
                max_concurrent: max_concurrent.max(1),
                history: history.max(1),
            }),
        }
    }

    /// Queue `f` and return the job id. It starts as soon as a worker is free,
    /// on its own thread; `f` receives a [`JobCtx`] for progress and cancel.
    /// A panic in `f` fails the job (it does not poison the manager).
    pub fn submit<F>(&self, kind: &str, title: &str, f: F) -> String
    where
        F: FnOnce(JobCtx) -> Result<JobResult> + Send + 'static,
    {
        let (id, snapshot) = {
            let mut st = self.shared.state.lock();
            st.next_id += 1;
            let id = format!("job_{}", st.next_id);
            let info = JobInfo {
                id: id.clone(),
                kind: kind.to_string(),
                title: title.to_string(),
                status: JobStatus::Queued,
                progress: 0.0,
                message: None,
                result: None,
                error: None,
                created_ms: now_ms(),
                started_ms: None,
                finished_ms: None,
            };
            st.jobs.insert(id.clone(), Entry { info: info.clone(), cancel: Arc::new(AtomicBool::new(false)), last_emit: None });
            st.order.push_back(id.clone());
            (id, info)
        };
        // Announce "queued" before any worker can pick the job up, so
        // subscribers always see queued → running → done in order.
        self.shared.emit(&snapshot);
        let spawn = {
            let mut st = self.shared.state.lock();
            let still_queued = st.jobs.get(&id).map(|e| e.info.status == JobStatus::Queued).unwrap_or(false);
            if still_queued {
                st.queue.push_back((id.clone(), Box::new(f)));
            }
            let spawn = still_queued && st.running < self.shared.max_concurrent;
            if spawn {
                st.running += 1;
            }
            spawn
        };
        if spawn {
            self.spawn_worker();
        }
        id
    }

    fn spawn_worker(&self) {
        let shared = self.shared.clone();
        let spawned = std::thread::Builder::new().name("kaer-export-job".into()).spawn(move || worker(shared));
        if let Err(e) = spawned {
            // Could not get a thread: fail the next queued job so nobody waits forever.
            let failed = {
                let mut st = self.shared.state.lock();
                st.running = st.running.saturating_sub(1);
                st.queue.pop_front().and_then(|(id, _)| {
                    let entry = st.jobs.get_mut(&id)?;
                    entry.info.status = JobStatus::Failed;
                    entry.info.error = Some(KaerError::internal(format!("could not start a worker thread: {e}")));
                    entry.info.finished_ms = Some(now_ms());
                    Some(entry.info.clone())
                })
            };
            self.shared.changed.notify_all();
            if let Some(info) = failed {
                self.shared.emit(&info);
            }
        }
    }

    /// Snapshot of one job.
    pub fn get(&self, id: &str) -> Result<JobInfo> {
        self.shared.state.lock().jobs.get(id).map(|e| e.info.clone()).ok_or_else(|| not_found(id))
    }

    /// Every known job, most recent first (finished jobs are bounded by the history size).
    pub fn list(&self) -> Vec<JobInfo> {
        let st = self.shared.state.lock();
        st.order.iter().rev().filter_map(|id| st.jobs.get(id).map(|e| e.info.clone())).collect()
    }

    /// Block until the job is done, failed or cancelled, or `timeout` passes
    /// (→ `timeout` error; the job keeps running).
    pub fn wait(&self, id: &str, timeout: Duration) -> Result<JobInfo> {
        let deadline = Instant::now() + timeout;
        let mut st = self.shared.state.lock();
        loop {
            match st.jobs.get(id) {
                None => return Err(not_found(id)),
                Some(e) if e.info.status.is_terminal() => return Ok(e.info.clone()),
                Some(_) => {}
            }
            if self.shared.changed.wait_until(&mut st, deadline).timed_out() {
                return match st.jobs.get(id) {
                    Some(e) if e.info.status.is_terminal() => Ok(e.info.clone()),
                    Some(e) => Err(KaerError::timeout(format!(
                        "job {id} is still {} ({:.0}%) after {:.0} s",
                        if e.info.status == JobStatus::Queued { "queued" } else { "running" },
                        e.info.progress * 100.0,
                        timeout.as_secs_f64()
                    ))
                    .with_hint(format!("call job {{action:\"wait\", id:\"{id}\"}} again, or cancel it"))),
                    None => Err(not_found(id)),
                };
            }
        }
    }

    /// Cancel a job. Queued jobs are cancelled at once; running jobs get their
    /// cancel flag set and stop at the next check. Finished jobs are unchanged.
    /// Returns the job's snapshot after the request.
    pub fn cancel(&self, id: &str) -> Result<JobInfo> {
        let snapshot = {
            let mut st = self.shared.state.lock();
            let status = st.jobs.get(id).map(|e| e.info.status).ok_or_else(|| not_found(id))?;
            match status {
                JobStatus::Queued => {
                    st.queue.retain(|(qid, _)| qid != id);
                    let entry = st.jobs.get_mut(id).ok_or_else(|| not_found(id))?;
                    entry.cancel.store(true, Ordering::Relaxed);
                    entry.info.status = JobStatus::Cancelled;
                    entry.info.message = Some("cancelled".into());
                    entry.info.finished_ms = Some(now_ms());
                    let info = entry.info.clone();
                    self.shared.prune(&mut st);
                    Some(info)
                }
                JobStatus::Running => {
                    let entry = st.jobs.get_mut(id).ok_or_else(|| not_found(id))?;
                    entry.cancel.store(true, Ordering::Relaxed);
                    entry.info.message = Some("cancelling".into());
                    Some(entry.info.clone())
                }
                _ => None,
            }
        };
        match snapshot {
            Some(info) => {
                self.shared.changed.notify_all();
                self.shared.emit(&info);
                Ok(info)
            }
            None => self.get(id),
        }
    }

    /// Call `f` on every job state change and progress update (progress at
    /// most every [`PROGRESS_EVENT_INTERVAL`] per job). `f` runs on the thread
    /// that caused the change (often a worker); keep it quick. Returns a
    /// subscription id for [`JobManager::unsubscribe`].
    pub fn subscribe<F>(&self, f: F) -> u64
    where
        F: Fn(&JobEvent) + Send + Sync + 'static,
    {
        let id = {
            let mut n = self.shared.next_sub.lock();
            *n += 1;
            *n
        };
        self.shared.subs.lock().push((id, Arc::new(f)));
        id
    }

    /// Stop a subscription. Unknown ids are ignored.
    pub fn unsubscribe(&self, subscription: u64) {
        self.shared.subs.lock().retain(|(id, _)| *id != subscription);
    }

    /// Jobs currently running.
    pub fn running(&self) -> usize {
        self.shared.state.lock().running
    }
}

impl Shared {
    fn emit(&self, info: &JobInfo) {
        let subs: Vec<Subscriber> = self.subs.lock().iter().map(|(_, s)| s.clone()).collect();
        for s in subs {
            s(info);
        }
    }

    /// Drop the oldest finished jobs beyond the history limit.
    fn prune(&self, st: &mut State) {
        let finished = st.order.iter().filter(|id| st.jobs.get(*id).map(|e| e.info.status.is_terminal()).unwrap_or(true)).count();
        let mut excess = finished.saturating_sub(self.history);
        if excess == 0 {
            return;
        }
        let jobs = &mut st.jobs;
        st.order.retain(|id| {
            if excess == 0 {
                return true;
            }
            let terminal = jobs.get(id).map(|e| e.info.status.is_terminal()).unwrap_or(true);
            if terminal {
                jobs.remove(id);
                excess -= 1;
                false
            } else {
                true
            }
        });
    }

    /// Mark `id` running and return its context, or None if it vanished.
    fn start(self: &Arc<Self>, id: &str) -> Option<(JobCtx, JobInfo)> {
        let mut st = self.state.lock();
        let entry = st.jobs.get_mut(id)?;
        entry.info.status = JobStatus::Running;
        entry.info.started_ms = Some(now_ms());
        entry.last_emit = Some(Instant::now());
        let ctx = JobCtx { id: id.to_string(), cancel: entry.cancel.clone(), shared: self.clone() };
        Some((ctx, entry.info.clone()))
    }

    fn finish(&self, id: &str, outcome: Result<JobResult>) -> Option<JobInfo> {
        let mut st = self.state.lock();
        let entry = st.jobs.get_mut(id)?;
        let cancelled = entry.cancel.load(Ordering::Relaxed);
        match outcome {
            Ok(r) => {
                entry.info.status = JobStatus::Done;
                entry.info.progress = 1.0;
                entry.info.message = Some("done".into());
                entry.info.result = Some(r);
            }
            Err(e) if cancelled || is_cancelled(&e) => {
                entry.info.status = JobStatus::Cancelled;
                entry.info.message = Some("cancelled".into());
            }
            Err(e) => {
                entry.info.status = JobStatus::Failed;
                entry.info.message = Some(e.message.clone());
                entry.info.error = Some(e);
            }
        }
        entry.info.finished_ms = Some(now_ms());
        let info = entry.info.clone();
        self.prune(&mut st);
        Some(info)
    }

    fn progress(&self, id: &str, fraction: f64, message: &str) {
        let snapshot = {
            let mut st = self.state.lock();
            let Some(entry) = st.jobs.get_mut(id) else { return };
            if entry.info.status != JobStatus::Running {
                return;
            }
            entry.info.progress = if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { entry.info.progress };
            if entry.info.message.as_deref() != Some(message) {
                entry.info.message = Some(message.to_string());
            }
            let now = Instant::now();
            let due = entry.last_emit.map(|t| now.duration_since(t) >= PROGRESS_EVENT_INTERVAL).unwrap_or(true);
            if !due {
                return;
            }
            entry.last_emit = Some(now);
            entry.info.clone()
        };
        self.emit(&snapshot);
    }
}

fn panic_message(p: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".into()
    }
}

/// Worker thread: run queued jobs until the queue is empty.
fn worker(shared: Arc<Shared>) {
    loop {
        let next = {
            let mut st = shared.state.lock();
            match st.queue.pop_front() {
                Some(job) => Some(job),
                None => {
                    st.running = st.running.saturating_sub(1);
                    None
                }
            }
        };
        let Some((id, task)) = next else {
            shared.changed.notify_all();
            return;
        };
        let Some((ctx, info)) = shared.start(&id) else { continue };
        shared.changed.notify_all();
        shared.emit(&info);
        let outcome = match catch_unwind(AssertUnwindSafe(move || task(ctx))) {
            Ok(r) => r,
            Err(p) => Err(KaerError::internal(format!("export crashed: {}", panic_message(p)))),
        };
        if let Some(info) = shared.finish(&id, outcome) {
            shared.changed.notify_all();
            shared.emit(&info);
        }
    }
}

/// Handed to a running job: report progress, check for cancellation.
pub struct JobCtx {
    id: String,
    cancel: Arc<AtomicBool>,
    shared: Arc<Shared>,
}

impl JobCtx {
    /// This job's id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Report progress (0..=1) and a short message. Cheap; events are throttled.
    pub fn progress(&self, fraction: f64, message: &str) {
        self.shared.progress(&self.id, fraction, message);
    }

    /// True once someone asked to cancel this job.
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// The cancel flag, for pipelines that take `&AtomicBool`.
    pub fn cancel_flag(&self) -> &AtomicBool {
        &self.cancel
    }

    /// A pipeline [`Control`] wired to this job's progress and cancel flag.
    pub fn control(&self) -> Control<'_> {
        Control::new(Some(&self.cancel), Some(self))
    }
}

impl ProgressSink for JobCtx {
    fn progress(&self, fraction: f64, message: &str) {
        JobCtx::progress(self, fraction, message);
    }
}
