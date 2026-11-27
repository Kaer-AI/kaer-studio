//! Job reporting shared by `export` and `job`: one flat JSON shape, one-line
//! text, and a cancellable wait.

use crate::engine::Ctx;
use crate::output::ToolOutput;
use kaer_core::{KaerError, Result};
use kaer_export::{JobInfo, JobStatus};
use serde_json::{json, Map, Value};
use std::time::{Duration, Instant};

/// How often a wait re-checks the client's cancel and engine shutdown.
const POLL: Duration = Duration::from_millis(250);
/// Longest wait a call may ask for, seconds.
pub(crate) const MAX_WAIT_S: f64 = 3600.0;

/// The flat job shape: `{id, kind, title, status, progress, message?,
/// created_ms, started_ms?, finished_ms?, path?, paths?, bytes?, mime?, width?,
/// height?, frames?, duration_s?, warnings?, error?: {code, message, hint, at}}`.
pub(crate) fn job_json(info: &JobInfo) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), json!(info.id));
    m.insert("kind".into(), json!(info.kind));
    m.insert("title".into(), json!(info.title));
    m.insert("status".into(), json!(status_str(info.status)));
    m.insert("progress".into(), json!((info.progress * 1000.0).round() / 1000.0));
    if let Some(msg) = &info.message {
        m.insert("message".into(), json!(msg));
    }
    m.insert("created_ms".into(), json!(info.created_ms));
    if let Some(t) = info.started_ms {
        m.insert("started_ms".into(), json!(t));
    }
    if let Some(t) = info.finished_ms {
        m.insert("finished_ms".into(), json!(t));
    }
    if let Some(r) = &info.result {
        if let Some(p) = &r.path {
            m.insert("path".into(), json!(p.display().to_string()));
        }
        if r.paths.len() > 1 {
            let paths: Vec<String> = r.paths.iter().map(|p| p.display().to_string()).collect();
            m.insert("paths".into(), json!(paths));
        }
        m.insert("bytes".into(), json!(r.bytes));
        m.insert("mime".into(), json!(r.mime));
        m.insert("width".into(), json!(r.width));
        m.insert("height".into(), json!(r.height));
        m.insert("frames".into(), json!(r.frames));
        m.insert("duration_s".into(), json!((r.duration_s * 1000.0).round() / 1000.0));
        if !r.warnings.is_empty() {
            m.insert("warnings".into(), json!(r.warnings));
        }
    }
    if let Some(e) = &info.error {
        m.insert("error".into(), json!({"code": e.code.as_str(), "message": e.message, "hint": e.hint, "at": e.at}));
    }
    Value::Object(m)
}

/// `queued`, `running`, `done`, `failed`, `cancelled`.
pub(crate) fn status_str(s: JobStatus) -> &'static str {
    match s {
        JobStatus::Queued => "queued",
        JobStatus::Running => "running",
        JobStatus::Done => "done",
        JobStatus::Failed => "failed",
        JobStatus::Cancelled => "cancelled",
    }
}

/// One line: `job_3 done · gif shot-01-gif.gif · 640x360 · 72f 3.00s · 1.2 MB`
/// (running: `job_3 running 45% · gif shot-01-gif.gif · frame 32/72`).
pub(crate) fn job_line(info: &JobInfo) -> String {
    let mut s = format!("{} {}", info.id, status_str(info.status));
    if matches!(info.status, JobStatus::Running | JobStatus::Queued) && info.progress > 0.0 {
        s.push_str(&format!(" {:.0}%", info.progress * 100.0));
    }
    s.push_str(&format!(" · {} {}", info.kind, info.title));
    match (&info.result, &info.error) {
        (Some(r), _) => {
            s.push_str(&format!(" · {}x{}", r.width, r.height));
            if r.frames > 1 {
                s.push_str(&format!(" · {}f {:.2}s", r.frames, r.duration_s));
            }
            s.push_str(&format!(" · {}", human_bytes(r.bytes)));
        }
        (None, Some(e)) => s.push_str(&format!(" · {}", e.to_line())),
        (None, None) => {
            if let Some(m) = info.message.as_deref().filter(|m| !m.is_empty()) {
                s.push_str(&format!(" · {m}"));
            }
        }
    }
    s
}

/// `820 B`, `14 KB`, `1.2 MB`, `2.31 GB`.
pub(crate) fn human_bytes(n: u64) -> String {
    let f = n as f64;
    if n < 1024 {
        format!("{n} B")
    } else if f < 1024.0 * 1024.0 {
        format!("{:.0} KB", f / 1024.0)
    } else if f < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", f / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", f / (1024.0 * 1024.0 * 1024.0))
    }
}

