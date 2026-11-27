//! The workspace folder: one sub-folder per project, `.kaer/` for the running
//! server's lockfile, `.trash/` for deleted projects (recoverable).

use crate::project::{Project, ProjectOptions};
use crate::util::{atomic_write, home_dir, io_err, Sync};
use kaer_core::ids::{random_id, slugify};
use kaer_core::{now_ms, KaerError, ProjectMeta, ProjectSettings, Result, SceneId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Environment variable overriding the workspace root.
pub const HOME_ENV: &str = "KAER_STUDIO_HOME";
/// Default workspace folder name inside the home directory.
pub const DEFAULT_DIR_NAME: &str = "Kaer Studio";
/// Engine state folder inside the workspace.
pub const KAER_DIR: &str = ".kaer";
/// Trash folder inside the workspace.
pub const TRASH_DIR: &str = ".trash";
/// Server lockfile name inside `.kaer/`.
pub const SERVER_FILE: &str = "server.json";

/// One project as listed in the workspace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectSummary {
    /// Folder name; how tools address the project.
    pub slug: String,
    /// Stable project id (`p_…`).
    pub id: String,
    /// Display name.
    pub name: String,
    /// Unix ms.
    pub created: i64,
    /// Unix ms of the last change.
    pub updated: i64,
    /// Number of live scenes.
    pub scenes: usize,
    /// Frame width new scenes get (project settings).
    #[serde(default)]
    pub width: u32,
    /// Frame height new scenes get (project settings).
    #[serde(default)]
    pub height: u32,
    /// Frame rate new scenes get (project settings).
    #[serde(default)]
    pub fps: u32,
    /// The template the project was created from (`painting`, `anime`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// Scene to show as the cover.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<SceneId>,
}

/// A deleted project waiting in `.trash/`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrashEntry {
    /// Folder name inside `.trash/` (`<slug>-<ts>`); pass it to restore.
    pub name: String,
    /// The slug it had.
    pub slug: String,
    /// When it was deleted, Unix ms.
    pub deleted_ms: i64,
    /// Its display name, when readable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

/// Contents of `<workspace>/.kaer/server.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    /// Server process id.
    pub pid: u32,
    /// Port on 127.0.0.1.
    pub port: u16,
    /// Bearer token.
    pub token: String,
    /// Kaer Studio version.
    pub version: String,
    /// Start time, Unix ms.
    pub started_ms: i64,
}

/// A workspace folder.
#[derive(Clone, Debug)]
pub struct Workspace {
    root: PathBuf,
    opts: ProjectOptions,
}

/// Summarise an open project stored under `slug`.
pub fn summarize(slug: &str, project: &Project) -> Result<ProjectSummary> {
    let meta = project.meta()?;
    let template = meta.meta.get("template").and_then(Value::as_str).map(str::to_string);
    Ok(ProjectSummary {
        slug: slug.to_string(),
        id: meta.id,
        name: meta.name,
        created: meta.created,
        updated: meta.updated,
        scenes: project.scene_count()?,
        width: meta.settings.width,
        height: meta.settings.height,
        fps: meta.settings.fps,
        template,
        cover: project.cover_scene()?,
    })
}

/// True for a usable project folder name: 1-64 chars of `[a-z0-9_-]`, any case,
/// not starting with `-`.
pub fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && !slug.starts_with('-')
        && slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn bad_slug(slug: &str) -> KaerError {
    KaerError::invalid(format!("\"{slug}\" is not a project slug")).with_hint("list projects to see their slugs")
}

impl Workspace {
    /// The root to use: `$KAER_STUDIO_HOME`, else `~/Kaer Studio`.
    pub fn default_root() -> Result<PathBuf> {
        match std::env::var_os(HOME_ENV) {
            Some(v) if !v.is_empty() => Ok(PathBuf::from(v)),
            _ => Ok(home_dir()?.join(DEFAULT_DIR_NAME)),
        }
    }

    /// Open (creating) the workspace at `root`, with `.kaer/` and `.trash/`.
    pub fn open(root: impl Into<PathBuf>) -> Result<Workspace> {
        Self::open_with(root, ProjectOptions::default())
    }

    /// [`Workspace::open`] with options applied to every project it opens.
    pub fn open_with(root: impl Into<PathBuf>, opts: ProjectOptions) -> Result<Workspace> {
        let root = root.into();
        for dir in [root.clone(), root.join(KAER_DIR), root.join(TRASH_DIR)] {
            fs::create_dir_all(&dir).map_err(|e| io_err(e, &dir))?;
        }
        Ok(Workspace { root, opts })
    }

    /// Open the default workspace.
    pub fn open_default() -> Result<Workspace> {
        Self::open(Self::default_root()?)
    }

