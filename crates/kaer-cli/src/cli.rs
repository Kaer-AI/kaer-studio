//! Command-line interface (clap derive).

use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

/// Kaer Studio — a creative studio built for AI agents: paintings,
/// illustrations, storyboards and anime shots.
#[derive(Debug, Parser)]
#[command(name = "kaer-studio", version, about, long_about = None, propagate_version = true)]
pub struct Cli {
    /// Workspace folder (same as KAER_STUDIO_HOME; default ~/Kaer Studio).
    #[arg(long, global = true, value_name = "DIR")]
    pub workspace: Option<PathBuf>,
    /// Config folder (same as KAER_STUDIO_CONFIG).
    #[arg(long, global = true, value_name = "DIR")]
    pub config: Option<PathBuf>,
    /// More logging on stderr (-v debug, -vv trace). stdout stays data only.
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,
    #[command(subcommand)]
    pub command: Command,
}

/// Subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Run the studio headless: engine + local server (UI, MCP, API) until Ctrl-C.
    Serve {
        /// Port on 127.0.0.1 (default: settings, 4777; 0 = any free port).
        #[arg(long)]
        port: Option<u16>,
        /// Serve the UI from this folder (a built apps/studio/dist).
        #[arg(long, value_name = "DIR")]
        ui: Option<PathBuf>,
        /// Open the app in the browser.
        #[arg(long)]
        open: bool,
    },
    /// Open the running studio in the browser, signed in as you.
    Open {
        /// Print a one-time sign-in link instead (it signs in as you once: keep it from agents).
        #[arg(long)]
        print: bool,
    },
    /// MCP server on stdio. Joins the running app/server for this workspace
    /// when there is one; otherwise runs the engine in this process and serves
    /// it locally too, so the app and other commands join it.
    Mcp {
        /// Agent name shown in the app (default: the client's name).
        #[arg(long, value_name = "NAME")]
        agent: Option<String>,
    },
    /// Call one tool and print its result (images are written to files).
    Call {
        /// Tool name (guide, project, scene, read, edit, draw, paint, animate, render, …).
        tool: String,
        /// Arguments as a JSON object, or - to read them from stdin.
        args: Option<String>,
        /// Project (slug or name).
        #[arg(long)]
        project: Option<String>,
        /// Scene (id or name).
        #[arg(long)]
        scene: Option<String>,
        /// Print the whole result as JSON.
        #[arg(long)]
        json: bool,
        /// Folder for returned images (default: a temp folder).
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
    },
    /// Render a frame of a scene to an image file.
    Render {
        /// Scene (default: the current one).
        scene: Option<String>,
        /// Project (default: the current one).
        #[arg(long)]
        project: Option<String>,
        /// Frame (default 0).
        #[arg(long)]
        frame: Option<u32>,
        /// Longest edge in px (default 768).
        #[arg(long)]
        size: Option<u32>,
        /// Output file (default: a temp file).
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Export a still, animation, frames, sprite sheet or the whole film.
    Export {
        /// image | svg | gif | apng | video | film | frames | sprite_sheet
        kind: String,
        /// Scene (default: the current one).
        #[arg(long)]
        scene: Option<String>,
        /// Project (default: the current one).
        #[arg(long)]
        project: Option<String>,
        /// Output path (default: <project>/exports/).
        #[arg(long, value_name = "PATH")]
        out: Option<PathBuf>,
        /// Wait for the file (optionally at most SECS, default 600).
        #[arg(long, value_name = "SECS", num_args = 0..=1, default_missing_value = "600")]
        wait: Option<u64>,
    },
    /// Craft skills: list, show one, or where they live.
    Skills {
        #[command(subcommand)]
        cmd: SkillsCmd,
    },
    /// Check the setup and print fixes.
    Doctor,
    /// Print the MCP setup for a client (or write it with --write).
    Connect {
        /// Client to set up (default: a short overview).
        client: Option<Client>,
        /// Write the setup into the client's JSON config file (merged, backed up first).
        #[arg(long)]
        write: bool,
    },
}

