//! The `ext` handler: dispatch plus the agent actions `servers`, `tools`,
//! `describe` and `call`.

use super::person;
use super::result::{self, Placement};
use super::state::{mcp_error, name_part, state_parts};
use crate::tools::scene::shared::plural;
use crate::args::{missing, truncate_chars, Args};
use crate::engine::Ctx;
use crate::output::{Page, ToolOutput};
use kaer_core::{KaerError, Result};
use kaer_mcp::{ConnectionSnapshot, ConnectionState, Tool};
use serde_json::{json, Map, Value};
use std::time::Duration;

/// Actions agents may call.
const AGENT_ACTIONS: &[&str] = &["servers", "tools", "describe", "call"];
/// Every action.
const ALL_ACTIONS: &[&str] =
    &["servers", "tools", "describe", "call", "add", "update", "remove", "enable", "disable", "restart", "import", "trust", "untrust", "log"];

/// Longest tool description in `tools` text.
const TOOL_LINE_CHARS: usize = 120;
/// Servers, tools and argument lines listed in one result.
const LIST_LINES: usize = 40;
/// Slack on top of the server's own call timeout before we give up waiting.
const CALL_SLACK: Duration = Duration::from_secs(5);

pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    match args.action("servers")? {
        "servers" => servers(ctx, args),
        "tools" => tools(ctx, args),
        "describe" => describe(ctx, args),
        "call" => call(ctx, args),
        other if person::ACTIONS.contains(&other) => person::run(ctx, args, other),
        other => {
            let known = if ctx.caller.is_person() { ALL_ACTIONS } else { AGENT_ACTIONS };
            Err(crate::tools::bad_action(other, known))
        }
    }
}

// ───────────────────────────── servers ─────────────────────────────

fn servers(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action"])?;
    let ext = &ctx.engine.ext;
    let snaps = ext.snapshots();
    if snaps.is_empty() {
        return Ok(ToolOutput::json(
            "no external servers connected\nhint: the person adds MCP servers in the app (Connections)",
            json!({ "servers": [] }),
        ));
    }
    let ready = snaps.iter().filter(|s| s.state == ConnectionState::Ready).count();
    let specs = ext.hub().specs();
    let mut text = format!("{} · {ready} ready", plural(snaps.len(), "server"));
    for s in snaps.iter().take(LIST_LINES) {
        text.push('\n');
        text.push_str(&server_line(s, &named(&specs, &s.id)));
    }
    if snaps.len() > LIST_LINES {
        text.push_str(&format!("\n… {} more (data.servers has them all)", snaps.len() - LIST_LINES));
    }
    if ready > 0 {
        text.push_str("\nhint: ext {\"action\":\"tools\",\"server\":\"…\"} lists a server's tools");
    }
    let rows = ext.rows();
    let rows: Vec<Value> = if ctx.caller.is_person() { rows } else { rows.iter().map(agent_row).collect() };
    Ok(ToolOutput::json(text, json!({ "servers": rows })))
}

/// Fields of a connection row agents get. Commands, args, cwd, env names,
/// URLs, header names and the command summary stay with the person (args
/// and URLs often carry credentials).
const AGENT_ROW_KEYS: &[&str] = &["id", "name", "transport", "state", "error", "tools", "trusted", "enabled"];

/// A connection row reduced to [`AGENT_ROW_KEYS`].
fn agent_row(row: &Value) -> Value {
    let m: Map<String, Value> = AGENT_ROW_KEYS.iter().filter_map(|k| row.get(*k).map(|v| (k.to_string(), v.clone()))).collect();
    Value::Object(m)
}

/// `id` plus ` "Name"` when the name is more than the id spelled out.
fn named(specs: &[kaer_mcp::ConnectionSpec], id: &str) -> String {
    match specs.iter().find(|s| s.id == id) {
        Some(s) => format!("{id}{}", name_part(s)),
        None => id.to_string(),
    }
}

/// `image-gen ready · 3 tools · trusted` / `server-pytextures "textures" ready · 1 tool`
/// / `refs error: …` (`who`: the id with its name).
fn server_line(s: &ConnectionSnapshot, who: &str) -> String {
    let (state, error) = state_parts(&s.state);
    let mut line = format!("{who} {state}");
    if let Some(e) = error {
        line.push_str(&format!(": {e}"));
    }
    if s.state == ConnectionState::Ready {
        line.push_str(&format!(" · {}", plural(s.tools.len(), "tool")));
    }
    if s.trusted {
        line.push_str(" · trusted");
    }
    line
}

// ───────────────────────────── tools ─────────────────────────────

/// The connection `server` names (id or name) and its ready tools (cached by
/// the hub), or a located error.
fn ready_tools(ctx: &Ctx, server: &str) -> Result<(String, Vec<Tool>)> {
    let ext = &ctx.engine.ext;
    let server = ext.resolve(server, "server")?;
    let server = server.as_str();
    let tools = ext.hub().tools(server).map_err(|e| {
        let err = mcp_error(e, "server");
        let state = ext.hub().state(server).ok();
        match state {
            Some(ConnectionState::Connecting) => err.with_hint("it is still connecting: retry in a few seconds"),
            Some(ConnectionState::Disabled) => err.with_hint("the person turned it off; ask them to enable it in Connections"),
            Some(ConnectionState::Error { message }) => {
                KaerError::conflict(format!("server \"{server}\" is not connected: {message}")).at("server").with_hint("ask the person to fix it in Connections")
            }
            _ => err,
        }
    })?;
    Ok((server.to_string(), tools))
}

