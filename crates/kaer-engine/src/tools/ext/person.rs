//! Person-only `ext` actions: managing the person's external MCP servers.
//! These skip the catalog schema, so every argument is checked here.
//!
//! Secrets: the app only ever sees `***` for env/header values. In `update`,
//! a value of `***` keeps the stored value for that key, and a URL equal to
//! the redacted stored URL keeps the stored URL.

use super::state::mcp_error;
use crate::args::{missing, Args};
use crate::engine::Ctx;
use crate::output::ToolOutput;
use crate::tools::scene::shared::plural;
use kaer_core::{KaerError, Result};
use kaer_mcp::{ConnectionSpec, TransportSpec};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// The person-only actions.
pub(crate) const ACTIONS: &[&str] = &["add", "update", "remove", "enable", "disable", "restart", "import", "trust", "untrust", "log"];

/// The placeholder the app shows (and sends back) for secret values.
const REDACTED: &str = "***";

const SPEC_FIELDS: &[&str] =
    &["action", "id", "name", "transport", "command", "args", "env", "cwd", "url", "headers", "enabled", "trusted", "timeout_s"];

pub(crate) fn run(ctx: &Ctx, args: &Args, action: &str) -> Result<ToolOutput> {
    ctx.caller.require_person(&format!("ext {action}"))?;
    match action {
        "add" => add(ctx, args),
        "update" => update(ctx, args),
        "remove" => remove(ctx, args),
        "enable" => toggle(ctx, args, true),
        "disable" => toggle(ctx, args, false),
        "restart" => restart(ctx, args),
        "import" => import(ctx, args),
        "trust" => trust(ctx, args, true),
        "untrust" => trust(ctx, args, false),
        "log" => log(ctx, args),
        other => Err(crate::tools::bad_action(other, ACTIONS)),
    }
}

/// The connection `id` names: an id or a name (see `ExtState::resolve`).
fn id_arg(ctx: &Ctx, args: &Args) -> Result<String> {
    let key = args.nonempty("id")?.ok_or_else(|| missing("id").with_hint("ext {\"action\":\"servers\"} lists the ids"))?;
    ctx.engine.ext.resolve(key, "id")
}

/// The row of `id` for `data`, after a change.
fn row_out(ctx: &Ctx, id: &str, text: String) -> ToolOutput {
    let row = ctx.engine.ext.row(id).unwrap_or(Value::Null);
    ToolOutput::json(text, json!({ "connection": row }))
}

fn state_word(ctx: &Ctx, id: &str) -> String {
    ctx.engine.ext.hub().state(id).map(|s| super::state::state_parts(&s).0.to_string()).unwrap_or_else(|_| "unknown".into())
}

// ───────────────────────────── add / update ─────────────────────────────

fn add(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(SPEC_FIELDS)?;
    let ext = &ctx.engine.ext;
    let name = args.nonempty("name")?.ok_or_else(|| missing("name").with_hint("a display name, e.g. \"Image generator\""))?;
    let transport = transport(args, None)?;
    let base = kaer_mcp::hub::slugify(args.nonempty("id")?.unwrap_or(name));
    let taken = ext.ids();
    let id = kaer_core::ids::unique_id(&base, |c| taken.iter().any(|t| t == c));
    let mut spec = ConnectionSpec::new(id.clone(), name, transport);
    apply_flags(args, &mut spec)?;
    spec.validate().map_err(|e| mcp_error(e, "command"))?;
    let prepared = ext.prepare(spec);
    ext.with_runtime(|| ext.hub().add(prepared)).map_err(|e| mcp_error(e, "id"))?;
    ext.save()?;
    let text = format!("added {id} · {}", state_word(ctx, &id));
    Ok(row_out(ctx, &id, text))
}

