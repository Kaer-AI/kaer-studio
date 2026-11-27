//! `job`: list, inspect, wait for and cancel background jobs (exports).

use crate::args::Args;
use crate::engine::Ctx;
use crate::media::jobs::{self, MAX_WAIT_S};
use crate::output::{Page, ToolOutput};
use kaer_core::{KaerError, Result};
use kaer_export::JobStatus;
use serde_json::json;
use std::time::Duration;

const KNOWN: &[&str] = &["list", "get", "wait", "cancel"];
/// Default `wait` timeout, seconds.
const DEFAULT_TIMEOUT_S: f64 = 60.0;
/// Jobs shown in the `list` text.
const LIST_LINES: usize = 20;

pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    match args.action("list")? {
        "list" => {
            args.only(&["action", "offset"])?;
            list(ctx, args)
        }
        "get" => {
            args.only(&["action", "id"])?;
            let info = ctx.engine.jobs().get(id(args)?).map_err(|e| e.at("id"))?;
            Ok(ToolOutput::json(jobs::job_line(&info), jobs::job_json(&info)))
        }
        "wait" => {
            args.only(&["action", "id", "timeout"])?;
            let id = id(args)?;
            let secs = args.f64("timeout")?.unwrap_or(DEFAULT_TIMEOUT_S);
            if !(0.0..=MAX_WAIT_S).contains(&secs) {
                return Err(KaerError::invalid(format!("timeout must be 0–{MAX_WAIT_S:.0} seconds")).at("timeout"));
            }
            let d = Duration::from_secs_f64(secs);
            Ok(jobs::report(jobs::wait(ctx, id, d, false)?, Some(d)))
        }
        "cancel" => {
            args.only(&["action", "id"])?;
            let id = id(args)?;
            let info = ctx.engine.jobs().cancel(id).map_err(|e| e.at("id"))?;
            let text = match info.status {
                JobStatus::Running => format!("{id} cancelling (it stops at the next frame)"),
                JobStatus::Cancelled => format!("{id} cancelled"),
                s => format!("{id} already {}; nothing to cancel", jobs::status_str(s)),
            };
            Ok(ToolOutput::json(text, jobs::job_json(&info)))
        }
        other => Err(crate::tools::bad_action(other, KNOWN)),
    }
}

fn id(args: &Args) -> Result<&str> {
    args.nonempty("id")?.ok_or_else(|| crate::args::missing("id").with_hint("list jobs with job {\"action\":\"list\"}"))
}

fn list(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    let page = Page::from_args(args, LIST_LINES, false)?;
    let all = ctx.engine.jobs().list();
    let running = all.iter().filter(|j| !j.status.is_terminal()).count();
    let mut lines = vec![format!("{} job{} ({running} active)", all.len(), if all.len() == 1 { "" } else { "s" })];
    let range = page.range(all.len());
    for j in &all[range.clone()] {
        let mut line = format!("- {}", jobs::job_line(j));
        if let Some(p) = j.result.as_ref().and_then(|r| r.path.as_ref()) {
            line.push_str(&format!(" → {}", p.display()));
        }
        lines.push(line);
    }
    lines.extend(page.more(all.len(), |o| crate::output::call_text("job", &[("action", json!("list")), ("offset", json!(o))])));
    // the app's Renders view lists every job; agents get the page the text shows
    let shown = if ctx.caller.is_person() { &all[..] } else { &all[range] };
    let data: Vec<_> = shown.iter().map(jobs::job_json).collect();
    Ok(ToolOutput::json(lines.join("\n"), json!({ "jobs": data })))
}
