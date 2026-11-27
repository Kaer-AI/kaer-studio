//! `guide` tool — docs on demand (topics in [`crate::guide`]).

use crate::args::Args;
use crate::engine::Ctx;
use crate::output::ToolOutput;
use kaer_core::Result;

pub(crate) fn run(_ctx: &Ctx, args: &Args) -> Result<ToolOutput> {
    let topic = args.str("topic")?;
    Ok(ToolOutput::text(crate::guide::guide(topic)?))
}