/// `skills` subcommands.
#[derive(Debug, Subcommand)]
pub enum SkillsCmd {
    /// List skills (built-in, user, and project with --project).
    List {
        /// Include this project's skills.
        #[arg(long)]
        project: Option<String>,
    },
    /// Print a skill's SKILL.md.
    Show {
        /// Skill name.
        name: String,
        /// Look in this project's skills too.
        #[arg(long)]
        project: Option<String>,
    },
    /// Where skills live (or one skill's folder).
    Path {
        /// Skill name.
        name: Option<String>,
        /// Include this project's skills folder.
        #[arg(long)]
        project: Option<String>,
    },
}

/// MCP clients `connect` knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Client {
    /// Claude Code (`claude mcp add`; --write: ./.mcp.json).
    ClaudeCode,
    /// Cursor (~/.cursor/mcp.json).
    Cursor,
    /// Codex CLI (~/.codex/config.toml; printed only).
    Codex,
    /// VS Code (./.vscode/mcp.json).
    Vscode,
    /// Generic `mcpServers` JSON.
    Json,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from(std::iter::once("kaer-studio").chain(args.iter().copied())).expect("parses")
    }

    #[test]
    fn definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn globals_anywhere() {
        let c = parse(&["call", "guide", "--workspace", "/w", "-vv", "--config", "/c"]);
        assert_eq!(c.workspace.as_deref(), Some(std::path::Path::new("/w")));
        assert_eq!(c.config.as_deref(), Some(std::path::Path::new("/c")));
        assert_eq!(c.verbose, 2);
        let c = parse(&["--workspace", "/w", "doctor"]);
        assert!(matches!(c.command, Command::Doctor));
    }

    #[test]
    fn call_args() {
        let c = parse(&["call", "edit", "{\"ops\":[]}", "--project", "p", "--scene", "s", "--json", "--out", "/o"]);
        match c.command {
            Command::Call { tool, args, project, scene, json, out } => {
                assert_eq!(tool, "edit");
                assert_eq!(args.as_deref(), Some("{\"ops\":[]}"));
                assert_eq!(project.as_deref(), Some("p"));
                assert_eq!(scene.as_deref(), Some("s"));
                assert!(json);
                assert_eq!(out.as_deref(), Some(std::path::Path::new("/o")));
            }
            other => panic!("{other:?}"),
        }
        let c = parse(&["call", "guide", "-"]);
        assert!(matches!(c.command, Command::Call { args: Some(ref a), .. } if a == "-"));
    }

    #[test]
    fn serve_render_export() {
        let c = parse(&["serve", "--port", "0", "--ui", "dist", "--open"]);
        assert!(matches!(c.command, Command::Serve { port: Some(0), open: true, .. }));
        assert!(matches!(parse(&["open"]).command, Command::Open { print: false }));
        assert!(matches!(parse(&["open", "--print"]).command, Command::Open { print: true }));
        let c = parse(&["render", "shot-01", "--frame", "12", "--size", "512", "--out", "a.png"]);
        assert!(matches!(c.command, Command::Render { frame: Some(12), size: Some(512), .. }));
        let c = parse(&["export", "gif", "--scene", "s", "--wait"]);
        assert!(matches!(c.command, Command::Export { wait: Some(600), .. }));
        let c = parse(&["export", "video", "--wait", "30"]);
        assert!(matches!(c.command, Command::Export { wait: Some(30), .. }));
        let c = parse(&["export", "film"]);
        assert!(matches!(c.command, Command::Export { wait: None, .. }));
    }

    #[test]
    fn skills_connect_mcp() {
        assert!(matches!(parse(&["skills", "list"]).command, Command::Skills { cmd: SkillsCmd::List { .. } }));
        assert!(matches!(parse(&["skills", "show", "painting"]).command, Command::Skills { cmd: SkillsCmd::Show { .. } }));
        assert!(matches!(parse(&["skills", "path"]).command, Command::Skills { cmd: SkillsCmd::Path { name: None, .. } }));
        assert!(matches!(
            parse(&["connect", "claude-code", "--write"]).command,
            Command::Connect { client: Some(Client::ClaudeCode), write: true }
        ));
        assert!(matches!(parse(&["connect"]).command, Command::Connect { client: None, write: false }));
        assert!(matches!(parse(&["mcp", "--agent", "Painter"]).command, Command::Mcp { agent: Some(_) }));
        assert!(Cli::try_parse_from(["kaer-studio", "connect", "emacs"]).is_err());
        assert!(Cli::try_parse_from(["kaer-studio"]).is_err());
    }
}
