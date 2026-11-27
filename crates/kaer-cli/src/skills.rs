//! `kaer-studio skills list | show NAME | path [NAME]` — read straight from
//! the skill folders (built-in, user, project), no server needed.

use crate::cli::SkillsCmd;
use crate::common::{kaer_err, Ctx};
use anyhow::Result;
use kaer_engine::{Engine, ProjectState};
use std::process::ExitCode;
use std::sync::Arc;

/// Run a skills subcommand.
pub fn run(ctx: &Ctx, cmd: SkillsCmd) -> Result<ExitCode> {
    let engine = ctx.open_engine(false)?;
    match cmd {
        SkillsCmd::List { project } => list(&engine, project.as_deref()),
        SkillsCmd::Show { name, project } => show(&engine, &name, project.as_deref()),
        SkillsCmd::Path { name, project } => path(&engine, name.as_deref(), project.as_deref()),
    }
}

/// The project whose skills folder to include.
fn project_state(engine: &Engine, project: Option<&str>) -> Result<Option<Arc<ProjectState>>> {
    project.map(|p| engine.find_project(p).map_err(kaer_err)).transpose()
}

fn list(engine: &Arc<Engine>, project: Option<&str>) -> Result<ExitCode> {
    let state = project_state(engine, project)?;
    let rows = engine.skills_for(state.as_deref(), |r| r.list());
    let width = rows.iter().map(|s| s.name.len()).max().unwrap_or(4).min(28);
    for s in &rows {
        let mut flags = String::new();
        if !s.enabled {
            flags.push_str(" (off)");
        }
        if s.shadowed {
            flags.push_str(" (shadowed)");
        }
        let desc: String = s.description.chars().take(96).collect();
        let ell = if s.description.chars().count() > 96 { "…" } else { "" };
        println!("{:<width$}  {:<8} {desc}{ell}{flags}", s.name, s.source.as_str());
    }
    println!("{} skills · read one: kaer-studio skills show <name>", rows.len());
    Ok(ExitCode::SUCCESS)
}

fn show(engine: &Arc<Engine>, name: &str, project: Option<&str>) -> Result<ExitCode> {
    let state = project_state(engine, project)?;
    match engine.skills_for(state.as_deref(), |r| r.read(name)) {
        Ok(skill) => {
            print!("{}", skill.raw);
            if !skill.raw.ends_with('\n') {
                println!();
            }
            if !skill.summary.files.is_empty() {
                println!("\nfiles: {}", skill.summary.files.join(", "));
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => {
            eprintln!("{}", e.to_line());
            Ok(ExitCode::from(1))
        }
    }
}

fn path(engine: &Arc<Engine>, name: Option<&str>, project: Option<&str>) -> Result<ExitCode> {
    let state = project_state(engine, project)?;
    let Some(name) = name else {
        let (user, proj) = engine.skills_for(state.as_deref(), |r| (r.user_dir().to_path_buf(), r.project_skills_dir()));
        println!("user     {}", user.display());
        if let Some(p) = proj {
            println!("project  {}", p.display());
        }
        println!("built-in skills are embedded in the binary (the skills tool's copy action makes an editable user copy)");
        return Ok(ExitCode::SUCCESS);
    };
    match engine.skills_for(state.as_deref(), |r| r.read(name)) {
        Ok(skill) => {
            match &skill.summary.path {
                Some(p) => println!("{}", p.display()),
                None => println!("{name} is built in (embedded in the binary)"),
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => {
            eprintln!("{}", e.to_line());
            Ok(ExitCode::from(1))
        }
    }
}
