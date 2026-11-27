//! `kaer-studio open`: open the running studio in the default browser, signed
//! in as the person. The server's launch key (in the per-user config dir,
//! never in the workspace) is first traded at `POST /auth/code` for a one-time
//! code, so the browser gets `/auth?code=…` and the reusable key never appears
//! in an argument list or the browser history. `--print` prints that one-time
//! link instead.

use crate::common::{open_browser, Ctx};
use anyhow::Result;
use std::process::ExitCode;

/// Open (or print) a one-time sign-in link to the live server for this workspace.
pub async fn run(ctx: &Ctx, print: bool) -> Result<ExitCode> {
    let root = ctx.workspace_root()?;
    let Some(live) = kaer_server::find_live(&root).await else {
        eprintln!(
            "Kaer Studio is not running for {}.\nStart it with `kaer-studio serve` (or open the desktop app), then run `kaer-studio open` again.",
            root.display()
        );
        return Ok(ExitCode::from(1));
    };
    let code = match kaer_server::sign_in_code(&ctx.config_dir()?, &root, &live).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("could not sign you in to the Kaer Studio at {} (pid {}): {}", live.url(), live.info.pid, e.to_line());
            return Ok(ExitCode::from(1));
        }
    };
    let url = live.sign_in_url(&code);
    if print {
        println!("{url}");
        return Ok(ExitCode::SUCCESS);
    }
    match open_browser(&url) {
        Ok(()) => {
            eprintln!("Opening Kaer Studio at {} …", live.url());
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => {
            eprintln!("could not open a browser ({e}); open this one-time link yourself (it signs you in, so keep it to yourself):");
            println!("{url}");
            Ok(ExitCode::from(1))
        }
    }
}