fn tools(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "server", "offset"])?;
    let page = Page::from_args(args, LIST_LINES, false)?;
    let ext = &ctx.engine.ext;
    let snaps = ext.snapshots();
    let picked: Vec<&ConnectionSnapshot> = match args.nonempty("server")? {
        Some(key) => {
            let (id, _) = ready_tools(ctx, key)?;
            snaps.iter().filter(|s| s.id == id).collect()
        }
        None => snaps.iter().filter(|s| s.state == ConnectionState::Ready).collect(),
    };
    if picked.is_empty() {
        let hint = if snaps.is_empty() { "the person adds MCP servers in the app (Connections)" } else { "ext {\"action\":\"servers\"} shows their states" };
        return Ok(ToolOutput::json(format!("no ready servers\nhint: {hint}"), json!({ "tools": [] })));
    }
    let total: usize = picked.iter().map(|s| s.tools.len()).sum();
    let specs = ext.hub().specs();
    let mut text = format!("{} on {}", plural(total, "tool"), plural(picked.len(), "server"));
    let mut rows = Vec::new();
    // one numbering across the servers: the page lists tools range.start..range.end
    let range = page.range(total);
    let person = ctx.caller.is_person();
    let mut i = 0;
    for s in &picked {
        let first = i;
        let listed = s.tools.iter().enumerate().any(|(k, _)| range.contains(&(first + k)));
        if listed {
            if let Some(instr) = s.instructions.as_deref().map(str::trim).filter(|i| !i.is_empty()) {
                text.push_str(&format!("\n{} says: {}", named(&specs, &s.id), truncate_chars(&one_line(instr), 400)));
            }
        }
        for t in &s.tools {
            let shown = range.contains(&i);
            i += 1;
            let desc = t.description.as_deref().map(one_line).unwrap_or_default();
            if shown {
                text.push_str(&format!("\n- {}/{}", s.id, t.name));
                if !desc.is_empty() {
                    text.push_str(&format!(" — {}", truncate_chars(&desc, TOOL_LINE_CHARS)));
                }
            }
            // the app's Connections view lists every tool; agents get the page
            if shown || person {
                rows.push(json!({ "server": s.id, "name": t.name, "title": t.title, "description": desc }));
            }
        }
    }
    let next = |o: usize| {
        let mut members = vec![("action", json!("tools"))];
        if let Some(sv) = args.get("server") {
            members.push(("server", sv.clone()));
        }
        members.push(("offset", json!(o)));
        crate::output::call_text("ext", &members)
    };
    if let Some(more) = page.more(total, next) {
        text.push('\n');
        text.push_str(&more);
    }
    text.push_str("\nhint: ext {\"action\":\"describe\",\"server\":\"…\",\"tool\":\"…\"} shows a tool's arguments");
    Ok(ToolOutput::json(text, json!({ "tools": rows })))
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ───────────────────────────── describe ─────────────────────────────

/// The tool `name` among `tools`, or `not_found` with did-you-mean.
fn find_tool<'a>(server: &str, tools: &'a [Tool], name: &str) -> Result<&'a Tool> {
    if let Some(t) = tools.iter().find(|t| t.name == name) {
        return Ok(t);
    }
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    let err = KaerError::not_found(format!("server \"{server}\" has no tool \"{name}\"")).at("tool");
    Err(match kaer_core::props::suggest(name, &names) {
        Some(s) => err.with_hint(format!("did you mean \"{s}\"?")),
        None => err.with_hint(format!("tools: {}", names.join(", "))),
    })
}

fn describe(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "server", "tool"])?;
    let key = args.nonempty("server")?.ok_or_else(|| missing("server"))?;
    let name = args.nonempty("tool")?.ok_or_else(|| missing("tool"))?;
    let (server, tools) = ready_tools(ctx, key)?;
    let server = server.as_str();
    let t = find_tool(server, &tools, name)?;
    let mut text = format!("{server}/{}", t.name);
    if let Some(d) = t.description.as_deref().map(one_line).filter(|d| !d.is_empty()) {
        text.push_str(&format!(" — {}", truncate_chars(&d, 600)));
    }
    let lines = schema_lines(&t.input_schema);
    if lines.is_empty() {
        text.push_str("\nargs: none");
    } else {
        text.push_str("\nargs:");
        for l in lines.iter().take(LIST_LINES) {
            text.push_str("\n  ");
            text.push_str(l);
        }
        if lines.len() > LIST_LINES {
            text.push_str(&format!("\n  … {} more (data.input_schema has them all)", lines.len() - LIST_LINES));
        }
    }
    let data = json!({
        "server": server,
        "tool": t.name,
        "title": t.title,
        "description": t.description,
        "input_schema": t.input_schema,
        "annotations": t.annotations,
    });
    Ok(ToolOutput::json(text, data))
}