/// A `wait` argument: `true` → `default_s`, a number → that many seconds
/// (capped), `false`/absent → `None`.
pub(crate) fn wait_arg(v: Option<&Value>, key: &str, default_s: f64, max_s: f64) -> Result<Option<Duration>> {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Ok(None),
        Some(Value::Bool(true)) => Ok(Some(Duration::from_secs_f64(default_s.min(max_s)))),
        Some(Value::Number(n)) => match n.as_f64() {
            Some(s) if s.is_finite() && s >= 0.0 => Ok(if s == 0.0 { None } else { Some(Duration::from_secs_f64(s.min(max_s))) }),
            _ => Err(KaerError::invalid("expected seconds ≥ 0").at(key)),
        },
        Some(_) => Err(KaerError::invalid(format!("expected true or a number of seconds (max {max_s:.0})")).at(key)),
    }
}

/// How a wait ended.
pub(crate) enum Waited {
    /// Done, failed or cancelled.
    Finished(JobInfo),
    /// Still queued or running when the time ran out.
    Pending(JobInfo),
}

/// Wait for a job up to `timeout`, reporting its progress to the caller and
/// stopping early when the client cancels or the engine shuts down. With
/// `cancel_job`, a client cancel also cancels the job (the call started it).
pub(crate) fn wait(ctx: &Ctx, id: &str, timeout: Duration, cancel_job: bool) -> Result<Waited> {
    let jobs = ctx.engine.jobs();
    let deadline = Instant::now() + timeout;
    let shutdown = ctx.engine.shutdown_token();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match jobs.wait(id, left.min(POLL)) {
            Ok(info) => return Ok(Waited::Finished(info)),
            Err(e) if e.code == kaer_core::ErrorCode::Timeout => {}
            Err(e) => return Err(e.at("id")),
        }
        let info = jobs.get(id)?;
        ctx.progress(info.progress, info.message.as_deref().unwrap_or(&info.title));
        if ctx.cancel.is_cancelled() || shutdown.is_cancelled() {
            if cancel_job {
                let _ = jobs.cancel(id);
            }
            return Err(KaerError::timeout(format!("stopped waiting for {id}: the call was cancelled")).with_hint(format!("job {{\"action\":\"get\",\"id\":\"{id}\"}} shows its state")));
        }
        if Instant::now() >= deadline {
            return Ok(Waited::Pending(info));
        }
    }
}

/// The tool result for a finished or still-running job: done → path and
/// stats; failed → the job's error; cancelled / pending → a status line.
pub(crate) fn report(waited: Waited, waited_for: Option<Duration>) -> ToolOutput {
    match waited {
        Waited::Finished(info) => match info.status {
            JobStatus::Failed => {
                let e = info.error.clone().unwrap_or_else(|| KaerError::internal("the job failed without an error"));
                ToolOutput::error(KaerError { message: format!("{} failed: {}", info.id, e.message), ..e })
            }
            _ => {
                let mut out = ToolOutput::json(job_line(&info), job_json(&info));
                if let Some(r) = &info.result {
                    if let Some(p) = &r.path {
                        out = out.with_line(p.display().to_string());
                    }
                    if r.mime != "inode/directory" {
                        for extra in r.paths.iter().skip(1).take(3) {
                            out = out.with_line(extra.display().to_string());
                        }
                    }
                    out = out.with_warnings(&r.warnings);
                }
                out
            }
        },
        Waited::Pending(info) => {
            let after = waited_for.map(|d| format!(" after {:.0} s", d.as_secs_f64())).unwrap_or_default();
            ToolOutput::json(format!("{}{after}", job_line(&info)), job_json(&info))
                .with_line(format!("hint: job {{\"action\":\"wait\",\"id\":\"{}\",\"timeout\":120}} to keep waiting", info.id))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_args_and_bytes() {
        assert_eq!(wait_arg(Some(&json!(true)), "wait", 600.0, 3600.0).unwrap(), Some(Duration::from_secs(600)));
        assert_eq!(wait_arg(Some(&json!(9000)), "wait", 600.0, 3600.0).unwrap(), Some(Duration::from_secs(3600)));
        assert_eq!(wait_arg(Some(&json!(false)), "wait", 600.0, 3600.0).unwrap(), None);
        assert!(wait_arg(Some(&json!("soon")), "wait", 600.0, 3600.0).is_err());
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(1_258_291), "1.2 MB");
    }
}