    /// The workspace folder.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `<root>/.trash`.
    pub fn trash_dir(&self) -> PathBuf {
        self.root.join(TRASH_DIR)
    }

    /// Folder of the project `slug` (not checked for existence).
    pub fn project_dir(&self, slug: &str) -> Result<PathBuf> {
        if !valid_slug(slug) {
            return Err(bad_slug(slug));
        }
        Ok(self.root.join(slug))
    }

    /// Every project, most recently updated first (then by slug). Folders that
    /// fail to open are skipped with a warning.
    pub fn list_projects(&self) -> Result<Vec<ProjectSummary>> {
        let mut out = Vec::new();
        for slug in self.project_slugs()? {
            let dir = self.root.join(&slug);
            match Project::open_with(&dir, self.opts).and_then(|p| summarize(&slug, &p)) {
                Ok(s) => out.push(s),
                Err(e) => tracing::warn!(slug = %slug, error = %e, "skipping unreadable project"),
            }
        }
        out.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.slug.cmp(&b.slug)));
        Ok(out)
    }

    /// Folder names that hold a project database, sorted.
    pub fn project_slugs(&self) -> Result<Vec<String>> {
        let rd = fs::read_dir(&self.root).map_err(|e| io_err(e, &self.root))?;
        let mut slugs = Vec::new();
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if valid_slug(&name) && entry.path().join(crate::project::DB_FILE).is_file() {
                slugs.push(name);
            }
        }
        slugs.sort();
        Ok(slugs)
    }

    /// Create a project named `name` in a fresh folder whose slug derives from
    /// the name (`my-film`, `my-film-2`, …). Returns the slug and the project.
    pub fn create_project(&self, name: &str, settings: ProjectSettings) -> Result<(String, Arc<Project>)> {
        let name = name.trim();
        if name.is_empty() {
            return Err(KaerError::invalid("a project needs a name").at("name"));
        }
        let base = base_slug(name);
        let (slug, dir) = self.claim_dir(&base)?;
        let now = now_ms();
        let meta = ProjectMeta {
            id: random_id("p"),
            name: name.to_string(),
            created: now,
            updated: now,
            settings,
            film: Default::default(),
            palettes: Vec::new(),
            brief: String::new(),
            meta: Default::default(),
        };
        match Project::create_with(&dir, &meta, self.opts) {
            Ok(p) => Ok((slug, p)),
            Err(e) => {
                let _ = fs::remove_dir_all(&dir);
                Err(e)
            }
        }
    }

    /// Create the first free folder `base`, `base-2`, … (atomic against races).
    fn claim_dir(&self, base: &str) -> Result<(String, PathBuf)> {
        for i in 1u32..10_000 {
            let slug = if i == 1 { base.to_string() } else { format!("{base}-{i}") };
            let dir = self.root.join(&slug);
            match fs::create_dir(&dir) {
                Ok(()) => return Ok((slug, dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io_err(e, &dir)),
            }
        }
        Err(KaerError::conflict(format!("too many projects named like \"{base}\"")).with_hint("pick a different name"))
    }

    /// Open the project `slug`.
    pub fn open_project(&self, slug: &str) -> Result<Arc<Project>> {
        let dir = self.project_dir(slug)?;
        if !dir.join(crate::project::DB_FILE).is_file() {
            return Err(self.project_not_found(slug));
        }
        Project::open_with(&dir, self.opts)
    }

    fn project_not_found(&self, slug: &str) -> KaerError {
        let slugs = self.project_slugs().unwrap_or_default();
        let err = KaerError::not_found(format!("no project \"{slug}\""));
        if slugs.is_empty() {
            err.with_hint("the workspace has no projects yet; create one")
        } else {
            err.with_hint(format!("use one of: {}", slugs.iter().take(12).cloned().collect::<Vec<_>>().join(", ")))
        }
    }

    /// Change a project's display name (its folder and slug stay).
    pub fn rename_project(&self, slug: &str, name: &str) -> Result<ProjectMeta> {
        let name = name.trim();
        if name.is_empty() {
            return Err(KaerError::invalid("a project needs a name").at("name"));
        }
        let project = self.open_project(slug)?;
        let mut meta = project.meta()?;
        meta.name = name.to_string();
        meta.updated = now_ms();
        project.put_meta(&meta)?;
        Ok(meta)
    }

    /// Move the project folder to `.trash/<slug>-<ts>`. Close it first.
    pub fn delete_project(&self, slug: &str) -> Result<TrashEntry> {
        let dir = self.project_dir(slug)?;
        if !dir.join(crate::project::DB_FILE).is_file() {
            return Err(self.project_not_found(slug));
        }
        let project = project_name(&dir);
        let trash = self.trash_dir();
        fs::create_dir_all(&trash).map_err(|e| io_err(e, &trash))?;
        let mut ts = now_ms();
        let mut target = trash.join(format!("{slug}-{ts}"));
        while target.exists() {
            ts += 1;
            target = trash.join(format!("{slug}-{ts}"));
        }
        fs::rename(&dir, &target).map_err(|e| io_err(e, &dir))?;
        Ok(TrashEntry { name: format!("{slug}-{ts}"), slug: slug.to_string(), deleted_ms: ts, project })
    }

    /// Deleted projects, most recent first.
    pub fn list_trash(&self) -> Result<Vec<TrashEntry>> {
        let trash = self.trash_dir();
        let rd = match fs::read_dir(&trash) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io_err(e, &trash)),
        };
        let mut out = Vec::new();
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some((slug, ts)) = parse_trash_name(&name) {
                if entry.path().is_dir() {
                    out.push(TrashEntry { project: project_name(&entry.path()), name, slug, deleted_ms: ts });
                }
            }
        }
        out.sort_by(|a, b| b.deleted_ms.cmp(&a.deleted_ms).then_with(|| a.name.cmp(&b.name)));
        Ok(out)
    }

    /// Move a trashed project back. It gets its old slug, or the next free one.
    /// Returns the slug.
    pub fn restore_project(&self, trash_name: &str) -> Result<String> {
        let (slug, _) = parse_trash_name(trash_name)
            .ok_or_else(|| KaerError::invalid(format!("\"{trash_name}\" is not a trash entry")).with_hint("list the trash to see entry names"))?;
        let src = self.trash_dir().join(trash_name);
        if !src.is_dir() {
            return Err(KaerError::not_found(format!("no trash entry \"{trash_name}\"")).with_hint("list the trash to see entry names"));
        }
        // Reserve a free folder, then swap the trashed folder into its place.
        let (slug, dir) = self.claim_dir(&slug)?;
        fs::remove_dir(&dir).map_err(|e| io_err(e, &dir))?;
        if let Err(e) = fs::rename(&src, &dir) {
            return Err(io_err(e, &src));
        }
        Ok(slug)
    }

    // ─────────────────────────── server lockfile ───────────────────────────

    /// `<root>/.kaer/server.json`.
    pub fn server_file(&self) -> PathBuf {
        self.root.join(KAER_DIR).join(SERVER_FILE)
    }

    /// Write the lockfile atomically (0600 on unix).
    pub fn write_server_info(&self, info: &ServerInfo) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(info)?;
        atomic_write(&self.server_file(), &bytes, true, Sync::Durable)
    }

    /// Read the lockfile; `None` when absent or unreadable.
    pub fn read_server_info(&self) -> Result<Option<ServerInfo>> {
        let path = self.server_file();
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_err(e, &path)),
        };
        match serde_json::from_slice(&bytes) {
            Ok(info) => Ok(Some(info)),
            Err(e) => {
                tracing::warn!(error = %e, "ignoring unreadable server.json");
                Ok(None)
            }
        }
    }

    /// Remove the lockfile (no error when absent).
    pub fn remove_server_info(&self) -> Result<()> {
        let path = self.server_file();
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io_err(e, &path)),
        }
    }
}

