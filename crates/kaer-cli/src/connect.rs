//! `kaer-studio connect [client] [--write]`: the exact MCP setup for a client.
//! With a live server: its HTTP URL + bearer header (and the stdio command,
//! which survives port/token changes). Without: the stdio command.
//! `--write` merges the stdio entry (no token in files that may be shared)
//! into the client's documented JSON config, after a backup.

use crate::cli::Client;
use crate::common::{exe_path, now_ms, Ctx};
use anyhow::{bail, Context, Result};
use kaer_store::ServerInfo;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The server name used in every client config.
pub const SERVER_NAME: &str = "kaer-studio";

/// What to connect to.
struct Setup {
    live: Option<ServerInfo>,
    command: String,
    args: Vec<String>,
}

impl Setup {
    fn mcp_url(&self) -> Option<String> {
        self.live.as_ref().map(|i| format!("http://127.0.0.1:{}/mcp", i.port))
    }

    fn bearer(&self) -> Option<String> {
        self.live.as_ref().map(|i| format!("Bearer {}", i.token))
    }

    fn stdio_line(&self) -> String {
        std::iter::once(self.command.as_str()).chain(self.args.iter().map(String::as_str)).map(shell_quote).collect::<Vec<_>>().join(" ")
    }
}

/// Run `connect`.
pub async fn run(ctx: &Ctx, client: Option<Client>, write: bool) -> Result<ExitCode> {
    let mut args = vec!["mcp".to_string()];
    args.extend(ctx.global_args());
    let setup = Setup { live: ctx.live().await, command: exe_path(), args };
    if write {
        return write_config(client, &setup);
    }
    match client {
        None => overview(&setup),
        Some(Client::ClaudeCode) => claude_code(&setup),
        Some(Client::Cursor) => print_json("~/.cursor/mcp.json", &json!({ "mcpServers": { SERVER_NAME: cursor_entry(&setup) } }), &setup, true),
        Some(Client::Vscode) => print_json(".vscode/mcp.json", &json!({ "servers": { SERVER_NAME: vscode_entry(&setup) } }), &setup, true),
        Some(Client::Json) => print_json("mcpServers JSON", &json!({ "mcpServers": { SERVER_NAME: generic_entry(&setup) } }), &setup, false),
        Some(Client::Codex) => codex(&setup),
    }
    Ok(ExitCode::SUCCESS)
}

fn overview(s: &Setup) {
    match (&s.live, s.mcp_url(), s.bearer()) {
        (Some(info), Some(url), Some(bearer)) => {
            println!("Kaer Studio is running at http://127.0.0.1:{} (pid {})", info.port, info.pid);
            println!("  http    {url}");
            println!("  header  Authorization: {bearer}");
        }
        _ => println!("Kaer Studio is not running: the stdio server runs the engine itself (or start one: kaer-studio serve)"),
    }
    println!("  stdio   {}", s.stdio_line());
    println!("Per client: kaer-studio connect claude-code|cursor|codex|vscode|json [--write]");
}

fn claude_code(s: &Setup) {
    if let (Some(url), Some(bearer)) = (s.mcp_url(), s.bearer()) {
        println!("# HTTP, this running studio:");
        println!("claude mcp add --transport http {SERVER_NAME} {url} --header \"Authorization: {bearer}\"");
        println!("# or stdio (joins the running studio; keeps working when the port or token changes):");
    }
    println!("claude mcp add {SERVER_NAME} -- {}", s.stdio_line());
}

fn codex(s: &Setup) {
    println!("# ~/.codex/config.toml (stdio; joins the running studio when there is one)");
    println!("[mcp_servers.{SERVER_NAME}]");
    println!("command = {}", toml_str(&s.command));
    let args: Vec<String> = s.args.iter().map(|a| toml_str(a)).collect();
    println!("args = [{}]", args.join(", "));
}

fn print_json(file: &str, v: &Value, s: &Setup, writable: bool) {
    println!("# {file}");
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
    if s.live.is_some() && writable {
        println!("# --write adds the stdio entry instead (no token on disk; joins the running studio)");
    }
}

fn stdio_entry(s: &Setup) -> Value {
    json!({ "command": s.command, "args": s.args })
}

fn cursor_entry(s: &Setup) -> Value {
    match (s.mcp_url(), s.bearer()) {
        (Some(url), Some(b)) => json!({ "url": url, "headers": { "Authorization": b } }),
        _ => stdio_entry(s),
    }
}

fn vscode_entry(s: &Setup) -> Value {
    match (s.mcp_url(), s.bearer()) {
        (Some(url), Some(b)) => json!({ "type": "http", "url": url, "headers": { "Authorization": b } }),
        _ => json!({ "type": "stdio", "command": s.command, "args": s.args }),
    }
}

fn generic_entry(s: &Setup) -> Value {
    match (s.mcp_url(), s.bearer()) {
        (Some(url), Some(b)) => json!({ "type": "http", "url": url, "headers": { "Authorization": b } }),
        _ => stdio_entry(s),
    }
}

// ───────────────────────────── --write ─────────────────────────────

fn home() -> Result<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    match std::env::var_os(var) {
        Some(h) if !h.is_empty() => Ok(PathBuf::from(h)),
        _ => bail!("cannot find your home folder (${var} is not set)"),
    }
}

