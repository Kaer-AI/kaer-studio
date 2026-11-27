//! Where exports and saved renders are written.
//!
//! Default: a unique, atomically reserved name in `<project>/exports/` (or
//! `renders/`). An explicit `out` must be absolute. The person may write
//! anywhere; every other caller only inside the workspace, never into hidden
//! folders or a project's `assets/` / `skills/` folders, and replaces existing
//! files only in a project's `exports/` or `renders/`. Nobody writes over a
//! project database.

use crate::caller::Caller;
use kaer_core::{KaerError, Result};
use std::path::{Component, Path, PathBuf};

/// A resolved output location.
#[derive(Clone, Debug)]
pub(crate) struct OutPath {
    /// The file (or folder, for frame exports) to write.
    pub path: PathBuf,
    /// True when the name was reserved here (an empty placeholder exists).
    pub reserved: bool,
}

/// Resolve the output of an export: `out` (absolute file or folder) or a
/// unique `<stem>.<ext>` in `default_dir`. `ext` empty = a folder.
pub(crate) fn resolve(caller: &Caller, workspace: &Path, default_dir: &Path, out: Option<&str>, stem: &str, ext: &str) -> Result<OutPath> {
    let Some(raw) = out.map(str::trim).filter(|s| !s.is_empty()) else {
        let path = kaer_export::reserve_path(default_dir, stem, ext)?;
        return Ok(OutPath { path, reserved: true });
    };
    let given = PathBuf::from(raw);
    if !given.is_absolute() {
        return Err(KaerError::invalid(format!("out must be an absolute path, got \"{raw}\""))
            .with_hint("pass a full path like /Users/me/Movies/clip.mp4, or leave out to write into the project's exports/ folder")
            .at("out"));
    }
    if given.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(KaerError::invalid("out may not contain \"..\"").with_hint("pass a plain absolute path").at("out"));
    }
    check_allowed(caller, workspace, &given)?;
    let is_dir = raw.ends_with('/') || raw.ends_with('\\') || given.is_dir();
    if ext.is_empty() {
        // A folder export: the folder itself.
        if given.is_file() {
            return Err(KaerError::conflict(format!("{} is a file, not a folder", given.display())).with_hint("pass a folder path for frames").at("out"));
        }
        std::fs::create_dir_all(&given).map_err(|e| io_err(e, &given))?;
        return Ok(OutPath { path: given, reserved: false });
    }
    if is_dir {
        let path = kaer_export::reserve_path(&given, stem, ext)?;
        return Ok(OutPath { path, reserved: true });
    }
    let path = if given.extension().is_none() { given.with_extension(ext) } else { given };
    check_overwrite(caller, workspace, &path)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io_err(e, parent))?;
    }
    Ok(OutPath { path, reserved: false })
}

/// The lower-case extension of an `out` argument, if any (`clip.webm` → `webm`).
pub(crate) fn out_ext(out: Option<&str>) -> Option<String> {
    let raw = out?.trim();
    if raw.ends_with('/') || raw.ends_with('\\') {
        return None;
    }
    Path::new(raw).extension().map(|e| e.to_string_lossy().to_ascii_lowercase())
}

/// Project subfolders that hold the project's own data (asset store, project
/// skills); agents may never write into them.
const RESERVED_DIRS: &[&str] = &["assets", "skills"];
/// Project subfolders made for outputs; agents may replace files there.
const OUTPUT_DIRS: &[&str] = &["exports", "renders"];

/// Callers other than the person may only write inside the workspace, never
/// into hidden folders or a project's reserved folders; nobody may write over
/// a project database.
fn check_allowed(caller: &Caller, workspace: &Path, path: &Path) -> Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if name.starts_with("project.kaer") {
        return Err(KaerError::denied("refusing to write over a project database").with_hint("choose another file name").at("out"));
    }
    if caller.is_person() {
        return Ok(());
    }
    let (root, rel) = workspace_rel(workspace, path);
    let Some(rel) = rel else {
        return Err(KaerError::denied(format!("agents may only write inside the workspace ({})", root.display()))
            .with_hint("leave out to write into the project's exports/ folder, or ask the person to export elsewhere")
            .at("out"));
    };
    let hidden = rel.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
    let reserved = project_subdir(&rel).filter(|d| RESERVED_DIRS.contains(&d.as_str()));
    if hidden || reserved.is_some() {
        let what = reserved.map(|d| format!("a project's {d}/ folder")).unwrap_or_else(|| "a hidden folder".to_string());
        return Err(KaerError::denied(format!("agents may not write into {what}"))
            .with_hint("leave out to write into the project's exports/ folder")
            .at("out"));
    }
    Ok(())
}