fn update(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(SPEC_FIELDS)?;
    let ext = &ctx.engine.ext;
    let id = id_arg(ctx, args)?;
    let id = id.as_str();
    let mut spec = ext.spec(id, "id")?;
    if let Some(name) = args.nonempty("name")? {
        spec.name = name.to_string();
    }
    let touches_transport = ["transport", "command", "args", "env", "cwd", "url", "headers"].iter().any(|k| args.has(k));
    if touches_transport {
        spec.transport = transport(args, Some(&spec.transport))?;
    }
    apply_flags(args, &mut spec)?;
    spec.validate().map_err(|e| mcp_error(e, "command"))?;
    let prepared = ext.prepare(spec);
    ext.with_runtime(|| ext.hub().update(prepared)).map_err(|e| mcp_error(e, "id"))?;
    ext.save()?;
    Ok(row_out(ctx, id, format!("updated {id} · {}", state_word(ctx, id))))
}

/// `enabled`, `trusted`, `timeout_s`.
fn apply_flags(args: &Args, spec: &mut ConnectionSpec) -> Result<()> {
    if let Some(e) = args.bool("enabled")? {
        spec.enabled = e;
    }
    if let Some(t) = args.bool("trusted")? {
        spec.trusted = t;
    }
    if args.has("timeout_s") {
        let t = args.u64("timeout_s")?.filter(|t| (1..=3600).contains(t));
        spec.timeout_s = Some(t.ok_or_else(|| KaerError::invalid("timeout_s must be 1–3600 seconds").at("timeout_s"))?);
    }
    Ok(())
}

/// Build the transport from the arguments, merging into `existing` (update).
fn transport(args: &Args, existing: Option<&TransportSpec>) -> Result<TransportSpec> {
    let kind = match args.nonempty("transport")? {
        Some(k @ ("stdio" | "http" | "sse")) => k.to_string(),
        Some(other) => {
            return Err(KaerError::invalid(format!("unknown transport \"{other}\"")).at("transport").with_hint("use stdio, http or sse"));
        }
        None if args.has("command") => "stdio".into(),
        None if args.has("url") => "http".into(),
        None => match existing {
            Some(t) => t.kind().to_string(),
            None => {
                return Err(KaerError::invalid("say how to reach the server")
                    .at("command")
                    .with_hint("pass command (+ args, env) for a local server, or url (+ headers) for a remote one"));
            }
        },
    };
    let same_kind = existing.filter(|t| t.kind() == kind);
    if kind == "stdio" {
        let (old_cmd, old_args, old_env, old_cwd) = match same_kind {
            Some(TransportSpec::Stdio { command, args, env, cwd }) => (Some(command.clone()), args.clone(), env.clone(), cwd.clone()),
            _ => (None, Vec::new(), BTreeMap::new(), None),
        };
        let command = match args.nonempty("command")? {
            Some(c) => c.to_string(),
            None => old_cmd.ok_or_else(|| missing("command").with_hint("the program to run, e.g. \"npx\""))?,
        };
        let argv = args.strings("args")?.unwrap_or(old_args);
        let env = match args.object("env")? {
            Some(m) => secret_map(m, &old_env, "env")?,
            None => old_env,
        };
        let cwd = if args.has("cwd") { args.nonempty("cwd")?.map(str::to_string) } else { old_cwd };
        return Ok(TransportSpec::Stdio { command, args: argv, env, cwd });
    }
    let (old_url, old_headers) = match same_kind {
        Some(TransportSpec::Http { url, headers }) | Some(TransportSpec::Sse { url, headers }) => (Some(url.clone()), headers.clone()),
        _ => (None, BTreeMap::new()),
    };
    let url = match (args.nonempty("url")?, &old_url) {
        (Some(u), Some(old)) if u == kaer_mcp::client::redact_url(old) => old.clone(),
        (Some(u), _) => u.to_string(),
        (None, Some(old)) => old.clone(),
        (None, None) => return Err(missing("url").with_hint("the server's MCP endpoint, e.g. http://127.0.0.1:8080/mcp")),
    };
    let headers = match args.object("headers")? {
        Some(m) => secret_map(m, &old_headers, "headers")?,
        None => old_headers,
    };
    Ok(if kind == "sse" { TransportSpec::Sse { url, headers } } else { TransportSpec::Http { url, headers } })
}