/// One line per top-level argument: `prompt string (required) — what to draw`.
pub(crate) fn schema_lines(schema: &Value) -> Vec<String> {
    let Some(props) = schema.get("properties").and_then(Value::as_object) else { return Vec::new() };
    let required: Vec<&str> = schema.get("required").and_then(Value::as_array).map(|r| r.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    props
        .iter()
        .map(|(k, p)| {
            let mut line = format!("{k} {}", type_word(p));
            if required.contains(&k.as_str()) {
                line.push_str(" (required)");
            }
            if let Some(d) = p.get("default") {
                line.push_str(&format!(" default {}", truncate_chars(&d.to_string(), 40)));
            }
            if let Some(desc) = p.get("description").and_then(Value::as_str).map(one_line).filter(|d| !d.is_empty()) {
                line.push_str(&format!(" — {}", truncate_chars(&desc, 160)));
            }
            line
        })
        .collect()
}

fn type_word(p: &Value) -> String {
    if let Some(options) = p.get("enum").and_then(Value::as_array) {
        let opts: Vec<String> = options.iter().map(|o| o.as_str().map(str::to_string).unwrap_or_else(|| o.to_string())).collect();
        return format!("one of {}", truncate_chars(&opts.join("|"), 120));
    }
    match p.get("type") {
        Some(Value::String(t)) if t == "array" => {
            let item = p.get("items").map(type_word).unwrap_or_else(|| "any".into());
            format!("array of {item}")
        }
        Some(Value::String(t)) => t.clone(),
        Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("|"),
        _ if p.get("anyOf").is_some() || p.get("oneOf").is_some() => "any of several shapes".into(),
        _ => "any".into(),
    }
}

// ───────────────────────────── call ─────────────────────────────

fn call(ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    args.only(&["action", "server", "tool", "args", "place", "project"])?;
    let key = args.nonempty("server")?.ok_or_else(|| missing("server").with_hint("ext {\"action\":\"servers\"} lists them"))?;
    let name = args.nonempty("tool")?.ok_or_else(|| missing("tool").with_hint("ext {\"action\":\"tools\"} lists them"))?.to_string();
    let tool_args: Map<String, Value> = args.object("args")?.cloned().unwrap_or_default();
    let (server, tools) = ready_tools(ctx, key)?;
    let def = find_tool(&server, &tools, &name)?;
    crate::catalog::validate(&def.input_schema, &Value::Object(tool_args.clone())).map_err(|e| {
        e.at("args").with_hint(format!("ext {{\"action\":\"describe\",\"server\":\"{server}\",\"tool\":\"{name}\"}} shows the arguments"))
    })?;
    // Resolve where images go before the (possibly slow, paid) call.
    let placement = match args.object("place")? {
        Some(p) => Some(Placement::resolve(ctx, args, p)?),
        None => None,
    };
    let project = match &placement {
        Some(p) => Some(p.project.clone()),
        None => ctx.project(args).ok(),
    };
    let ext = &ctx.engine.ext;
    let limit = ext.hub().spec(&server).map(|s| s.timeout()).unwrap_or(Duration::from_secs(120)) + CALL_SLACK;
    let hub = ext.hub().clone();
    let (id, tool) = (server.clone(), name.clone());
    let outcome = ext.block_on(ctx, limit, async move { hub.call(&id, &tool, Value::Object(tool_args), None).await })?;
    let res = outcome.map_err(|e| mcp_error(e, "tool"))?;
    let who = result::Who { id: server.clone(), label: ext.label(&server) };
    result::finish(ctx, &who, &name, res, project.as_deref(), placement.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_rows_leave_out_commands_and_urls() {
        let full = json!({
            "id": "img", "name": "Img", "transport": "stdio", "command": "npx", "args": ["--api-key", "sk-1"],
            "env": {"TOKEN": "***"}, "cwd": "/x", "summary": "npx --api-key sk-1", "url": null, "headers": {},
            "state": "ready", "error": null, "tools": 2, "trusted": false, "enabled": true, "timeout_s": 120
        });
        let row = agent_row(&full);
        let keys: Vec<&str> = row.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys.len(), AGENT_ROW_KEYS.len(), "{row}");
        assert!(!row.to_string().contains("sk-1"), "{row}");
        assert_eq!(row["tools"], 2);
    }

    #[test]
    fn schema_summary() {
        let s = json!({
            "type": "object",
            "properties": {
                "prompt": {"type": "string", "description": "What to draw"},
                "size": {"enum": ["512", "1024"], "default": "512"},
                "tags": {"type": "array", "items": {"type": "string"}},
                "seed": {"type": ["integer", "null"]}
            },
            "required": ["prompt"]
        });
        let lines = schema_lines(&s);
        assert_eq!(lines[0], "prompt string (required) — What to draw");
        assert_eq!(lines[1], "size one of 512|1024 default \"512\"");
        assert_eq!(lines[2], "tags array of string");
        assert_eq!(lines[3], "seed integer|null");
        assert!(schema_lines(&json!({"type": "object"})).is_empty());
    }
}
