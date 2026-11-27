//! Tool handlers, one module per tool. Each exposes
//! `pub(crate) fn run(ctx: &Ctx, args: &Args) -> Result<ToolOutput>`.
//! The engine has already validated `args` against the catalog schema.

use crate::args::Args;
use crate::engine::Ctx;
use crate::output::ToolOutput;
use kaer_core::{KaerError, Result};

pub(crate) mod animate;
pub(crate) mod draw;
pub(crate) mod edit;
pub(crate) mod export;
pub(crate) mod ext;
pub(crate) mod film;
pub(crate) mod guide;
pub(crate) mod history;
pub(crate) mod job;
pub(crate) mod library;
pub(crate) mod paint;
pub(crate) mod project;
pub(crate) mod read;
pub(crate) mod render;
pub(crate) mod review;
pub(crate) mod scene;
pub(crate) mod skills;

/// A tool handler.
pub(crate) type Handler = fn(&Ctx, &Args) -> Result<ToolOutput>;

/// The handler for a catalog tool name (names come from `catalog::TOOL_NAMES`).
pub(crate) fn handler(name: &str) -> Handler {
    match name {
        "guide" => guide::run,
        "project" => project::run,
        "scene" => scene::run,
        "read" => read::run,
        "edit" => edit::run,
        "draw" => draw::run,
        "paint" => paint::run,
        "animate" => animate::run,
        "render" => render::run,
        "library" => library::run,
        "export" => export::run,
        "job" => job::run,
        "history" => history::run,
        "review" => review::run,
        "skills" => skills::run,
        "ext" => ext::run,
        "film" => film::run,
        _ => unknown,
    }
}

fn unknown(_ctx: &Ctx, _args: &Args) -> Result<ToolOutput> {
    Err(KaerError::not_found("unknown tool").with_hint(format!("tools: {}", crate::catalog::TOOL_NAMES.join(", "))))
}

/// The error a not-yet-implemented handler returns.
#[allow(dead_code)]
pub(crate) fn not_yet(tool: &str) -> KaerError {
    KaerError::unsupported(format!("the {tool} tool is not available in this build yet"))
}

/// `unknown action "x"` with a did-you-mean hint.
pub(crate) fn bad_action(action: &str, known: &[&str]) -> KaerError {
    let err = KaerError::invalid(format!("unknown action \"{action}\""));
    let err = match kaer_core::props::suggest(action, known) {
        Some(s) => err.with_hint(format!("did you mean \"{s}\"? actions: {}", known.join(", "))),
        None => err.with_hint(format!("actions: {}", known.join(", "))),
    };
    err.at("action")
}