/// `{KEY: value}` → strings; `***` keeps the stored value; `null` drops the key.
fn secret_map(m: &Map<String, Value>, old: &BTreeMap<String, String>, at: &str) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for (k, v) in m {
        if k.trim().is_empty() {
            return Err(KaerError::invalid("empty name").at(format!("{at}.{k}")));
        }
        let value = match v {
            Value::Null => continue,
            Value::String(s) if s == REDACTED => match old.get(k) {
                Some(o) => o.clone(),
                None => return Err(KaerError::invalid(format!("no stored value for {k}")).at(format!("{at}.{k}")).with_hint("type the real value")),
            },
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            other => {
                return Err(KaerError::invalid(format!("expected a string, got {}", crate::args::kind_of(other))).at(format!("{at}.{k}")));
            }
        };
        out.insert(k.clone(), value);
    }
    Ok(out)
}

// ───────────────────────────── lifecycle ─────────────────────────────

fn remove(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "id"])?;
    let ext = &ctx.engine.ext;
    let id = id_arg(ctx, args)?;
    let id = id.as_str();
    ext.hub().remove(id).map_err(|e| mcp_error(e, "id"))?;
    ext.save()?;
    Ok(ToolOutput::json(format!("removed {id}"), json!({ "id": id })))
}

fn toggle(ctx: &Ctx, args: &Args, on: bool) -> Result<ToolOutput> {
    args.only(&["action", "id"])?;
    let ext = &ctx.engine.ext;
    let id = id_arg(ctx, args)?;
    let id = id.as_str();
    let r = ext.with_runtime(|| if on { ext.hub().enable(id) } else { ext.hub().disable(id) });
    r.map_err(|e| mcp_error(e, "id"))?;
    ext.save()?;
    let word = if on { "enabled" } else { "disabled" };
    Ok(row_out(ctx, id, format!("{word} {id} · {}", state_word(ctx, id))))
}

fn restart(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "id"])?;
    let ext = &ctx.engine.ext;
    let id = id_arg(ctx, args)?;
    let id = id.as_str();
    ext.with_runtime(|| ext.hub().restart(id)).map_err(|e| mcp_error(e, "id"))?;
    Ok(row_out(ctx, id, format!("restarting {id} · {}", state_word(ctx, id))))
}

fn trust(ctx: &Ctx, args: &Args, on: bool) -> Result<ToolOutput> {
    args.only(&["action", "id"])?;
    let id = id_arg(ctx, args)?;
    let id = id.as_str();
    ctx.engine.ext.set_trusted(id, on)?;
    let text = if on { format!("{id} is trusted: the assistant calls it without asking") } else { format!("{id} is untrusted: the assistant asks first") };
    Ok(row_out(ctx, id, text))
}