/// Slug base for a project name: `slugify`, or `project` when nothing is left.
fn base_slug(name: &str) -> String {
    if name.chars().any(|c| c.is_ascii_alphanumeric()) {
        slugify(name)
    } else {
        "project".to_string()
    }
}

/// `<slug>-<ts>` → (slug, ts).
fn parse_trash_name(name: &str) -> Option<(String, i64)> {
    let (slug, ts) = name.rsplit_once('-')?;
    let ts: i64 = ts.parse().ok()?;
    if !valid_slug(slug) {
        return None;
    }
    Some((slug.to_string(), ts))
}

/// Display name of the project in `dir`, if it opens.
fn project_name(dir: &Path) -> Option<String> {
    Project::open(dir).and_then(|p| p.meta()).map(|m| m.name).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws() -> (tempfile::TempDir, Workspace) {
        let d = tempfile::tempdir().unwrap();
        let w = Workspace::open(d.path().join("ws")).unwrap();
        (d, w)
    }

    #[test]
    fn creates_layout_and_unique_slugs() {
        let (_d, w) = ws();
        assert!(w.root().join(KAER_DIR).is_dir());
        assert!(w.trash_dir().is_dir());
        let (a, _) = w.create_project("My Film", ProjectSettings::default()).unwrap();
        let (b, _) = w.create_project("My Film", ProjectSettings::default()).unwrap();
        let (c, _) = w.create_project("!!!", ProjectSettings::default()).unwrap();
        assert_eq!((a.as_str(), b.as_str(), c.as_str()), ("my-film", "my-film-2", "project"));
        assert!(w.create_project("   ", ProjectSettings::default()).is_err());
        let list = w.list_projects().unwrap();
        assert_eq!(list.len(), 3);
        assert!(list.iter().any(|p| p.slug == "my-film" && p.name == "My Film" && p.scenes == 0 && p.cover.is_none()));
    }

    #[test]
    fn summaries_carry_frame_settings_and_template() {
        let (_d, w) = ws();
        let settings = ProjectSettings { width: 2048, height: 1536, fps: 12, background: None };
        let (slug, p) = w.create_project("Study", settings).unwrap();
        let plain = summarize(&slug, &p).unwrap();
        assert_eq!((plain.width, plain.height, plain.fps, plain.template.as_deref()), (2048, 1536, 12, None));
        assert!(serde_json::to_value(&plain).unwrap().get("template").is_none(), "no template key when unknown");
        let mut meta = p.meta().unwrap();
        meta.meta.insert("template".into(), serde_json::json!("painting"));
        p.put_meta(&meta).unwrap();
        let listed = w.list_projects().unwrap().remove(0);
        assert_eq!(listed.template.as_deref(), Some("painting"));
        let json = serde_json::to_value(&listed).unwrap();
        assert!(json["width"] == 2048 && json["height"] == 1536 && json["fps"] == 12 && json["template"] == "painting", "{json}");
        // Older payloads without the new keys still parse.
        let old: ProjectSummary = serde_json::from_value(serde_json::json!({"slug": "a", "id": "p_1", "name": "A", "created": 1, "updated": 2, "scenes": 0})).unwrap();
        assert_eq!((old.width, old.fps, old.template), (0, 0, None));
    }

    #[test]
    fn rename_keeps_slug() {
        let (_d, w) = ws();
        let (slug, _) = w.create_project("One", ProjectSettings::default()).unwrap();
        let m = w.rename_project(&slug, "Two").unwrap();
        assert_eq!(m.name, "Two");
        assert_eq!(w.open_project(&slug).unwrap().meta().unwrap().name, "Two");
        assert_eq!(w.list_projects().unwrap()[0].slug, "one");
    }

    #[test]
    fn trash_and_restore() {
        let (_d, w) = ws();
        let (slug, p) = w.create_project("Doomed", ProjectSettings::default()).unwrap();
        drop(p);
        let entry = w.delete_project(&slug).unwrap();
        assert_eq!(entry.project.as_deref(), Some("Doomed"));
        assert!(w.list_projects().unwrap().is_empty());
        let e = w.open_project(&slug).unwrap_err();
        assert_eq!(e.code, kaer_core::ErrorCode::NotFound);
        let trash = w.list_trash().unwrap();
        assert_eq!(trash.len(), 1);
        assert_eq!(trash[0].slug, "doomed");
        // Slug taken meanwhile: restore picks the next free one.
        w.create_project("Doomed", ProjectSettings::default()).unwrap();
        let restored = w.restore_project(&trash[0].name).unwrap();
        assert_eq!(restored, "doomed-2");
        assert_eq!(w.open_project(&restored).unwrap().meta().unwrap().name, "Doomed");
        assert!(w.list_trash().unwrap().is_empty());
        assert!(w.restore_project("nope").is_err());
        assert!(w.restore_project("../x-1").is_err());
    }

    #[test]
    fn rejects_bad_slugs() {
        let (_d, w) = ws();
        for s in ["", "../etc", "a/b", ".kaer", "-x"] {
            assert_eq!(w.open_project(s).unwrap_err().code, kaer_core::ErrorCode::InvalidArgument, "{s}");
        }
        assert_eq!(w.open_project("missing").unwrap_err().code, kaer_core::ErrorCode::NotFound);
    }

    #[test]
    fn server_lockfile() {
        let (_d, w) = ws();
        assert_eq!(w.read_server_info().unwrap(), None);
        let info = ServerInfo { pid: 42, port: 4777, token: "ab".into(), version: "0.1.0".into(), started_ms: 1 };
        w.write_server_info(&info).unwrap();
        assert_eq!(w.read_server_info().unwrap(), Some(info));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(w.server_file()).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        w.remove_server_info().unwrap();
        w.remove_server_info().unwrap();
        assert_eq!(w.read_server_info().unwrap(), None);
    }

    #[test]
    fn default_root_from_env_or_home() {
        // Only checks the shape; env mutation is avoided (tests run in parallel).
        let r = Workspace::default_root();
        if std::env::var_os(HOME_ENV).is_none() {
            if let Ok(p) = r {
                assert!(p.ends_with(DEFAULT_DIR_NAME));
            }
        }
    }
}