fn write_config(client: Option<Client>, s: &Setup) -> Result<ExitCode> {
    let cwd = std::env::current_dir().context("no current folder")?;
    let (path, key, entry) = match client {
        Some(Client::ClaudeCode) => (cwd.join(".mcp.json"), "mcpServers", stdio_entry(s)),
        Some(Client::Cursor) => (home()?.join(".cursor").join("mcp.json"), "mcpServers", stdio_entry(s)),
        Some(Client::Vscode) => {
            (cwd.join(".vscode").join("mcp.json"), "servers", json!({ "type": "stdio", "command": s.command, "args": s.args }))
        }
        Some(Client::Codex) => {
            eprintln!("Codex keeps MCP servers in ~/.codex/config.toml (TOML); add these lines by hand:");
            codex(s);
            return Ok(ExitCode::from(1));
        }
        Some(Client::Json) | None => {
            eprintln!("--write needs a client with a JSON config file: claude-code (./.mcp.json), cursor (~/.cursor/mcp.json), vscode (./.vscode/mcp.json)");
            return Ok(ExitCode::from(1));
        }
    };
    match merge_entry(&path, key, SERVER_NAME, &entry)? {
        Merge::Unchanged => println!("{} already has the {SERVER_NAME} server", path.display()),
        Merge::Written { backup } => {
            println!("wrote {SERVER_NAME} into {} (stdio: {})", path.display(), s.stdio_line());
            if let Some(b) = backup {
                println!("backup: {}", b.display());
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// What [`merge_entry`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum Merge {
    /// The entry was already there.
    Unchanged,
    /// Written; the previous file was copied to `backup`.
    Written { backup: Option<PathBuf> },
}

/// Set `root[key][name] = entry` in the JSON file at `path`, keeping every
/// other key. The old file is backed up first; the write is atomic. A file
/// that does not parse as JSON (e.g. with comments) is left untouched.
pub fn merge_entry(path: &Path, key: &str, name: &str, entry: &Value) -> Result<Merge> {
    let existing = match std::fs::read_to_string(path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).with_context(|| format!("could not read {}", path.display())),
    };
    let mut root: Value = match existing.as_deref().map(str::trim) {
        None | Some("") => Value::Object(Map::new()),
        Some(t) => serde_json::from_str(t).with_context(|| {
            format!("{} is not plain JSON (comments?) — left untouched; add the entry by hand (kaer-studio connect without --write prints it)", path.display())
        })?,
    };
    let Some(obj) = root.as_object_mut() else { bail!("{} is not a JSON object — left untouched", path.display()) };
    let servers = obj.entry(key.to_string()).or_insert_with(|| Value::Object(Map::new()));
    let Some(servers) = servers.as_object_mut() else { bail!("\"{key}\" in {} is not an object — left untouched", path.display()) };
    if servers.get(name) == Some(entry) {
        return Ok(Merge::Unchanged);
    }
    servers.insert(name.to_string(), entry.clone());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("could not create {}", parent.display()))?;
    }
    let backup = match existing {
        Some(_) => {
            let b = PathBuf::from(format!("{}.kaer-backup-{}", path.display(), now_ms()));
            std::fs::copy(path, &b).with_context(|| format!("could not back up {}", path.display()))?;
            Some(b)
        }
        None => None,
    };
    let tmp = PathBuf::from(format!("{}.kaer-tmp", path.display()));
    let text = serde_json::to_string_pretty(&root)? + "\n";
    std::fs::write(&tmp, text).with_context(|| format!("could not write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("could not replace {}", path.display()))?;
    Ok(Merge::Written { backup })
}

/// Quote for a POSIX shell when needed.
fn shell_quote(s: &str) -> String {
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_./:=@-+,".contains(&b)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// A TOML basic string.
fn toml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_keeps_other_servers_and_backs_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("mcp.json");
        let entry = json!({"command": "/bin/kaer-studio", "args": ["mcp"]});
        assert_eq!(merge_entry(&path, "mcpServers", "kaer-studio", &entry).unwrap(), Merge::Written { backup: None });
        assert_eq!(merge_entry(&path, "mcpServers", "kaer-studio", &entry).unwrap(), Merge::Unchanged);

        std::fs::write(&path, r#"{"mcpServers": {"other": {"command": "x"}}, "theme": 1}"#).unwrap();
        let Merge::Written { backup: Some(b) } = merge_entry(&path, "mcpServers", "kaer-studio", &entry).unwrap() else { panic!("expected a backup") };
        assert!(std::fs::read_to_string(&b).unwrap().contains("other"));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["mcpServers"]["other"]["command"], "x");
        assert_eq!(v["mcpServers"]["kaer-studio"], entry);
        assert_eq!(v["theme"], 1);

        std::fs::write(&path, "// comment\n{}").unwrap();
        assert!(merge_entry(&path, "mcpServers", "kaer-studio", &entry).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "// comment\n{}", "unparseable files are left alone");
    }

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("/usr/bin/kaer-studio"), "/usr/bin/kaer-studio");
        assert_eq!(shell_quote("/Volumes/My Disk/kaer"), "'/Volumes/My Disk/kaer'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(toml_str("C:\\a \"b\""), "\"C:\\\\a \\\"b\\\"\"");
    }

    #[test]
    fn entries() {
        let s = Setup { live: None, command: "/k".into(), args: vec!["mcp".into()] };
        assert_eq!(cursor_entry(&s), json!({"command": "/k", "args": ["mcp"]}));
        assert_eq!(vscode_entry(&s)["type"], "stdio");
        let s = Setup {
            live: Some(ServerInfo { pid: 1, port: 4777, token: "t".into(), version: "0".into(), started_ms: 0 }),
            command: "/k".into(),
            args: vec!["mcp".into()],
        };
        assert_eq!(cursor_entry(&s)["url"], "http://127.0.0.1:4777/mcp");
        assert_eq!(vscode_entry(&s)["headers"]["Authorization"], "Bearer t");
    }
}