/// Import a standard `{"mcpServers": {…}}` JSON (or any shape
/// `kaer_mcp::parse_import` reads). All or nothing; taken ids get `-2`, `-3`.
fn import(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "json"])?;
    let ext = &ctx.engine.ext;
    let text = match args.get("json") {
        Some(Value::String(s)) => s.clone(),
        Some(v @ Value::Object(_)) | Some(v @ Value::Array(_)) => v.to_string(),
        Some(other) => return Err(KaerError::invalid(format!("expected JSON text or an object, got {}", crate::args::kind_of(other))).at("json")),
        None => return Err(missing("json").with_hint("paste a config like {\"mcpServers\": {\"name\": {\"command\": \"npx\", \"args\": [\"…\"]}}}")),
    };
    let specs = kaer_mcp::parse_import(&text).map_err(|e| mcp_error(e, "json"))?;
    if specs.is_empty() {
        return Err(KaerError::invalid("no servers in the JSON").at("json").with_hint("expected {\"mcpServers\": {name: {command | url}}}"));
    }
    let mut taken = ext.ids();
    let mut ready = Vec::with_capacity(specs.len());
    for (i, mut s) in specs.into_iter().enumerate() {
        s.validate().map_err(|e| mcp_error(e, &format!("json.servers[{i}]")))?;
        s.id = kaer_core::ids::unique_id(&s.id, |c| taken.iter().any(|t| t == c));
        taken.push(s.id.clone());
        ready.push(s);
    }
    let ids: Vec<String> = ready.iter().map(|s| s.id.clone()).collect();
    for s in ready {
        let prepared = ext.prepare(s);
        ext.with_runtime(|| ext.hub().add(prepared)).map_err(|e| mcp_error(e, "json"))?;
    }
    ext.save()?;
    let rows: Vec<Value> = ids.iter().filter_map(|id| ext.row(id)).collect();
    Ok(ToolOutput::json(format!("imported {}: {}", plural(ids.len(), "server"), ids.join(", ")), json!({ "ids": ids, "connections": rows })))
}

/// Recent stderr lines of a stdio server (`lines`, default 40, at most 200).
fn log(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "id", "lines"])?;
    let ext = &ctx.engine.ext;
    let id = id_arg(ctx, args)?;
    let id = id.as_str();
    let n = args.u32("lines")?.unwrap_or(40).clamp(1, 200) as usize;
    let tail: Vec<String> = ext.snapshots().into_iter().find(|s| s.id == id).map(|s| s.stderr_tail).unwrap_or_default();
    let lines: Vec<String> = tail[tail.len().saturating_sub(n)..].to_vec();
    let mut text = format!("{id} log · {}", plural(lines.len(), "line"));
    for l in &lines {
        text.push('\n');
        text.push_str(l);
    }
    Ok(ToolOutput::json(text, json!({ "id": id, "lines": lines })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_keep_stored_values() {
        let old: BTreeMap<String, String> = [("KEY".to_string(), "s3cret".to_string())].into();
        let m: Map<String, Value> = serde_json::from_value(json!({"KEY": "***", "N": 3, "GONE": null})).unwrap();
        let out = secret_map(&m, &old, "env").unwrap();
        assert_eq!(out.get("KEY").map(String::as_str), Some("s3cret"));
        assert_eq!(out.get("N").map(String::as_str), Some("3"));
        assert!(!out.contains_key("GONE"));
        let bad: Map<String, Value> = serde_json::from_value(json!({"NEW": "***"})).unwrap();
        assert_eq!(secret_map(&bad, &old, "env").unwrap_err().at.as_deref(), Some("env.NEW"));
    }

    #[test]
    fn transports_from_args() {
        let a = Args::new(json!({"command": "npx", "args": ["-y", "srv"], "env": {"K": "v"}})).unwrap();
        let t = transport(&a, None).unwrap();
        assert_eq!(t.kind(), "stdio");
        let a = Args::new(json!({"url": "http://127.0.0.1:9/mcp"})).unwrap();
        assert_eq!(transport(&a, None).unwrap().kind(), "http");
        let a = Args::new(json!({})).unwrap();
        assert_eq!(transport(&a, None).unwrap_err().at.as_deref(), Some("command"));
        // update keeps a redacted URL
        let old = TransportSpec::Http { url: "http://h/mcp?key=abc".into(), headers: BTreeMap::new() };
        let a = Args::new(json!({"url": kaer_mcp::client::redact_url("http://h/mcp?key=abc")})).unwrap();
        match transport(&a, Some(&old)).unwrap() {
            TransportSpec::Http { url, .. } => assert_eq!(url, "http://h/mcp?key=abc"),
            other => panic!("{other:?}"),
        }
    }
}
