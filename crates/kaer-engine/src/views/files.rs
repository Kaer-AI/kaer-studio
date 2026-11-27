//! Workspace files (`/files`), uploads and "reveal in Finder".
//! docs/ARCHITECTURE.md (Security): only paths inside the workspace (reveal
//! also shows the user skills folder).

use crate::engine::Engine;
use crate::events::Event;
use kaer_core::model::AssetMeta;
use kaer_core::{ErrorCode, KaerError, Result};
use std::path::{Component, Path, PathBuf};

/// Largest upload accepted (bytes).
pub const MAX_UPLOAD: usize = 512 * 1024 * 1024;

impl Engine {
    /// Canonical path of `path` (absolute, or relative to the workspace root)
    /// when it exists inside the workspace. `denied` outside it.
    fn inside_workspace(&self, path: &str) -> Result<PathBuf> {
        let raw = path.trim();
        if raw.is_empty() {
            return Err(KaerError::invalid("missing path").at("path"));
        }
        let root = self.workspace().root();
        let p = Path::new(raw);
        let full = if p.is_absolute() { p.to_path_buf() } else { root.join(p) };
        let canon = std::fs::canonicalize(&full).map_err(|_| KaerError::not_found(format!("no file \"{raw}\"")).at("path"))?;
        if !kaer_store::paths::is_inside(root, &canon) {
            return Err(KaerError::denied("only files inside the workspace can be opened").at("path"));
        }
        Ok(canon)
    }

    /// `GET /files?path=`: the canonical path of a regular file inside the
    /// workspace (exports, renders, assets). `denied` for paths outside it, for
    /// hidden entries (`.kaer`, `.trash`) and project databases; `not_found`
    /// for missing files and folders.
    pub fn workspace_file(&self, path: &str) -> Result<PathBuf> {
        let canon = self.inside_workspace(path)?;
        let root = std::fs::canonicalize(self.workspace().root())?;
        let rel = canon.strip_prefix(&root).unwrap_or(&canon);
        let hidden = rel.components().any(|c| matches!(c, Component::Normal(s) if s.to_string_lossy().starts_with('.')));
        let name = canon.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if hidden || name.starts_with(kaer_store::project::DB_FILE) {
            return Err(KaerError::denied("that file is not served").with_hint("exports and renders are").at("path"));
        }
        if !std::fs::metadata(&canon).map(|m| m.is_file()).unwrap_or(false) {
            return Err(KaerError::not_found(format!("\"{path}\" is not a file")).at("path"));
        }
        Ok(canon)
    }

    /// `POST /api/upload`: store bytes as a project asset (deduplicated by
    /// content) and announce `project.changed`.
    pub fn upload(&self, project: &str, name: &str, bytes: &[u8]) -> Result<AssetMeta> {
        let p = self.find_project(project).map_err(|e| e.at("project"))?;
        if bytes.is_empty() {
            return Err(KaerError::invalid("the upload is empty").at("body"));
        }
        if bytes.len() > MAX_UPLOAD {
            return Err(KaerError::invalid(format!("uploads are limited to {} MB", MAX_UPLOAD / (1024 * 1024))).at("body"));
        }
        let name = name.trim();
        let name = if name.is_empty() { "upload" } else { name };
        let meta = p.store.import_bytes(bytes, name, None, Some("upload"))?;
        self.emit(Event::ProjectChanged { project: p.slug.clone() });
        Ok(meta)
    }

    /// What `reveal` may show, canonical: a path inside the workspace (as for
    /// `/files`, relative paths resolve against its root), or an absolute path
    /// inside the user skills folder (`<config>/skills`). `denied` elsewhere.
    fn reveal_target(&self, path: &str) -> Result<PathBuf> {
        let p = Path::new(path.trim());
        if p.is_absolute() {
            if let Ok(canon) = std::fs::canonicalize(p) {
                if kaer_store::paths::is_inside(&self.config().skills_dir(), &canon) {
                    return Ok(canon);
                }
            }
        }
        self.inside_workspace(path).map_err(|e| {
            if e.code == ErrorCode::Denied {
                KaerError::denied("only files inside the workspace or the skills folder can be revealed")
                    .with_hint("pass a path inside the workspace, or an absolute path in the skills folder")
                    .at("path")
            } else {
                e
            }
        })
    }

    /// `POST /api/reveal`: show a workspace file or folder, or one in the user
    /// skills folder, in Finder / Explorer / the file manager. Starts the
    /// viewer and returns without waiting.
    pub fn reveal(&self, path: &str) -> Result<()> {
        let canon = self.reveal_target(path)?;
        let mut cmd = reveal_command(&canon);
        let child = cmd.spawn().map_err(|e| KaerError::io(format!("could not open the file manager: {e}")))?;
        // Reap the viewer in the background so it never lingers as a zombie.
        let _ = std::thread::Builder::new().name("kaer-reveal".into()).spawn(move || {
            let mut child = child;
            let _ = child.wait();
        });
        Ok(())
    }
}