/// Agents may not replace an existing file (or a symlink) outside a project's
/// exports/ or renders/ folder: that would let an export clobber the person's
/// files. The person may.
pub(crate) fn check_overwrite(caller: &Caller, workspace: &Path, path: &Path) -> Result<()> {
    if caller.is_person() {
        return Ok(());
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else { return Ok(()) };
    let in_outputs = || {
        let (_, rel) = workspace_rel(workspace, path);
        rel.as_deref().and_then(project_subdir).is_some_and(|d| OUTPUT_DIRS.contains(&d.as_str()))
    };
    if meta.file_type().is_symlink() || meta.is_dir() || !in_outputs() {
        return Err(KaerError::denied(format!("{} already exists; agents may only replace files in a project's exports/ or renders/ folder", path.display()))
            .with_hint("pick a new file name, pass a folder (a unique name is chosen), or leave out")
            .at("out"));
    }
    Ok(())
}

/// The canonical workspace root and `path` relative to it (symlinks in the
/// existing part resolved), or None when it lies outside.
fn workspace_rel(workspace: &Path, path: &Path) -> (PathBuf, Option<PathBuf>) {
    let root = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let (base, rest) = nearest_existing(path);
    let base = std::fs::canonicalize(&base).unwrap_or(base);
    if !base.starts_with(&root) {
        return (root, None);
    }
    let full = rest.iter().fold(base, |acc, part| acc.join(part));
    let rel = full.strip_prefix(&root).ok().map(Path::to_path_buf);
    (root, rel)
}

/// The second component of a workspace-relative path: the project subfolder
/// (`proj/skills/x` → `skills`; `proj/skills` itself too), lower-cased since
/// macOS folders are case-insensitive.
fn project_subdir(rel: &Path) -> Option<String> {
    let mut parts = rel.components();
    parts.next()?;
    let sub = parts.next()?;
    Some(sub.as_os_str().to_string_lossy().to_ascii_lowercase())
}

/// The longest existing ancestor of `path` and the components below it.
fn nearest_existing(path: &Path) -> (PathBuf, Vec<std::ffi::OsString>) {
    let mut base = path.to_path_buf();
    let mut rest = Vec::new();
    while !base.exists() {
        match (base.file_name().map(|n| n.to_os_string()), base.parent().map(Path::to_path_buf)) {
            (Some(n), Some(p)) => {
                rest.push(n);
                base = p;
            }
            _ => break,
        }
    }
    rest.reverse();
    (base, rest)
}

/// I/O error with the path in the message.
pub(crate) fn io_err(e: std::io::Error, path: &Path) -> KaerError {
    let base = KaerError::from(e);
    KaerError { message: format!("{}: {}", path.display(), base.message), ..base }
}

/// Remove what a failed export left behind: an empty reserved file or folder.
pub(crate) fn cleanup_failed(out: &OutPath) {
    if !out.reserved {
        return;
    }
    if out.path.is_dir() {
        let _ = std::fs::remove_dir(&out.path);
    } else {
        kaer_export::output::remove_if_empty_placeholder(&out.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caller::CallerKind;

    fn agent() -> Caller {
        Caller { session: "s1".into(), name: "Agent".into(), kind: CallerKind::Agent }
    }

    #[test]
    fn agents_stay_inside_the_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(ws.join("proj/exports")).unwrap();
        let exports = ws.join("proj/exports");
        let inside = ws.join("proj/out/clip.gif");
        let r = resolve(&agent(), &ws, &exports, Some(inside.to_str().unwrap()), "x", "gif").unwrap();
        assert_eq!(r.path, inside);
        let outside = dir.path().join("elsewhere/clip.gif");
        let e = resolve(&agent(), &ws, &exports, Some(outside.to_str().unwrap()), "x", "gif").unwrap_err();
        assert_eq!(e.code.as_str(), "denied");
        let hidden = ws.join(".kaer/clip.gif");
        assert!(resolve(&agent(), &ws, &exports, Some(hidden.to_str().unwrap()), "x", "gif").is_err());
        let store = ws.join("proj/assets/ab/x.gif");
        assert!(resolve(&agent(), &ws, &exports, Some(store.to_str().unwrap()), "x", "gif").is_err());
        let db = ws.join("proj/project.kaer");
        assert!(resolve(&Caller::person(), &ws, &exports, Some(db.to_str().unwrap()), "x", "gif").is_err());
        assert!(resolve(&Caller::person(), &ws, &exports, Some(outside.to_str().unwrap()), "x", "gif").is_ok());
        assert!(resolve(&agent(), &ws, &exports, Some("rel/clip.gif"), "x", "gif").is_err());
        let d = resolve(&agent(), &ws, &exports, None, "shot-01-gif", "gif").unwrap();
        assert!(d.reserved && d.path.ends_with("shot-01-gif.gif"));
        let noext = ws.join("proj/out/clip");
        assert!(resolve(&agent(), &ws, &exports, Some(noext.to_str().unwrap()), "x", "gif").unwrap().path.ends_with("clip.gif"));
        assert_eq!(out_ext(Some("/a/b.WebM")), Some("webm".into()));
    }

    #[test]
    fn agents_cannot_clobber_project_files() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        let exports = ws.join("proj/exports");
        std::fs::create_dir_all(&exports).unwrap();
        std::fs::create_dir_all(ws.join("proj/skills/inking")).unwrap();
        std::fs::create_dir_all(ws.join("other/exports")).unwrap();
        std::fs::create_dir_all(ws.join("proj/notes")).unwrap();
        let skill = ws.join("proj/skills/inking/SKILL.md");
        std::fs::write(&skill, "---\nname: inking\n---\n").unwrap();
        let s = skill.to_str().unwrap();
        let e = resolve(&agent(), &ws, &exports, Some(s), "x", "svg").unwrap_err();
        assert_eq!((e.code.as_str(), e.at.as_deref()), ("denied", Some("out")));
        // New files inside skills/ (any case) too.
        let new_skill = ws.join("proj/Skills/new/SKILL.md");
        assert!(resolve(&agent(), &ws, &exports, Some(new_skill.to_str().unwrap()), "x", "svg").is_err());
        assert!(resolve(&agent(), &ws, &exports, Some(ws.join("proj/skills/").to_str().unwrap()), "x", "svg").is_err());
        // A frames folder export may not target the asset store itself.
        assert!(resolve(&agent(), &ws, &exports, Some(ws.join("proj/assets").to_str().unwrap()), "x", "").is_err());
        // An existing file elsewhere in the workspace may not be replaced…
        let note = ws.join("proj/notes/plan.png");
        std::fs::write(&note, b"keep me").unwrap();
        assert_eq!(resolve(&agent(), &ws, &exports, Some(note.to_str().unwrap()), "x", "png").unwrap_err().code.as_str(), "denied");
        // …but a new file there may be written, and exports/ files replaced.
        assert!(resolve(&agent(), &ws, &exports, Some(ws.join("proj/notes/new.png").to_str().unwrap()), "x", "png").is_ok());
        let old = ws.join("other/exports/clip.gif");
        std::fs::write(&old, b"old").unwrap();
        assert!(resolve(&agent(), &ws, &exports, Some(old.to_str().unwrap()), "x", "gif").is_ok());
        // The person may overwrite anything but a database.
        assert!(resolve(&Caller::person(), &ws, &exports, Some(s), "x", "svg").is_ok());
        assert_eq!(std::fs::read_to_string(&skill).unwrap(), "---\nname: inking\n---\n");
    }
}