/// The platform command that shows `path`.
#[cfg(target_os = "macos")]
fn reveal_command(path: &Path) -> std::process::Command {
    let mut c = std::process::Command::new("open");
    c.arg("-R").arg(path);
    c
}

/// The platform command that shows `path`. Explorer takes neither a verbatim
/// `\\?\` path nor a quoted `"/select,..."` token, so the path is made plain
/// and passed raw as `/select,"<path>"` (spaces in "Kaer Studio" stay intact).
#[cfg(windows)]
fn reveal_command(path: &Path) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let plain = explorer_path(&path.display().to_string());
    let mut c = std::process::Command::new("explorer");
    c.raw_arg(format!("/select,\"{plain}\""));
    c
}

/// The platform command that shows `path` (its folder, in the file manager).
#[cfg(not(any(target_os = "macos", windows)))]
fn reveal_command(path: &Path) -> std::process::Command {
    let dir = if path.is_dir() { path.to_path_buf() } else { path.parent().map(Path::to_path_buf).unwrap_or_else(|| path.to_path_buf()) };
    let mut c = std::process::Command::new("xdg-open");
    c.arg(dir);
    c
}

/// A Windows path Explorer understands: `\\?\C:\x` -> `C:\x`,
/// `\\?\UNC\host\share` -> `\\host\share`; anything else is returned as is.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn explorer_path(p: &str) -> String {
    let Some(rest) = p.strip_prefix(r"\\?\") else { return p.to_string() };
    if let Some(unc) = rest.strip_prefix(r"UNC\") {
        return format!(r"\\{unc}");
    }
    let b = rest.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'\\') {
        rest.to_string()
    } else {
        p.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::explorer_path;
    use crate::engine::{Engine, EngineOptions};

    #[test]
    fn reveal_shows_workspace_and_skills_files_but_files_serves_only_the_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let e = Engine::open(EngineOptions::isolated(dir.path())).unwrap();
        let skill = e.config().skills_dir().join("storyboard");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(skill.join("SKILL.md"), b"---\nname: storyboard\n---\n").unwrap();
        let skill_md = skill.join("SKILL.md").to_string_lossy().into_owned();
        let root = e.workspace().root().to_path_buf();
        std::fs::create_dir_all(root.join("exports")).unwrap();
        std::fs::write(root.join("exports/a.png"), b"png").unwrap();

        // Reveal: the skills folder (and things in it) and workspace files.
        assert!(e.reveal_target(&skill_md).unwrap().ends_with("storyboard/SKILL.md"));
        assert!(e.reveal_target(&e.config().skills_dir().to_string_lossy()).is_ok());
        assert!(e.reveal_target("exports/a.png").unwrap().ends_with("exports/a.png"));
        assert!(e.reveal_target(&root.join("exports").to_string_lossy()).is_ok());
        // Elsewhere in the config dir (keys) or outside both: denied at path.
        std::fs::write(e.config().path().join("secrets.json"), b"{}").unwrap();
        for p in [e.config().path().join("secrets.json"), dir.path().to_path_buf()] {
            let err = e.reveal_target(&p.to_string_lossy()).unwrap_err();
            assert_eq!((err.code.as_str(), err.at.as_deref()), ("denied", Some("path")), "{}: {err}", p.display());
            assert!(err.message.contains("skills folder"), "{err}");
            assert!(err.hint.as_deref().is_some_and(|h| h.contains("workspace")), "says what can be revealed: {err:?}");
        }
        assert_eq!(e.reveal_target("nope.png").unwrap_err().code.as_str(), "not_found");

        // GET /files stays workspace-only.
        let err = e.workspace_file(&skill_md).unwrap_err();
        assert_eq!((err.code.as_str(), err.at.as_deref()), ("denied", Some("path")));
        assert!(e.workspace_file("exports/a.png").is_ok());
    }

    #[test]
    fn explorer_paths_drop_the_verbatim_prefix() {
        assert_eq!(explorer_path(r"\\?\C:\Users\a\Kaer Studio\x.png"), r"C:\Users\a\Kaer Studio\x.png");
        assert_eq!(explorer_path(r"\\?\UNC\host\share\x"), r"\\host\share\x");
        assert_eq!(explorer_path(r"C:\plain"), r"C:\plain");
        // Not a drive path after the prefix: left verbatim.
        assert_eq!(explorer_path(r"\\?\Volume{abc}\x"), r"\\?\Volume{abc}\x");
    }
}
