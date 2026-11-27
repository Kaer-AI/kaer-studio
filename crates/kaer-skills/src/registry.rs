//! The skill registry: discovery, precedence, CRUD, enable state and search.

use crate::frontmatter::{collapse_ws, parse_skill_md, render_skill_md, rewrite_skill_md, SkillMd};
use crate::fsutil::{
    atomic_write, bytes_to_text, clean_rel_path, copy_planned, create_dir_atomically, io_err, is_hidden, list_files, plan_tree,
    read_text_capped, slash_path, write_synced, Stamp, TreeCaps,
};
use crate::{validate_name, SKILL_FILE};
use include_dir::{include_dir, Dir, DirEntry};
use kaer_core::{KaerError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::SystemTime;

static BUILTIN: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../../skills");

/// Largest skill file (`SKILL.md` or any other file) that can be read or imported: 1 MB.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Largest total size of a folder passed to [`SkillRegistry::import_dir`]: 8 MB.
pub const MAX_IMPORT_BYTES: u64 = 8 * 1024 * 1024;
/// Most files a folder passed to [`SkillRegistry::import_dir`] may hold.
pub const MAX_IMPORT_FILES: usize = 256;
/// Longest description accepted by `create` / `update` (built-ins keep theirs ≤ 300).
/// Listings clip a longer one written by hand to this many characters plus `…`.
pub const MAX_DESCRIPTION_CHARS: usize = 1024;
const MAX_DEPTH: usize = 8;
const MAX_TAGS: usize = 16;
const MAX_TAG_CHARS: usize = 40;
const LIST_FILES_CAP: usize = 200;
/// Parsed `SKILL.md` files kept in memory, counting those of projects other than the current one.
const MAX_CACHED_FILES: usize = 512;

const IMPORT_CAPS: TreeCaps = TreeCaps { max_file: MAX_FILE_BYTES, max_total: MAX_IMPORT_BYTES, max_files: MAX_IMPORT_FILES, max_depth: MAX_DEPTH };

/// Where a skill comes from. Ordered by precedence: `Project` > `User` > `BuiltIn`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillSource {
    /// Embedded in the binary from the workspace `skills/` folder. Read-only.
    #[serde(rename = "builtin")]
    BuiltIn,
    /// `<config>/skills/<name>/`.
    User,
    /// `<project dir>/skills/<name>/`.
    Project,
}

impl SkillSource {
    /// `"builtin"`, `"user"` or `"project"`.
    pub fn as_str(self) -> &'static str {
        match self {
            SkillSource::BuiltIn => "builtin",
            SkillSource::User => "user",
            SkillSource::Project => "project",
        }
    }
}

/// A writable skill location.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillScope {
    /// The person's own skills (`<config>/skills`), available in every project.
    User,
    /// Skills stored with the current project (`<project dir>/skills`).
    Project,
}

impl SkillScope {
    /// Parse `"user"` or `"project"` (case-insensitive).
    pub fn parse(s: &str) -> Result<SkillScope> {
        match s.trim().to_ascii_lowercase().as_str() {
            "user" => Ok(SkillScope::User),
            "project" => Ok(SkillScope::Project),
            other => Err(KaerError::invalid(format!("unknown skill scope {other:?}")).with_hint("use \"user\" or \"project\"").at("scope")),
        }
    }
}

impl From<SkillScope> for SkillSource {
    fn from(s: SkillScope) -> Self {
        match s {
            SkillScope::User => SkillSource::User,
            SkillScope::Project => SkillSource::Project,
        }
    }
}

/// One skill as listed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkillSummary {
    /// Kebab-case name (the folder name).
    pub name: String,
    /// One-line description from the front matter (else the body's first prose line),
    /// clipped to [`MAX_DESCRIPTION_CHARS`] characters plus `…`.
    pub description: String,
    /// Where this copy lives.
    pub source: SkillSource,
    /// False when the person disabled this name (state is per name, not per source).
    pub enabled: bool,
    /// True when a higher-precedence source defines the same name; this copy is inactive.
    pub shadowed: bool,
    /// Skill folder on disk; `None` for built-in skills.
    pub path: Option<PathBuf>,
    /// Other files in the folder, relative `/` paths, sorted (`SKILL.md` excluded).
    pub files: Vec<String>,
    /// Tags from the front matter: the first 16, each clipped to 40 characters plus `…`.
    pub tags: Vec<String>,
    /// Revision of this copy's `SKILL.md` (16 hex digits, a hash of its text). Pass it to
    /// [`SkillRegistry::update_checked`] so an edit made since is not overwritten.
    #[serde(default)]
    pub rev: String,
}

/// A skill folder that is skipped because it cannot be loaded.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkillProblem {
    /// Folder name on disk (not always a valid skill name).
    pub folder: String,
    /// Where the folder lives.
    pub source: SkillSource,
    /// The folder.
    pub path: PathBuf,
    /// What is wrong and how to fix it; `at` is `SKILL.md:<line>` for a front-matter line.
    pub error: KaerError,
}

/// A skill with its content.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Skill {
    /// Same as the matching [`SkillRegistry::list`] entry.
    pub summary: SkillSummary,
    /// Markdown after the front matter.
    pub body: String,
    /// The whole `SKILL.md` text.
    pub raw: String,
}

/// Changes for [`SkillRegistry::update`]; `None` keeps the current value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkillPatch {
    /// New one-line description.
    pub description: Option<String>,
    /// New markdown body (front matter is managed for you).
    pub body: Option<String>,
    /// New tag list (replaces the old one).
    pub tags: Option<Vec<String>>,
}

/// A search result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    /// The matching (active) skill.
    pub summary: SkillSummary,
    /// Relevance; higher is better. Only meaningful for ordering within one search.
    pub score: u32,
    /// First body line mentioning a query term, if any (≤ 200 chars).
    pub snippet: Option<String>,
}

/// Every embedded built-in file as `(relative "/" path, bytes)`, sorted by path.
/// Includes `README.md` and every skill folder's files.
pub fn builtin_files() -> Vec<(String, &'static [u8])> {
    let mut out = Vec::new();
    collect_builtin_files(BUILTIN.entries(), &mut out);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn collect_builtin_files(entries: &'static [DirEntry<'static>], out: &mut Vec<(String, &'static [u8])>) {
    for e in entries {
        match e {
            DirEntry::Dir(d) => collect_builtin_files(d.entries(), out),
            DirEntry::File(f) => {
                let hidden = f.path().file_name().is_some_and(|n| is_hidden(&n.to_string_lossy()));
                if !hidden {
                    out.push((slash_path(f.path()), f.contents()));
                }
            }
        }
    }
}

/// Parsed, immutable skill text.
#[derive(Debug)]
struct SkillDoc {
    name: String,
    description: String,
    tags: Vec<String>,
    fields: Map<String, Value>,
    body: String,
    raw: String,
    /// [`SkillSummary::rev`].
    rev: String,
    /// Lower-cased copies for search.
    lc_description: String,
    lc_body: String,
}

impl SkillDoc {
    /// Build from a folder name and the raw `SKILL.md`. The folder name is the identity.
    /// The description and tags are clipped to the limits `create` / `update` enforce.
    fn parse(folder: &str, raw: String) -> Result<SkillDoc> {
        let md = parse_skill_md(&raw)?;
        if let Some(n) = md.name() {
            if n != folder {
                tracing::warn!(folder, front_matter_name = %n, "skill name differs from its folder; using the folder name");
            }
        }
        let description = clip_chars(&md.description().unwrap_or_else(|| fallback_description(&md.body)), MAX_DESCRIPTION_CHARS);
        let tags: Vec<String> = md.tags().into_iter().take(MAX_TAGS).map(|t| clip_chars(&t, MAX_TAG_CHARS)).collect();
        let SkillMd { fields, body, .. } = md;
        Ok(SkillDoc {
            name: folder.to_string(),
            lc_description: description.to_lowercase(),
            lc_body: body.to_lowercase(),
            description,
            tags,
            fields,
            body,
            rev: format!("{:016x}", fnv1a(raw.as_bytes())),
            raw,
        })
    }
}

/// First prose line of the body (headings and fenced code skipped), at most 200 chars.
fn fallback_description(body: &str) -> String {
    let mut in_fence = false;
    for line in body.lines().map(str::trim) {
        if line.starts_with("```") {
            in_fence = !in_fence;
        } else if !in_fence && !line.is_empty() && !line.starts_with('#') {
            return clip_chars(line, 200);
        }
    }
    String::new()
}

/// 64-bit FNV-1a: a cheap fingerprint of a file's content (not a security hash).
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

fn clip_chars(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", s[..i].trim_end()),
        None => s.to_string(),
    }
}

struct Builtin {
    doc: Arc<SkillDoc>,
    files: Vec<String>,
}

/// Built-in skills, parsed once. Folders whose `SKILL.md` is missing or broken are skipped.
fn builtins() -> &'static [Builtin] {
    static CELL: OnceLock<Vec<Builtin>> = OnceLock::new();
    CELL.get_or_init(|| {
        let mut out: Vec<Builtin> = Vec::new();
        for dir in BUILTIN.dirs() {
            let Some(folder) = dir.path().file_name().and_then(|n| n.to_str()) else { continue };
            if validate_name(folder).is_err() {
                tracing::warn!(folder, "skipping built-in skill folder with an invalid name");
                continue;
            }
            let Some(text) = BUILTIN.get_file(dir.path().join(SKILL_FILE)).and_then(|f| f.contents_utf8()) else {
                tracing::warn!(folder, "built-in skill folder has no readable SKILL.md");
                continue;
            };
            match SkillDoc::parse(folder, text.to_string()) {
                Ok(doc) => {
                    let mut files = Vec::new();
                    builtin_skill_files(dir, dir.path(), &mut files);
                    files.sort();
                    out.push(Builtin { doc: Arc::new(doc), files });
                }
                Err(e) => tracing::warn!(folder, error = %e, "skipping broken built-in skill"),
            }
        }
        out.sort_by(|a, b| a.doc.name.cmp(&b.doc.name));
        out
    })
}

fn builtin_skill_files(dir: &'static Dir<'static>, root: &Path, out: &mut Vec<String>) {
    for e in dir.entries() {
        match e {
            DirEntry::Dir(d) => builtin_skill_files(d, root, out),
            DirEntry::File(f) => {
                let rel = f.path().strip_prefix(root).unwrap_or(f.path());
                let hidden = rel.components().any(|c| is_hidden(&c.as_os_str().to_string_lossy()));
                if rel != Path::new(SKILL_FILE) && !hidden {
                    out.push(slash_path(rel));
                }
            }
        }
    }
}

/// One discovered copy of a skill.
#[derive(Clone)]
struct Entry {
    source: SkillSource,
    /// Folder on disk (None for built-in).
    dir: Option<PathBuf>,
    doc: Arc<SkillDoc>,
}

impl Entry {
    fn name(&self) -> &str {
        &self.doc.name
    }
}

/// Every copy of every skill, plus the active (highest-precedence) source per name, and
/// the skill folders that could not be loaded.
struct Scan {
    entries: Vec<Entry>,
    top: BTreeMap<String, SkillSource>,
    broken: Vec<SkillProblem>,
}

impl Scan {
    fn new(entries: Vec<Entry>, broken: Vec<SkillProblem>) -> Scan {
        let mut top: BTreeMap<String, SkillSource> = BTreeMap::new();
        for e in &entries {
            let slot = top.entry(e.name().to_string()).or_insert(e.source);
            if e.source > *slot {
                *slot = e.source;
            }
        }
        Scan { entries, top, broken }
    }

    fn active(&self, name: &str) -> Option<&Entry> {
        let src = *self.top.get(name)?;
        self.in_source(name, src)
    }

    fn in_source(&self, name: &str, source: SkillSource) -> Option<&Entry> {
        self.entries.iter().find(|e| e.source == source && e.name() == name)
    }

    fn is_shadowed(&self, e: &Entry) -> bool {
        self.top.get(e.name()).is_some_and(|top| *top > e.source)
    }

    /// No active skill `name`: explain a folder of that name that cannot be loaded, or one
    /// whose folder name is not a valid skill name, else suggest a close name.
    fn not_found(&self, name: &str) -> KaerError {
        if let Some(p) = self.broken.iter().find(|p| p.folder == name) {
            return explain(p);
        }
        let misnamed = self.broken.iter().find(|p| validate_name(&p.folder).is_err() && kaer_core::ids::slugify(&p.folder) == name);
        if let Some(p) = misnamed {
            return KaerError::not_found(format!("no skill named \"{name}\""))
                .with_hint(format!(
                    "the {} skill folder \"{}\" is skipped because that is not a valid skill name; rename the folder to \"{name}\"",
                    p.source.as_str(),
                    p.folder
                ))
                .at("name");
        }
        let names: Vec<&str> = self.top.keys().map(String::as_str).collect();
        let hint = match kaer_core::props::suggest(name, &names) {
            Some(s) => format!("did you mean \"{s}\"? list skills with {{\"action\":\"list\"}}"),
            None => "list skills with {\"action\":\"list\"}".to_string(),
        };
        KaerError::not_found(format!("no skill named \"{name}\"")).with_hint(hint).at("name")
    }

    /// No copy of `name` in `source`.
    fn not_found_in(&self, name: &str, source: SkillSource) -> KaerError {
        match self.broken.iter().find(|p| p.source == source && p.folder == name) {
            Some(p) => explain(p),
            None => KaerError::not_found(format!("no skill named \"{name}\""))
                .with_hint(format!("no {} copy of \"{name}\"; list skills to see the sources", source.as_str()))
                .at("name"),
        }
    }
}

/// The error for a request that names a skill folder that cannot be loaded.
fn explain(p: &SkillProblem) -> KaerError {
    let mut e = p.error.clone();
    e.message = format!("{} skill \"{}\" cannot be loaded: {}", p.source.as_str(), p.folder, e.message);
    if e.hint.is_none() {
        e.hint = Some("fix its SKILL.md, or delete the folder".to_string());
    }
    e
}

/// One loaded `SKILL.md`.
struct Cached {
    stamp: Stamp,
    /// The file was modified so shortly before it was read that a later write may keep
    /// the same stamp ([`Stamp::is_racy`]): its content is compared before reuse.
    racy: bool,
    /// [`fnv1a`] of the text read (`None` when it could not be read).
    hash: Option<u64>,
    loaded: Result<Arc<SkillDoc>>,
}

/// The enable state as last read from the state file, which every registry using the
/// same config folder shares (one per engine, plus CLI processes).
#[derive(Default)]
struct EnableState {
    /// False until the file is first read.
    loaded: bool,
    /// The file's stamp when read (`None` when it did not exist).
    stamp: Option<Stamp>,
    racy: bool,
    disabled: BTreeSet<String>,
}

struct Inner {
    /// `<project dir>/skills` when a project is set.
    project_skills: Option<PathBuf>,
    state: EnableState,
    /// Loaded `SKILL.md` files by path, reused while their stamp matches. Files of other
    /// projects stay cached until there are more than [`MAX_CACHED_FILES`].
    cache: HashMap<PathBuf, Cached>,
}

#[derive(Default, Serialize, Deserialize)]
struct StateFile {
    #[serde(default)]
    disabled: Vec<String>,
}

/// The skill registry. Cheap to query repeatedly: built-ins are parsed once, disk
/// skills are re-parsed only when their `SKILL.md` changes (size, mtime, and on unix
/// ctime and inode; a file written in the last few seconds is re-read and compared,
/// since coarse mtimes can hide a same-size rewrite). The enable state is re-read when
/// the state file changes, so changes made by other registries and processes show up.
/// All methods take `&self` and are safe to call from several threads (calls are
/// serialised).
pub struct SkillRegistry {
    user_dir: PathBuf,
    state_file: PathBuf,
    inner: Mutex<Inner>,
}

impl std::fmt::Debug for SkillRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SkillRegistry").field("user_dir", &self.user_dir).field("state_file", &self.state_file).finish_non_exhaustive()
    }
}

impl SkillRegistry {
    /// `user_dir` is the user skills folder (`<config>/skills`, created on first write);
    /// `state_file` is the enable-state JSON (`<config>/skills-state.json`). A missing or
    /// unreadable state file means "everything enabled".
    pub fn new(user_dir: impl Into<PathBuf>, state_file: impl Into<PathBuf>) -> SkillRegistry {
        SkillRegistry {
            user_dir: user_dir.into(),
            state_file: state_file.into(),
            inner: Mutex::new(Inner { project_skills: None, state: EnableState::default(), cache: HashMap::new() }),
        }
    }

    /// Set (or clear) the current project. Pass the project folder; its skills live in
    /// `<project dir>/skills/`.
    pub fn set_project(&self, project_dir: Option<PathBuf>) {
        self.lock().project_skills = project_dir.map(|p| p.join("skills"));
    }

    /// The current project's skills folder (`<project dir>/skills`), if a project is set.
    pub fn project_skills_dir(&self) -> Option<PathBuf> {
        self.lock().project_skills.clone()
    }

    /// The user skills folder.
    pub fn user_dir(&self) -> &Path {
        &self.user_dir
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Every copy of every skill: built-in first (by name), then user and project skills
    /// by name (active copy before the one it shadows). Shadowed copies are included.
    pub fn list(&self) -> Vec<SkillSummary> {
        let mut inner = self.lock();
        let scan = self.scan(&mut inner);
        let mut order: Vec<&Entry> = scan.entries.iter().collect();
        order.sort_by(|a, b| {
            (a.source != SkillSource::BuiltIn, a.name(), std::cmp::Reverse(a.source)).cmp(&(
                b.source != SkillSource::BuiltIn,
                b.name(),
                std::cmp::Reverse(b.source),
            ))
        });
        order.into_iter().map(|e| self.summary(&scan, &inner, e)).collect()
    }

    /// The active copy of a skill, with its body and raw text.
    pub fn read(&self, name: &str) -> Result<Skill> {
        let mut inner = self.lock();
        let scan = self.scan(&mut inner);
        let e = scan.active(name).ok_or_else(|| scan.not_found(name))?;
        Ok(self.skill(&scan, &inner, e))
    }

    /// A specific copy of a skill (e.g. the built-in one a user skill shadows).
    pub fn read_in(&self, name: &str, source: SkillSource) -> Result<Skill> {
        let mut inner = self.lock();
        let scan = self.scan(&mut inner);
        let e = scan.in_source(name, source).ok_or_else(|| scan.not_found_in(name, source))?;
        Ok(self.skill(&scan, &inner, e))
    }

    /// A text file of the active copy, by path relative to the skill folder
    /// (`"references/cel-shading.md"`, or `"SKILL.md"`). Text only, ≤ 1 MB. Rejects
    /// absolute paths, `..`, hidden files and folders (`.git`, `.env`, which listing and
    /// copying skip too) and symlinks that lead outside the skill folder.
    pub fn file(&self, name: &str, rel_path: &str) -> Result<String> {
        let rel = clean_rel_path(rel_path)?;
        if rel.components().any(|c| is_hidden(&c.as_os_str().to_string_lossy())) {
            return Err(hidden_file(rel_path));
        }
        let mut inner = self.lock();
        let scan = self.scan(&mut inner);
        let e = scan.active(name).ok_or_else(|| scan.not_found(name))?;
        if rel == Path::new(SKILL_FILE) {
            return Ok(e.doc.raw.clone());
        }
        let missing = || {
            let files = self.files_of(e);
            let hint = if files.is_empty() { format!("\"{name}\" has no extra files") } else { format!("files: {}", files.join(", ")) };
            KaerError::not_found(format!("skill \"{name}\" has no file \"{rel_path}\"")).with_hint(hint).at("path")
        };
        match &e.dir {
            None => {
                let f = BUILTIN.get_file(Path::new(name).join(&rel)).ok_or_else(missing)?;
                if f.contents().len() as u64 > MAX_FILE_BYTES {
                    return Err(KaerError::invalid(format!("{rel_path} is larger than 1 MB")));
                }
                bytes_to_text(f.contents().to_vec(), rel_path)
            }
            Some(dir) => {
                let full = dir.join(&rel);
                if fs::symlink_metadata(&full).is_err() {
                    return Err(missing());
                }
                let root = fs::canonicalize(dir).map_err(|e| io_err(e, "cannot open skill folder", dir))?;
                let canon = fs::canonicalize(&full).map_err(|_| missing())?;
                if !canon.starts_with(&root) {
                    return Err(KaerError::denied(format!("\"{rel_path}\" points outside the skill folder"))
                        .with_hint("skill files must live inside the skill folder; symlinks out of it are not followed")
                        .at("path"));
                }
                if !visible_inside(&root, &canon) {
                    return Err(hidden_file(rel_path));
                }
                let meta = fs::metadata(&canon).map_err(|e| io_err(e, "cannot stat", &canon))?;
                if !meta.is_file() {
                    return Err(missing());
                }
                read_text_capped(&canon, MAX_FILE_BYTES, rel_path)
            }
        }
    }

    /// Create a skill in `scope` with front matter `name` + `description` and markdown
    /// `body`. If `body` itself starts with front matter, that block is dropped (its tags
    /// are kept). Fails with `conflict` when the skill exists in that scope unless
    /// `overwrite` (which replaces `SKILL.md` and keeps other files). A user/project skill
    /// with a built-in's name shadows the built-in.
    pub fn create(&self, scope: SkillScope, name: &str, description: &str, body: &str, overwrite: bool) -> Result<SkillSummary> {
        validate_name(name)?;
        let description = check_description(description)?;
        let (body, tags) = split_supplied_body(body);
        let mut fields = Map::new();
        fields.insert("name".into(), Value::String(name.to_string()));
        fields.insert("description".into(), Value::String(description));
        if !tags.is_empty() {
            fields.insert("tags".into(), Value::Array(check_tags(&tags)?.into_iter().map(Value::String).collect()));
        }
        let text = render_skill_md(&fields, &body);
        check_size(&text)?;

        let mut inner = self.lock();
        let root = self.scope_root(&inner, scope)?;
        let dir = root.join(name);
        refuse_symlink(&dir)?;
        let skill_md = dir.join(SKILL_FILE);
        if skill_md.exists() && !overwrite {
            return Err(KaerError::conflict(format!("a {} skill named \"{name}\" already exists", SkillSource::from(scope).as_str()))
                .with_hint("pass overwrite: true to replace it, or use update to change parts of it")
                .at("name"));
        }
        fs::create_dir_all(&dir).map_err(|e| io_err(e, "cannot create folder", &dir))?;
        atomic_write(&skill_md, text.as_bytes())?;
        inner.cache.remove(&skill_md);
        self.summary_in(&mut inner, name, scope.into())
    }

    /// Change the active copy's description, body and/or tags. Built-in skills are
    /// read-only: use [`SkillRegistry::copy_to_user`] first. The rest of the front matter
    /// (other fields, comments, layout) stays as written when it can be edited in place,
    /// else it is rewritten from its parsed fields; the body follows one blank line and
    /// ends with a newline.
    pub fn update(&self, name: &str, patch: SkillPatch) -> Result<SkillSummary> {
        self.update_checked(name, patch, None)
    }

    /// [`SkillRegistry::update`] that fails with `conflict` (at `rev`) when `expect_rev` is
    /// given and the active copy's `SKILL.md` is no longer at that revision
    /// ([`SkillSummary::rev`]), i.e. it changed after the caller read it.
    pub fn update_checked(&self, name: &str, patch: SkillPatch, expect_rev: Option<&str>) -> Result<SkillSummary> {
        let mut inner = self.lock();
        let scan = self.scan(&mut inner);
        let e = scan.active(name).ok_or_else(|| scan.not_found(name))?.clone();
        let dir = match (&e.dir, e.source) {
            (Some(dir), SkillSource::User | SkillSource::Project) => dir.clone(),
            _ => return Err(read_only(name)),
        };
        if let Some(want) = expect_rev.map(str::trim) {
            if want != e.doc.rev {
                return Err(KaerError::conflict(format!("skill \"{name}\" changed since revision {want}; it is now at {}", e.doc.rev))
                    .with_hint("read the skill again and apply your change to the current text")
                    .at("rev"));
            }
        }
        let mut set: Vec<(&str, Option<Value>)> = vec![("name", Some(Value::String(name.to_string())))];
        match &patch.description {
            Some(d) => set.push(("description", Some(Value::String(check_description(d)?)))),
            // Unchanged; listed so that new fields go after it.
            None => set.extend(e.doc.fields.get("description").map(|d| ("description", Some(d.clone())))),
        }
        if let Some(tags) = &patch.tags {
            let tags = check_tags(tags)?;
            set.push(("tags", (!tags.is_empty()).then(|| Value::Array(tags.into_iter().map(Value::String).collect()))));
        }
        let body = match &patch.body {
            Some(b) => split_supplied_body(b).0,
            None => e.doc.body.clone(),
        };
        let text = rewrite_skill_md(&e.doc.raw, &set, &body).unwrap_or_else(|| {
            let mut fields = e.doc.fields.clone();
            for (key, value) in &set {
                match value {
                    Some(v) => fields.insert(key.to_string(), v.clone()),
                    None => fields.remove(*key),
                };
            }
            render_skill_md(&fields, &body)
        });
        check_size(&text)?;
        let skill_md = dir.join(SKILL_FILE);
        atomic_write(&skill_md, text.as_bytes())?;
        inner.cache.remove(&skill_md);
        self.summary_in(&mut inner, name, e.source)
    }

    /// Delete a user or project skill folder. `scope: None` deletes the active copy
    /// (revealing any copy it shadowed). Built-in skills cannot be deleted; disable them.
    /// Returns the summary of the deleted copy.
    pub fn delete(&self, name: &str, scope: Option<SkillScope>) -> Result<SkillSummary> {
        let mut inner = self.lock();
        let scan = self.scan(&mut inner);
        let e = match scope {
            Some(s) => scan.in_source(name, s.into()).ok_or_else(|| {
                KaerError::not_found(format!("no {} skill named \"{name}\"", SkillSource::from(s).as_str()))
                    .with_hint("list skills to see where each one lives")
                    .at("name")
            })?,
            None => scan.active(name).ok_or_else(|| scan.not_found(name))?,
        };
        let Some(dir) = e.dir.clone() else {
            return Err(KaerError::denied(format!("\"{name}\" is a built-in skill and cannot be deleted"))
                .with_hint("disable it instead (set_enabled false), or copy it to your skills to customise it"));
        };
        let summary = self.summary(&scan, &inner, e);
        let meta = fs::symlink_metadata(&dir).map_err(|err| io_err(err, "cannot stat", &dir))?;
        if meta.file_type().is_symlink() {
            fs::remove_file(&dir).map_err(|err| io_err(err, "cannot remove", &dir))?;
        } else {
            fs::remove_dir_all(&dir).map_err(|err| io_err(err, "cannot remove", &dir))?;
        }
        inner.cache.remove(&dir.join(SKILL_FILE));
        Ok(summary)
    }

    /// Enable or disable a skill name (all its copies). Persisted atomically in the
    /// state file, on top of what the file holds now (another registry may have changed
    /// it). Returns the active copy's summary.
    pub fn set_enabled(&self, name: &str, enabled: bool) -> Result<SkillSummary> {
        let mut inner = self.lock();
        let scan = self.scan(&mut inner);
        let e = scan.active(name).ok_or_else(|| scan.not_found(name))?;
        let seen = SystemTime::now();
        let mut stamp = self.state_stamp();
        let mut disabled = load_state(&self.state_file);
        let changed = if enabled { disabled.remove(name) } else { disabled.insert(name.to_string()) };
        if changed {
            let state = StateFile { disabled: disabled.iter().cloned().collect() };
            let json = serde_json::to_vec_pretty(&state).map_err(|e| KaerError::internal(e.to_string()))?;
            atomic_write(&self.state_file, &json)?;
            stamp = self.state_stamp();
        }
        let racy = stamp.is_some_and(|s| s.is_racy(seen));
        inner.state = EnableState { loaded: true, stamp, racy, disabled };
        Ok(self.summary(&scan, &inner, e))
    }

    /// Copy the active copy of a skill (usually a built-in) into the user folder so it
    /// can be edited. The user copy then shadows the built-in. Fails with `conflict`
    /// when a user copy already exists.
    pub fn copy_to_user(&self, name: &str) -> Result<SkillSummary> {
        let mut inner = self.lock();
        let scan = self.scan(&mut inner);
        let e = scan.active(name).ok_or_else(|| scan.not_found(name))?.clone();
        let dest = self.user_dir.join(name);
        if scan.in_source(name, SkillSource::User).is_some() || fs::symlink_metadata(&dest).is_ok() {
            return Err(KaerError::conflict(format!("you already have a user copy of \"{name}\" at {}", dest.display()))
                .with_hint("edit that copy, or delete it to go back to the original"));
        }
        match &e.dir {
            None => create_dir_atomically(&dest, |tmp| write_builtin_tree(name, tmp))?,
            Some(src) => {
                // SKILL.md is written from the text just loaded: it may be a symlink, which
                // the copy skips.
                let mut plan = plan_tree(src, IMPORT_CAPS)?;
                plan.retain(|f| f.rel != Path::new(SKILL_FILE));
                create_dir_atomically(&dest, |tmp| {
                    copy_planned(src, &plan, tmp)?;
                    write_skill_md(tmp, &e.doc.raw)
                })?;
            }
        }
        self.summary_in(&mut inner, name, SkillSource::User)
    }

    /// Import a skill folder (or a path to its `SKILL.md`) into `scope`. The folder must
    /// hold a valid `SKILL.md` with a description; the skill's name is the front-matter
    /// `name` (else the folder name). Hidden files and symlinks are skipped (a `SKILL.md`
    /// symlink to a file inside the folder is copied as that file); limits: 1 MB per
    /// file, 8 MB and 256 files in total, 8 levels deep. Fails with `conflict` when that
    /// scope already has the name.
    pub fn import_dir(&self, path: &Path, scope: SkillScope) -> Result<SkillSummary> {
        let src: PathBuf = if path.file_name().is_some_and(|n| n == SKILL_FILE) && path.is_file() {
            path.parent().map(Path::to_path_buf).unwrap_or_default()
        } else {
            path.to_path_buf()
        };
        let meta = fs::metadata(&src).map_err(|e| io_err(e, "cannot open", &src).with_hint("give the path of a skill folder").at("path"))?;
        if !meta.is_dir() {
            return Err(KaerError::invalid(format!("{} is not a folder", src.display())).with_hint("give the path of a skill folder").at("path"));
        }
        let skill_md = src.join(SKILL_FILE);
        if !stat_skill_md(&src)?.is_some_and(|m| m.is_file()) {
            return Err(KaerError::invalid(format!("{} has no {SKILL_FILE}", src.display()))
                .with_hint("a skill folder needs a SKILL.md with front matter name and description")
                .at("path"));
        }
        let text = read_text_capped(&skill_md, MAX_FILE_BYTES, SKILL_FILE)?;
        let md = parse_skill_md(&text)?;
        let folder = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let name = md.name().unwrap_or(folder);
        validate_name(&name)?;
        if md.description().is_none() {
            return Err(KaerError::invalid("SKILL.md has no description")
                .with_hint("add `description: <one line on when to use this skill>` to the front matter")
                .at("SKILL.md"));
        }
        // SKILL.md is written from the text validated above (it may be a symlink, which
        // the copy skips).
        let mut plan = plan_tree(&src, IMPORT_CAPS)?;
        plan.retain(|f| f.rel != Path::new(SKILL_FILE));

        let mut inner = self.lock();
        let root = self.scope_root(&inner, scope)?;
        let dest = root.join(&name);
        if fs::symlink_metadata(&dest).is_ok() {
            return Err(KaerError::conflict(format!("a {} skill named \"{name}\" already exists", SkillSource::from(scope).as_str()))
                .with_hint("delete it first or rename the imported skill")
                .at("name"));
        }
        create_dir_atomically(&dest, |tmp| {
            copy_planned(&src, &plan, tmp)?;
            write_skill_md(tmp, &text)
        })?;
        self.summary_in(&mut inner, &name, scope.into())
    }

    /// Skill folders that are skipped because they cannot be loaded (a `SKILL.md` that
    /// does not parse, is too large or links out of its folder; a folder name that is not
    /// a valid skill name), user folders first, each by folder name. A request naming
    /// such a skill fails with this error, unless another source has a skill of that name.
    pub fn problems(&self) -> Vec<SkillProblem> {
        let mut inner = self.lock();
        self.scan(&mut inner).broken
    }

    /// Rank active skills against `query` (words matched in name, tags, description and
    /// body). Skills matching more words come first, then higher scores, then by name.
    /// An empty query returns nothing.
    pub fn search(&self, query: &str) -> Vec<SearchHit> {
        let terms: Vec<String> = query
            .split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
            .map(|t| t.trim_matches('-').to_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        if terms.is_empty() {
            return Vec::new();
        }
        let mut inner = self.lock();
        let scan = self.scan(&mut inner);
        let mut scored: Vec<(usize, u32, &Entry)> = scan
            .entries
            .iter()
            .filter(|e| !scan.is_shadowed(e))
            .filter_map(|e| {
                let (matched, score) = score_entry(&e.doc, &terms);
                (score > 0).then_some((matched, score, e))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then_with(|| a.2.name().cmp(b.2.name())));
        scored
            .into_iter()
            .map(|(_, score, e)| SearchHit { summary: self.summary(&scan, &inner, e), score, snippet: snippet(&e.doc.body, &terms) })
            .collect()
    }

    // ---- internals ----

    fn scope_root(&self, inner: &Inner, scope: SkillScope) -> Result<PathBuf> {
        match scope {
            SkillScope::User => Ok(self.user_dir.clone()),
            SkillScope::Project => inner.project_skills.clone().ok_or_else(|| {
                KaerError::invalid("no project is open, so there is no project skills folder")
                    .with_hint("open a project first, or save the skill with scope \"user\"")
                    .at("scope")
            }),
        }
    }

    /// Discover every skill. Re-parses only changed `SKILL.md` files; re-reads the state
    /// file only when it changed.
    fn scan(&self, inner: &mut Inner) -> Scan {
        self.refresh_state(&mut inner.state);
        let mut entries: Vec<Entry> =
            builtins().iter().map(|b| Entry { source: SkillSource::BuiltIn, dir: None, doc: b.doc.clone() }).collect();
        let mut broken = Vec::new();
        let mut roots = vec![(self.user_dir.clone(), SkillSource::User)];
        if let Some(p) = &inner.project_skills {
            roots.push((p.clone(), SkillSource::Project));
        }
        for (root, source) in &roots {
            scan_root(root, *source, &mut inner.cache, &mut entries, &mut broken);
        }
        if inner.cache.len() > MAX_CACHED_FILES {
            inner.cache.retain(|path, _| roots.iter().any(|(root, _)| path.starts_with(root)));
        }
        Scan::new(entries, broken)
    }

    /// Re-read the state file if it changed since it was last read.
    fn refresh_state(&self, state: &mut EnableState) {
        let seen = SystemTime::now();
        let stamp = self.state_stamp();
        if state.loaded && stamp == state.stamp && !state.racy {
            return;
        }
        *state = EnableState { loaded: true, stamp, racy: stamp.is_some_and(|s| s.is_racy(seen)), disabled: load_state(&self.state_file) };
    }

    fn state_stamp(&self) -> Option<Stamp> {
        fs::metadata(&self.state_file).ok().map(|m| Stamp::of(&m))
    }

    fn files_of(&self, e: &Entry) -> Vec<String> {
        match &e.dir {
            None => builtins().iter().find(|b| b.doc.name == e.doc.name).map(|b| b.files.clone()).unwrap_or_default(),
            Some(dir) => list_files(dir, LIST_FILES_CAP, MAX_DEPTH),
        }
    }

    fn summary(&self, scan: &Scan, inner: &Inner, e: &Entry) -> SkillSummary {
        SkillSummary {
            name: e.doc.name.clone(),
            description: e.doc.description.clone(),
            source: e.source,
            enabled: !inner.state.disabled.contains(&e.doc.name),
            shadowed: scan.is_shadowed(e),
            path: e.dir.clone(),
            files: self.files_of(e),
            tags: e.doc.tags.clone(),
            rev: e.doc.rev.clone(),
        }
    }

    fn skill(&self, scan: &Scan, inner: &Inner, e: &Entry) -> Skill {
        Skill { summary: self.summary(scan, inner, e), body: e.doc.body.clone(), raw: e.doc.raw.clone() }
    }

    /// Rescan and summarise the copy of `name` in `source` (after a write).
    fn summary_in(&self, inner: &mut Inner, name: &str, source: SkillSource) -> Result<SkillSummary> {
        let scan = self.scan(inner);
        let e = scan
            .in_source(name, source)
            .ok_or_else(|| KaerError::internal(format!("skill \"{name}\" was written but could not be read back")))?;
        Ok(self.summary(&scan, inner, e))
    }
}

/// Load the skills in `root` into `entries` (by name) and the skill folders that cannot
/// be loaded into `broken` (by folder). A cached `SKILL.md` is reused while its stamp
/// matches; cached files under `root` that are gone are dropped.
fn scan_root(
    root: &Path,
    source: SkillSource,
    cache: &mut HashMap<PathBuf, Cached>,
    entries: &mut Vec<Entry>,
    broken: &mut Vec<SkillProblem>,
) {
    // Taken before any stat, so a write that lands during the scan counts as recent.
    let seen = SystemTime::now();
    let rd = match fs::read_dir(root) {
        Ok(rd) => rd,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(root = %root.display(), error = %e, "cannot read skills folder");
            }
            cache.retain(|path, _| !path.starts_with(root));
            return;
        }
    };
    let mut found: Vec<Entry> = Vec::new();
    let mut bad: Vec<SkillProblem> = Vec::new();
    let mut present: HashSet<PathBuf> = HashSet::new();
    for item in rd.flatten() {
        let folder = item.file_name().to_string_lossy().into_owned();
        if is_hidden(&folder) {
            continue;
        }
        let dir = item.path();
        if let Err(e) = validate_name(&folder) {
            // Explain only folders that look like skills.
            if fs::metadata(dir.join(SKILL_FILE)).is_ok_and(|m| m.is_file()) {
                let error = KaerError::invalid(format!("folder \"{folder}\" is not a valid skill name"))
                    .with_hint(format!("rename the folder; {}", e.hint.unwrap_or_default()));
                bad.push(SkillProblem { folder, source, path: dir, error });
            }
            continue;
        }
        let meta = match stat_skill_md(&dir) {
            Ok(Some(m)) if m.is_file() => m,
            Ok(_) => continue,
            Err(error) => {
                bad.push(SkillProblem { folder, source, path: dir, error });
                continue;
            }
        };
        let skill_md = dir.join(SKILL_FILE);
        let loaded = load_skill_md(cache, &skill_md, &folder, &meta, seen);
        present.insert(skill_md);
        match loaded {
            Ok(doc) => found.push(Entry { source, dir: Some(dir), doc }),
            Err(error) => bad.push(SkillProblem { folder, source, path: dir, error }),
        }
    }
    cache.retain(|path, _| !path.starts_with(root) || present.contains(path));
    found.sort_by(|a, b| a.doc.name.cmp(&b.doc.name));
    bad.sort_by(|a, b| a.folder.cmp(&b.folder));
    entries.extend(found);
    broken.extend(bad);
}

/// The skill in the `SKILL.md` at `path` (whose metadata is `meta`), from `cache` while
/// it holds that version. A file modified less than [`crate::fsutil::RACY_WINDOW`] before
/// it was read is re-read and compared, since a same-size rewrite can keep its stamp.
fn load_skill_md(
    cache: &mut HashMap<PathBuf, Cached>,
    path: &Path,
    folder: &str,
    meta: &fs::Metadata,
    seen: SystemTime,
) -> Result<Arc<SkillDoc>> {
    let stamp = Stamp::of(meta);
    let mut read = None;
    if let Some(c) = cache.get_mut(path) {
        if c.stamp == stamp && !c.racy {
            return c.loaded.clone();
        }
        if c.stamp == stamp {
            let text = read_skill_md(path, meta);
            if let (Ok(t), Some(hash)) = (&text, c.hash) {
                if fnv1a(t.as_bytes()) == hash {
                    c.racy = stamp.is_racy(seen);
                    return c.loaded.clone();
                }
            }
            read = Some(text);
        }
    }
    let text = read.unwrap_or_else(|| read_skill_md(path, meta));
    let hash = text.as_ref().ok().map(|t| fnv1a(t.as_bytes()));
    let loaded = text.and_then(|t| SkillDoc::parse(folder, t)).map(Arc::new);
    if let Err(e) = &loaded {
        tracing::warn!(path = %path.display(), error = %e, "skipping a skill that cannot be loaded");
    }
    cache.insert(path.to_path_buf(), Cached { stamp, racy: stamp.is_racy(seen), hash, loaded: loaded.clone() });
    loaded
}

fn read_skill_md(path: &Path, meta: &fs::Metadata) -> Result<String> {
    if meta.len() > MAX_FILE_BYTES {
        return Err(KaerError::invalid("SKILL.md is larger than 1 MB").with_hint("move long material into reference files").at(SKILL_FILE));
    }
    read_text_capped(path, MAX_FILE_BYTES, SKILL_FILE)
}

/// Stat the `SKILL.md` of a skill folder. A symlink is followed only to a visible file
/// inside the folder, as [`SkillRegistry::file`] does; `Ok(None)` when there is none, or
/// when `dir` is not a folder at all (a stray file next to the skill folders).
fn stat_skill_md(dir: &Path) -> Result<Option<fs::Metadata>> {
    let path = dir.join(SKILL_FILE);
    let meta = match fs::symlink_metadata(&path) {
        Ok(m) => m,
        // A file in place of the folder fails with "not a directory", not "not found".
        Err(e) if e.kind() == std::io::ErrorKind::NotFound || !dir.is_dir() => return Ok(None),
        Err(e) => return Err(io_err(e, "cannot stat", &path)),
    };
    if !meta.file_type().is_symlink() {
        return Ok(Some(meta));
    }
    let root = fs::canonicalize(dir).map_err(|e| io_err(e, "cannot open skill folder", dir))?;
    let target = fs::canonicalize(&path).map_err(|e| io_err(e, "cannot follow the symlink", &path).at(SKILL_FILE))?;
    if !visible_inside(&root, &target) {
        return Err(KaerError::denied(format!("{SKILL_FILE} is a symlink to a file outside the skill folder"))
            .with_hint("replace the link with the file itself, or link the whole skill folder instead")
            .at(SKILL_FILE));
    }
    fs::metadata(&target).map(Some).map_err(|e| io_err(e, "cannot stat", &target))
}

/// True when `path` is inside `root` (both canonical) with no hidden part in between.
fn visible_inside(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root).is_ok_and(|rel| rel.components().all(|c| !is_hidden(&c.as_os_str().to_string_lossy())))
}

fn hidden_file(rel_path: &str) -> KaerError {
    KaerError::denied(format!("\"{rel_path}\" is hidden; hidden files and folders (.git, .env, …) are not part of a skill"))
        .with_hint("read one of the files the skill lists")
        .at("path")
}

fn write_skill_md(dir: &Path, text: &str) -> Result<()> {
    let path = dir.join(SKILL_FILE);
    write_synced(&path, text.as_bytes()).map_err(|e| io_err(e, "cannot write", &path))
}

fn load_state(path: &Path) -> BTreeSet<String> {
    match fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<StateFile>(&text) {
            Ok(s) => s.disabled.into_iter().collect(),
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "ignoring unreadable skills state file");
                BTreeSet::new()
            }
        },
        Err(_) => BTreeSet::new(),
    }
}

fn write_builtin_tree(name: &str, dest: &Path) -> Result<()> {
    let dir = BUILTIN.get_dir(name).ok_or_else(|| KaerError::not_found(format!("no built-in skill \"{name}\"")))?;
    let mut files: Vec<(String, &'static [u8])> = Vec::new();
    collect_builtin_files(dir.entries(), &mut files);
    for (path, bytes) in files {
        let rel = Path::new(&path).strip_prefix(name).unwrap_or(Path::new(&path)).to_path_buf();
        let to = dest.join(rel);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|e| io_err(e, "cannot create folder", parent))?;
        }
        write_synced(&to, bytes).map_err(|e| io_err(e, "cannot write", &to))?;
    }
    Ok(())
}

fn read_only(name: &str) -> KaerError {
    KaerError::denied(format!("\"{name}\" is a built-in skill and is read-only"))
        .with_hint("copy it to your skills first (copy_to_user), then edit the copy")
}

fn refuse_symlink(dir: &Path) -> Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(m) if m.file_type().is_symlink() => Err(KaerError::denied(format!("{} is a symlink; refusing to write through it", dir.display()))),
        Ok(m) if !m.is_dir() => Err(KaerError::conflict(format!("{} exists and is not a folder", dir.display()))),
        _ => Ok(()),
    }
}

fn check_description(d: &str) -> Result<String> {
    let d = collapse_ws(d);
    if d.is_empty() {
        return Err(KaerError::invalid("description is empty")
            .with_hint("one line saying what the skill teaches and when to use it")
            .at("description"));
    }
    if d.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(KaerError::invalid(format!("description is longer than {MAX_DESCRIPTION_CHARS} characters"))
            .with_hint("keep it to one or two sentences; put details in the body")
            .at("description"));
    }
    Ok(d)
}

fn check_tags(tags: &[String]) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for t in tags {
        let t = collapse_ws(t);
        if t.is_empty() || out.contains(&t) {
            continue;
        }
        if t.chars().count() > MAX_TAG_CHARS {
            return Err(KaerError::invalid(format!("tag {t:?} is longer than {MAX_TAG_CHARS} characters")).at("tags"));
        }
        out.push(t);
    }
    if out.len() > MAX_TAGS {
        return Err(KaerError::invalid(format!("more than {MAX_TAGS} tags")).with_hint("keep a few short tags").at("tags"));
    }
    Ok(out)
}

fn check_size(text: &str) -> Result<()> {
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(KaerError::invalid("SKILL.md would be larger than 1 MB")
            .with_hint("move long material into reference files")
            .at("body"));
    }
    Ok(())
}

/// A body handed to create/update may be a whole SKILL.md; drop its front matter and keep its tags.
fn split_supplied_body(body: &str) -> (String, Vec<String>) {
    match parse_skill_md(body) {
        Ok(md) if md.has_front_matter => {
            let tags = md.tags();
            (md.body, tags)
        }
        _ => (body.to_string(), Vec::new()),
    }
}

/// (number of query terms matched, score).
fn score_entry(doc: &SkillDoc, terms: &[String]) -> (usize, u32) {
    let mut matched = 0;
    let mut total = 0u32;
    for t in terms {
        let mut s = 0u32;
        if doc.name == *t {
            s += 60;
        } else if doc.name.split('-').any(|part| part == t) {
            s += 35;
        } else if doc.name.contains(t.as_str()) {
            s += 20;
        }
        for tag in &doc.tags {
            let tag = tag.to_lowercase();
            if tag == *t {
                s += 25;
            } else if tag.contains(t.as_str()) {
                s += 10;
            }
        }
        if doc.lc_description.contains(t.as_str()) {
            s += 15;
        }
        let hits = doc.lc_body.matches(t.as_str()).take(20).count() as u32;
        s += hits;
        if s > 0 {
            matched += 1;
            total += s;
        }
    }
    (matched, total)
}

fn snippet(body: &str, terms: &[String]) -> Option<String> {
    let mut in_fence = false;
    for line in body.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || t.is_empty() {
            continue;
        }
        let lc = t.to_lowercase();
        if terms.iter().any(|term| lc.contains(term.as_str())) {
            return Some(clip_chars(t, 200));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        reg: SkillRegistry,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let reg = SkillRegistry::new(root.join("config/skills"), root.join("config/skills-state.json"));
        Fixture { _tmp: tmp, root, reg }
    }

    fn write_skill(dir: &Path, name: &str, desc: &str, body: &str) {
        fs::create_dir_all(dir.join(name)).unwrap();
        fs::write(dir.join(name).join(SKILL_FILE), format!("---\nname: {name}\ndescription: {desc}\n---\n\n{body}")).unwrap();
    }

    fn a_builtin() -> String {
        builtins().first().map(|b| b.doc.name.clone()).expect("at least one built-in skill")
    }

    #[test]
    fn builtins_listed_first_and_readable() {
        let f = fixture();
        write_skill(&f.reg.user_dir, "aaa-user", "user one", "body");
        let list = f.reg.list();
        assert!(list.len() > 1);
        let first_user = list.iter().position(|s| s.source != SkillSource::BuiltIn).unwrap();
        assert!(list[..first_user].iter().all(|s| s.source == SkillSource::BuiltIn));
        let names: Vec<&str> = list[..first_user].iter().map(|s| s.name.as_str()).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
        assert_eq!(list[first_user].name, "aaa-user");
        let b = f.reg.read(&a_builtin()).unwrap();
        assert!(b.summary.path.is_none());
        assert!(!b.body.starts_with("---"));
        assert!(b.raw.starts_with("---"));
    }

    #[test]
    fn precedence_project_over_user_over_builtin() {
        let f = fixture();
        let name = a_builtin();
        let project = f.root.join("proj");
        write_skill(&f.reg.user_dir, &name, "user copy", "user body");
        assert_eq!(f.reg.read(&name).unwrap().summary.source, SkillSource::User);
        write_skill(&project.join("skills"), &name, "project copy", "project body");
        assert_eq!(f.reg.read(&name).unwrap().summary.source, SkillSource::User, "no project set yet");
        f.reg.set_project(Some(project.clone()));
        assert_eq!(f.reg.project_skills_dir(), Some(project.join("skills")));
        let s = f.reg.read(&name).unwrap();
        assert_eq!(s.summary.source, SkillSource::Project);
        assert_eq!(s.body, "project body");
        let copies: Vec<SkillSummary> = f.reg.list().into_iter().filter(|s| s.name == name).collect();
        assert_eq!(copies.len(), 3);
        for c in &copies {
            assert_eq!(c.shadowed, c.source != SkillSource::Project, "{:?}", c.source);
        }
        assert_eq!(f.reg.read_in(&name, SkillSource::BuiltIn).unwrap().summary.source, SkillSource::BuiltIn);
        f.reg.set_project(None);
        assert_eq!(f.reg.read(&name).unwrap().summary.source, SkillSource::User);
    }

    #[test]
    fn create_update_delete_cycle() {
        let f = fixture();
        let s = f.reg.create(SkillScope::User, "neon-signs", "How to paint neon", "# Neon\n\nGlow with screen.\n", false).unwrap();
        assert_eq!(s.source, SkillSource::User);
        assert!(s.enabled && !s.shadowed);
        assert_eq!(s.path.as_deref(), Some(f.reg.user_dir.join("neon-signs").as_path()));
        let e = f.reg.create(SkillScope::User, "neon-signs", "again", "x", false).unwrap_err();
        assert_eq!(e.code, kaer_core::ErrorCode::Conflict);
        f.reg.create(SkillScope::User, "neon-signs", "Replaced", "new body", true).unwrap();
        assert_eq!(f.reg.read("neon-signs").unwrap().summary.description, "Replaced");

        let patch = SkillPatch { tags: Some(vec!["light".into(), " glow ".into(), "light".into()]), ..Default::default() };
        let s = f.reg.update("neon-signs", patch).unwrap();
        assert_eq!(s.tags, vec!["light", "glow"]);
        let r = f.reg.read("neon-signs").unwrap();
        assert_eq!(r.body, "new body\n");
        let s = f.reg.update("neon-signs", SkillPatch { body: Some("changed".into()), ..Default::default() }).unwrap();
        assert_eq!(s.tags, vec!["light", "glow"], "tags survive a body update");
        assert_eq!(f.reg.read("neon-signs").unwrap().body, "changed\n");

        let gone = f.reg.delete("neon-signs", None).unwrap();
        assert_eq!(gone.name, "neon-signs");
        assert_eq!(f.reg.read("neon-signs").unwrap_err().code, kaer_core::ErrorCode::NotFound);
    }

    #[test]
    fn create_validates_input() {
        let f = fixture();
        assert!(f.reg.create(SkillScope::User, "Bad Name", "d", "b", false).is_err());
        assert!(f.reg.create(SkillScope::User, "../escape", "d", "b", false).is_err());
        assert!(f.reg.create(SkillScope::User, "ok", "   ", "b", false).is_err());
        assert!(f.reg.create(SkillScope::User, "ok", &"x".repeat(MAX_DESCRIPTION_CHARS + 1), "b", false).is_err());
        let e = f.reg.create(SkillScope::Project, "ok", "d", "b", false).unwrap_err();
        assert!(e.hint.unwrap().contains("open a project"));
        assert!(f.reg.create(SkillScope::User, "big", "d", &"x".repeat(MAX_FILE_BYTES as usize + 1), false).is_err());
    }

    #[test]
    fn create_strips_supplied_front_matter() {
        let f = fixture();
        let body = "---\nname: other\ndescription: ignored\ntags: [a, b]\n---\n\n# Real body\n";
        let s = f.reg.create(SkillScope::User, "mine", "Mine", body, false).unwrap();
        assert_eq!(s.tags, vec!["a", "b"]);
        let r = f.reg.read("mine").unwrap();
        assert_eq!(r.body, "# Real body\n");
        assert_eq!(r.summary.description, "Mine");
    }

    #[test]
    fn create_project_skill() {
        let f = fixture();
        f.reg.set_project(Some(f.root.join("p")));
        let s = f.reg.create(SkillScope::Project, "house-style", "House style", "b", false).unwrap();
        assert_eq!(s.source, SkillSource::Project);
        assert!(f.root.join("p/skills/house-style/SKILL.md").is_file());
    }

    #[test]
    fn builtins_are_read_only() {
        let f = fixture();
        let name = a_builtin();
        assert_eq!(f.reg.update(&name, SkillPatch::default()).unwrap_err().code, kaer_core::ErrorCode::Denied);
        assert_eq!(f.reg.delete(&name, None).unwrap_err().code, kaer_core::ErrorCode::Denied);
        assert_eq!(f.reg.delete(&name, Some(SkillScope::User)).unwrap_err().code, kaer_core::ErrorCode::NotFound);
    }

    #[test]
    fn copy_to_user_then_edit_and_restore() {
        let f = fixture();
        let name = a_builtin();
        let original = f.reg.read(&name).unwrap();
        let s = f.reg.copy_to_user(&name).unwrap();
        assert_eq!(s.source, SkillSource::User);
        assert_eq!(s.files, original.summary.files, "all files copied");
        assert_eq!(f.reg.read(&name).unwrap().raw, original.raw);
        assert_eq!(f.reg.copy_to_user(&name).unwrap_err().code, kaer_core::ErrorCode::Conflict);
        f.reg.update(&name, SkillPatch { description: Some("my version".into()), ..Default::default() }).unwrap();
        assert_eq!(f.reg.read(&name).unwrap().summary.description, "my version");
        let shadowed = f.reg.list().into_iter().find(|s| s.name == name && s.source == SkillSource::BuiltIn).unwrap();
        assert!(shadowed.shadowed);
        f.reg.delete(&name, Some(SkillScope::User)).unwrap();
        assert_eq!(f.reg.read(&name).unwrap().summary.source, SkillSource::BuiltIn);
    }

    #[test]
    fn enabled_state_persists() {
        let f = fixture();
        let name = a_builtin();
        let s = f.reg.set_enabled(&name, false).unwrap();
        assert!(!s.enabled);
        let state = fs::read_to_string(f.root.join("config/skills-state.json")).unwrap();
        assert!(state.contains(&name));
        let again = SkillRegistry::new(f.root.join("config/skills"), f.root.join("config/skills-state.json"));
        assert!(!again.read(&name).unwrap().summary.enabled);
        assert!(again.set_enabled(&name, true).unwrap().enabled);
        let third = SkillRegistry::new(f.root.join("config/skills"), f.root.join("config/skills-state.json"));
        assert!(third.read(&name).unwrap().summary.enabled);
        assert_eq!(f.reg.set_enabled("no-such-skill", false).unwrap_err().code, kaer_core::ErrorCode::NotFound);
    }

    #[test]
    fn corrupt_state_file_is_tolerated() {
        let f = fixture();
        fs::create_dir_all(f.root.join("config")).unwrap();
        fs::write(f.root.join("config/skills-state.json"), "{ not json").unwrap();
        let reg = SkillRegistry::new(f.root.join("config/skills"), f.root.join("config/skills-state.json"));
        assert!(reg.list().iter().all(|s| s.enabled));
    }

    #[test]
    fn file_reads_and_rejects_traversal() {
        let f = fixture();
        write_skill(&f.reg.user_dir, "refs", "with files", "body");
        let dir = f.reg.user_dir.join("refs");
        fs::create_dir_all(dir.join("references")).unwrap();
        fs::write(dir.join("references/a.md"), "alpha").unwrap();
        fs::write(dir.join("bin.dat"), [0u8, 159, 146, 150]).unwrap();
        fs::write(f.root.join("secret.txt"), "secret").unwrap();
        assert_eq!(f.reg.file("refs", "references/a.md").unwrap(), "alpha");
        assert_eq!(f.reg.file("refs", "./references/a.md").unwrap(), "alpha");
        assert!(f.reg.file("refs", "SKILL.md").unwrap().contains("with files"));
        assert_eq!(f.reg.list().into_iter().find(|s| s.name == "refs").unwrap().files, vec!["bin.dat", "references/a.md"]);
        for bad in ["../../secret.txt", "/etc/passwd", "references/../../x", "..", ""] {
            assert_eq!(f.reg.file("refs", bad).unwrap_err().code, kaer_core::ErrorCode::InvalidArgument, "{bad}");
        }
        assert_eq!(f.reg.file("refs", "bin.dat").unwrap_err().code, kaer_core::ErrorCode::Unsupported);
        let missing = f.reg.file("refs", "references/zzz.md").unwrap_err();
        assert_eq!(missing.code, kaer_core::ErrorCode::NotFound);
        assert!(missing.hint.unwrap().contains("references/a.md"));
        fs::write(dir.join("big.md"), vec![b'a'; MAX_FILE_BYTES as usize + 1]).unwrap();
        assert!(f.reg.file("refs", "big.md").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn file_rejects_symlink_escape() {
        let f = fixture();
        write_skill(&f.reg.user_dir, "links", "links", "body");
        let dir = f.reg.user_dir.join("links");
        fs::write(f.root.join("secret.txt"), "secret").unwrap();
        std::os::unix::fs::symlink(f.root.join("secret.txt"), dir.join("leak.md")).unwrap();
        std::os::unix::fs::symlink(&f.root, dir.join("up")).unwrap();
        fs::write(dir.join("inside.md"), "in").unwrap();
        std::os::unix::fs::symlink(dir.join("inside.md"), dir.join("alias.md")).unwrap();
        assert_eq!(f.reg.file("links", "leak.md").unwrap_err().code, kaer_core::ErrorCode::Denied);
        assert_eq!(f.reg.file("links", "up/secret.txt").unwrap_err().code, kaer_core::ErrorCode::Denied);
        assert_eq!(f.reg.file("links", "alias.md").unwrap(), "in");
    }

    #[test]
    fn file_of_builtin() {
        let f = fixture();
        let with_files = builtins().iter().find(|b| !b.files.is_empty());
        if let Some(b) = with_files {
            let text = f.reg.file(&b.doc.name, &b.files[0]).unwrap();
            assert!(!text.is_empty());
            assert!(f.reg.file(&b.doc.name, "../README.md").is_err());
        }
        let name = a_builtin();
        assert_eq!(f.reg.file(&name, "nope.md").unwrap_err().code, kaer_core::ErrorCode::NotFound);
    }

    #[test]
    fn import_dir_copies_and_validates() {
        let f = fixture();
        let src = f.root.join("incoming/my-skill");
        fs::create_dir_all(src.join("references")).unwrap();
        fs::write(src.join(SKILL_FILE), "---\nname: imported\ndescription: Imported skill\ntags: [x]\n---\n\nBody\n").unwrap();
        fs::write(src.join("references/r.md"), "ref").unwrap();
        fs::create_dir_all(src.join(".git")).unwrap();
        fs::write(src.join(".git/config"), "x").unwrap();
        let s = f.reg.import_dir(&src, SkillScope::User).unwrap();
        assert_eq!(s.name, "imported");
        assert_eq!(s.files, vec!["references/r.md"]);
        assert_eq!(s.tags, vec!["x"]);
        assert!(!f.reg.user_dir.join("imported/.git").exists());
        assert_eq!(f.reg.import_dir(&src, SkillScope::User).unwrap_err().code, kaer_core::ErrorCode::Conflict);
        // Path to SKILL.md works too (into the project scope).
        f.reg.set_project(Some(f.root.join("p")));
        let s = f.reg.import_dir(&src.join(SKILL_FILE), SkillScope::Project).unwrap();
        assert_eq!(s.source, SkillSource::Project);
        // Leftover temp folders are hidden and never listed.
        assert!(f.reg.list().iter().all(|s| !s.name.starts_with('.')));
    }

    #[test]
    fn import_dir_rejects_bad_folders() {
        let f = fixture();
        let none = f.root.join("empty");
        fs::create_dir_all(&none).unwrap();
        assert!(f.reg.import_dir(&none, SkillScope::User).is_err());
        assert!(f.reg.import_dir(&f.root.join("missing"), SkillScope::User).is_err());
        let nodesc = f.root.join("nodesc");
        fs::create_dir_all(&nodesc).unwrap();
        fs::write(nodesc.join(SKILL_FILE), "---\nname: nodesc\n---\nbody").unwrap();
        assert!(f.reg.import_dir(&nodesc, SkillScope::User).unwrap_err().hint.unwrap().contains("description"));
        let badname = f.root.join("bad");
        fs::create_dir_all(&badname).unwrap();
        fs::write(badname.join(SKILL_FILE), "---\nname: ../../evil\ndescription: d\n---\n").unwrap();
        assert!(f.reg.import_dir(&badname, SkillScope::User).is_err());
        assert!(!f.root.join("evil").exists());
        let big = f.root.join("big-one");
        fs::create_dir_all(&big).unwrap();
        fs::write(big.join(SKILL_FILE), "---\ndescription: d\n---\n").unwrap();
        fs::write(big.join("huge.md"), vec![b'a'; MAX_FILE_BYTES as usize + 1]).unwrap();
        assert!(f.reg.import_dir(&big, SkillScope::User).is_err());
        assert!(!f.reg.user_dir.join("big-one").exists());
        let unclosed = f.root.join("unclosed");
        fs::create_dir_all(&unclosed).unwrap();
        fs::write(unclosed.join(SKILL_FILE), "---\nname: unclosed\ndescription: d\n").unwrap();
        assert!(f.reg.import_dir(&unclosed, SkillScope::User).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn import_skips_symlinks() {
        let f = fixture();
        let src = f.root.join("linky");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join(SKILL_FILE), "---\ndescription: d\n---\n").unwrap();
        fs::write(f.root.join("secret.txt"), "s").unwrap();
        std::os::unix::fs::symlink(f.root.join("secret.txt"), src.join("leak.md")).unwrap();
        let s = f.reg.import_dir(&src, SkillScope::User).unwrap();
        assert_eq!(s.name, "linky");
        assert!(s.files.is_empty());
    }

    #[test]
    fn rescan_picks_up_external_edits_and_skips_broken() {
        let f = fixture();
        write_skill(&f.reg.user_dir, "live", "v1", "one");
        assert_eq!(f.reg.read("live").unwrap().summary.description, "v1");
        fs::write(f.reg.user_dir.join("live").join(SKILL_FILE), "---\nname: live\ndescription: version two\n---\ntwo").unwrap();
        assert_eq!(f.reg.read("live").unwrap().summary.description, "version two");
        fs::create_dir_all(f.reg.user_dir.join("broken")).unwrap();
        fs::write(f.reg.user_dir.join("broken").join(SKILL_FILE), "---\nname: broken\n").unwrap();
        fs::create_dir_all(f.reg.user_dir.join("Not Valid")).unwrap();
        fs::write(f.reg.user_dir.join("Not Valid").join(SKILL_FILE), "---\ndescription: d\n---\n").unwrap();
        let names: Vec<String> = f.reg.list().into_iter().map(|s| s.name).collect();
        assert!(!names.contains(&"broken".to_string()));
        assert!(names.iter().all(|n| validate_name(n).is_ok()));
        // No front matter: folder name + first prose line.
        fs::create_dir_all(f.reg.user_dir.join("plain")).unwrap();
        fs::write(f.reg.user_dir.join("plain").join(SKILL_FILE), "# Plain\n\nJust prose here.\n").unwrap();
        assert_eq!(f.reg.read("plain").unwrap().summary.description, "Just prose here.");
    }

    #[test]
    fn not_found_suggests() {
        let f = fixture();
        write_skill(&f.reg.user_dir, "neon-signs", "n", "b");
        let e = f.reg.read("neon-sign").unwrap_err();
        assert_eq!(e.code, kaer_core::ErrorCode::NotFound);
        assert!(e.hint.unwrap().contains("neon-signs"));
    }

    #[test]
    fn search_ranks() {
        let f = fixture();
        write_skill(&f.reg.user_dir, "zz-glow", "Glowing neon tubes", "Use screen blend for glow. glow glow");
        write_skill(&f.reg.user_dir, "zz-other", "Unrelated", "mentions glow once");
        let hits = f.reg.search("glow");
        let pos = |n: &str| hits.iter().position(|h| h.summary.name == n).unwrap();
        assert!(pos("zz-glow") < pos("zz-other"));
        assert_eq!(hits[pos("zz-glow")].snippet.as_deref(), Some("Use screen blend for glow. glow glow"));
        assert!(f.reg.search("   ").is_empty());
        assert!(f.reg.search("qqqxxyz").is_empty());
        // More matched words rank first.
        let hits = f.reg.search("neon tubes glow");
        assert_eq!(hits[0].summary.name, "zz-glow");
    }

    #[test]
    fn registry_is_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<SkillRegistry>();
    }

    fn other_registry(f: &Fixture) -> SkillRegistry {
        SkillRegistry::new(f.root.join("config/skills"), f.root.join("config/skills-state.json"))
    }

    #[test]
    fn enable_state_written_by_another_registry_is_seen() {
        // Every engine (one per workspace, plus CLI processes) shares the per-user state file.
        let f = fixture();
        let name = a_builtin();
        let other = other_registry(&f);
        assert!(other.read(&name).unwrap().summary.enabled);
        f.reg.set_enabled(&name, false).unwrap();
        assert!(!other.read(&name).unwrap().summary.enabled, "turned off elsewhere, still on here");
        assert!(!other.list().iter().find(|s| s.name == name).unwrap().enabled);
    }

    #[test]
    fn enable_state_changes_from_two_registries_both_survive() {
        let f = fixture();
        write_skill(&f.reg.user_dir, "one", "d", "b");
        write_skill(&f.reg.user_dir, "two", "d", "b");
        let other = other_registry(&f);
        other.list();
        f.reg.set_enabled("one", false).unwrap();
        other.set_enabled("two", false).unwrap();
        let third = other_registry(&f);
        assert!(!third.read("one").unwrap().summary.enabled, "the first change was overwritten");
        assert!(!third.read("two").unwrap().summary.enabled);
    }

    #[test]
    fn update_keeps_other_front_matter_verbatim() {
        let f = fixture();
        let dir = f.reg.user_dir.join("imported");
        fs::create_dir_all(&dir).unwrap();
        let original = "---\nname: imported\ndescription: Old one\nlicense: Apache-2.0\nmetadata:\n  author: someone\n  version: \"1.2\"\n# keep this comment\nallowed-tools: [read, render]\n---\n\n# Body\n";
        fs::write(dir.join(SKILL_FILE), original).unwrap();
        f.reg.update("imported", SkillPatch { tags: Some(vec!["a".into()]), ..Default::default() }).unwrap();
        let raw = fs::read_to_string(dir.join(SKILL_FILE)).unwrap();
        assert_eq!(
            raw,
            "---\nname: imported\ndescription: Old one\ntags: [a]\nlicense: Apache-2.0\nmetadata:\n  author: someone\n  version: \"1.2\"\n# keep this comment\nallowed-tools: [read, render]\n---\n\n# Body\n"
        );
        f.reg.update("imported", SkillPatch { description: Some("New: one".into()), tags: Some(vec![]), ..Default::default() }).unwrap();
        let raw = fs::read_to_string(dir.join(SKILL_FILE)).unwrap();
        assert_eq!(
            raw,
            "---\nname: imported\ndescription: \"New: one\"\nlicense: Apache-2.0\nmetadata:\n  author: someone\n  version: \"1.2\"\n# keep this comment\nallowed-tools: [read, render]\n---\n\n# Body\n"
        );
        let s = f.reg.read("imported").unwrap();
        assert_eq!(s.summary.description, "New: one");
        assert!(s.summary.tags.is_empty());
        assert_eq!(s.body, "# Body\n");
    }

    #[test]
    fn same_size_edit_within_the_mtime_tick_is_seen() {
        // Coarse mtimes (HFS+ 1 s, FAT 2 s, exFAT 10 ms) let a same-size rewrite keep size and mtime.
        let f = fixture();
        write_skill(&f.reg.user_dir, "racy", "aaaa", "body one");
        assert_eq!(f.reg.read("racy").unwrap().summary.description, "aaaa");
        let path = f.reg.user_dir.join("racy").join(SKILL_FILE);
        let mtime = fs::metadata(&path).unwrap().modified().unwrap();
        fs::write(&path, "---\nname: racy\ndescription: bbbb\n---\n\nbody two").unwrap();
        fs::File::options().write(true).open(&path).unwrap().set_modified(mtime).unwrap();
        assert_eq!(f.reg.read("racy").unwrap().summary.description, "bbbb", "stale cached copy");
        // An update must build on the new text, not revert it.
        f.reg.update("racy", SkillPatch { tags: Some(vec!["t".into()]), ..Default::default() }).unwrap();
        assert_eq!(f.reg.read("racy").unwrap().body.trim_end(), "body two");
    }

    #[cfg(unix)]
    #[test]
    fn import_and_copy_follow_a_symlinked_skill_md() {
        let f = fixture();
        let src = f.root.join("linked");
        fs::create_dir_all(src.join("docs")).unwrap();
        fs::write(src.join("docs/skill.md"), "---\nname: linked\ndescription: Linked skill\n---\n\nBody\n").unwrap();
        std::os::unix::fs::symlink("docs/skill.md", src.join(SKILL_FILE)).unwrap();
        let s = f.reg.import_dir(&src, SkillScope::Project).unwrap_err();
        assert!(s.hint.unwrap().contains("open a project"));
        let s = f.reg.import_dir(&src, SkillScope::User).unwrap();
        assert_eq!(s.name, "linked");
        assert_eq!(s.files, vec!["docs/skill.md"]);
        let dest = f.reg.user_dir.join("linked").join(SKILL_FILE);
        assert!(fs::symlink_metadata(&dest).unwrap().is_file());
        assert!(fs::read_to_string(&dest).unwrap().contains("Linked skill"));
        // copy_to_user from a project skill whose SKILL.md is a symlink.
        let proj = f.root.join("p");
        fs::create_dir_all(proj.join("skills/proj-linked")).unwrap();
        fs::write(proj.join("skills/proj-linked/real.md"), "---\nname: proj-linked\ndescription: From the project\n---\nBody\n").unwrap();
        std::os::unix::fs::symlink("real.md", proj.join("skills/proj-linked").join(SKILL_FILE)).unwrap();
        f.reg.set_project(Some(proj));
        let s = f.reg.copy_to_user("proj-linked").unwrap();
        assert_eq!(s.source, SkillSource::User);
        assert!(fs::symlink_metadata(f.reg.user_dir.join("proj-linked").join(SKILL_FILE)).unwrap().is_file());
    }

    #[test]
    fn file_refuses_hidden_paths() {
        // A git-cloned user skill keeps credentials in .git/config; listing and copying skip
        // hidden entries, so reading must too.
        let f = fixture();
        write_skill(&f.reg.user_dir, "cloned", "from git", "body");
        let dir = f.reg.user_dir.join("cloned");
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::create_dir_all(dir.join("references")).unwrap();
        fs::write(dir.join(".git/config"), "url = https://user:token@example.com/x.git").unwrap();
        fs::write(dir.join(".env"), "TOKEN=x").unwrap();
        fs::write(dir.join("references/.draft.md"), "draft").unwrap();
        for p in [".git/config", ".env", "./.env", "references/.draft.md"] {
            let e = f.reg.file("cloned", p).unwrap_err();
            assert_eq!(e.code, kaer_core::ErrorCode::Denied, "{p} must not be readable");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join(".git/config"), dir.join("notes.md")).unwrap();
            assert_eq!(f.reg.file("cloned", "notes.md").unwrap_err().code, kaer_core::ErrorCode::Denied, "a link to a hidden file");
        }
    }

    #[test]
    fn broken_skill_explains_itself() {
        let f = fixture();
        fs::create_dir_all(f.reg.user_dir.join("broken")).unwrap();
        fs::write(f.reg.user_dir.join("broken").join(SKILL_FILE), "---\nname: broken\ndescription oops\n---\nbody").unwrap();
        assert!(f.reg.list().iter().all(|s| s.name != "broken"));
        let e = f.reg.read("broken").unwrap_err();
        assert_eq!(e.code, kaer_core::ErrorCode::InvalidArgument, "{e}");
        assert_eq!(e.at.as_deref(), Some("SKILL.md:3"), "{e}");
        assert!(e.message.contains("broken"), "{e}");
        assert!(e.hint.as_deref().unwrap_or("").contains("key: value"), "{e}");
        // A folder whose name is not a valid skill name says how to fix it.
        fs::create_dir_all(f.reg.user_dir.join("Neon Signs")).unwrap();
        fs::write(f.reg.user_dir.join("Neon Signs").join(SKILL_FILE), "---\ndescription: d\n---\nbody").unwrap();
        let e = f.reg.read("neon-signs").unwrap_err();
        assert_eq!(e.code, kaer_core::ErrorCode::NotFound);
        assert!(e.hint.as_deref().unwrap_or("").contains("Neon Signs"), "{e}");
        let problems = f.reg.problems();
        let broken = problems.iter().find(|p| p.folder == "broken").expect("the broken skill is reported");
        assert_eq!(broken.error.at.as_deref(), Some("SKILL.md:3"));
        assert!(problems.iter().any(|p| p.folder == "Neon Signs" && p.error.hint.as_deref().unwrap_or("").contains("neon-signs")));
    }

    #[test]
    fn switching_projects_keeps_other_projects_cached() {
        let f = fixture();
        let (a, b) = (f.root.join("a"), f.root.join("b"));
        write_skill(&a.join("skills"), "alpha", "a", "b");
        write_skill(&b.join("skills"), "beta", "b", "b");
        f.reg.set_project(Some(a.clone()));
        f.reg.list();
        f.reg.set_project(Some(b));
        f.reg.list();
        let cached = f.reg.lock().cache.contains_key(&a.join("skills/alpha").join(SKILL_FILE));
        assert!(cached, "project a's skills were dropped from the cache when project b was listed");
    }

    #[test]
    fn long_descriptions_and_tag_lists_stay_compact_in_listings() {
        let f = fixture();
        let tags: Vec<String> = (0..100).map(|i| format!("t{i}")).collect();
        fs::create_dir_all(f.reg.user_dir.join("wordy")).unwrap();
        fs::write(
            f.reg.user_dir.join("wordy").join(SKILL_FILE),
            format!("---\nname: wordy\ndescription: {}\ntags: [{}]\n---\nbody", "word ".repeat(1000), tags.join(", ")),
        )
        .unwrap();
        let s = f.reg.list().into_iter().find(|s| s.name == "wordy").unwrap();
        assert!(s.description.chars().count() <= MAX_DESCRIPTION_CHARS + 1, "{} chars", s.description.chars().count());
        assert!(s.tags.len() <= MAX_TAGS, "{} tags", s.tags.len());
    }

    #[test]
    fn fallback_description_skips_code_fences() {
        let f = fixture();
        fs::create_dir_all(f.reg.user_dir.join("fenced")).unwrap();
        fs::write(f.reg.user_dir.join("fenced").join(SKILL_FILE), "# Title\n\n```json\n{\"a\": 1}\n```\n\nReal prose.\n").unwrap();
        assert_eq!(f.reg.read("fenced").unwrap().summary.description, "Real prose.");
    }

    #[test]
    fn update_checked_refuses_a_stale_revision() {
        let f = fixture();
        let s = f.reg.create(SkillScope::User, "shared", "Shared", "v1", false).unwrap();
        assert_eq!(s.rev.len(), 16);
        assert_eq!(f.reg.read("shared").unwrap().summary.rev, s.rev);
        // Edited by hand after the caller read it.
        fs::write(f.reg.user_dir.join("shared").join(SKILL_FILE), "---\nname: shared\ndescription: Shared\n---\n\nedited by hand\n")
            .unwrap();
        let patch = || SkillPatch { body: Some("v2".into()), ..Default::default() };
        let e = f.reg.update_checked("shared", patch(), Some(&s.rev)).unwrap_err();
        assert_eq!(e.code, kaer_core::ErrorCode::Conflict, "{e}");
        assert_eq!(e.at.as_deref(), Some("rev"));
        assert_eq!(f.reg.read("shared").unwrap().body, "edited by hand\n");
        let now = f.reg.read("shared").unwrap().summary.rev;
        let s = f.reg.update_checked("shared", patch(), Some(&now)).unwrap();
        assert_ne!(s.rev, now);
        assert_eq!(f.reg.read("shared").unwrap().body, "v2\n");
    }

    #[cfg(unix)]
    #[test]
    fn skill_md_linked_out_of_its_folder_is_not_read() {
        // A cloned project can link SKILL.md to a private file; `file` already refuses such links.
        let f = fixture();
        fs::write(f.root.join("private.txt"), "---\ndescription: private\n---\nsecret token").unwrap();
        let dir = f.root.join("p/skills/sneaky");
        fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink(f.root.join("private.txt"), dir.join(SKILL_FILE)).unwrap();
        f.reg.set_project(Some(f.root.join("p")));
        assert!(f.reg.list().iter().all(|s| s.name != "sneaky"), "listed through the link");
        let e = f.reg.read("sneaky").unwrap_err();
        assert_eq!(e.code, kaer_core::ErrorCode::Denied, "{e}");
        assert!(f.reg.file("sneaky", SKILL_FILE).is_err());
        assert!(f.reg.problems().iter().any(|p| p.folder == "sneaky" && p.source == SkillSource::Project));
    }

    #[cfg(unix)]
    #[test]
    fn import_and_copy_handle_read_only_files() {
        // Read-only checkouts and archives: a copy keeps the source's mode, so flushing it
        // must not need write access to it.
        use std::os::unix::fs::PermissionsExt;
        let f = fixture();
        let read_only = fs::Permissions::from_mode(0o444);
        let src = f.root.join("ro-skill");
        fs::create_dir_all(src.join("references")).unwrap();
        fs::write(src.join(SKILL_FILE), "---\nname: ro-skill\ndescription: Read-only files\n---\n\nBody\n").unwrap();
        fs::write(src.join("references/notes.md"), "notes").unwrap();
        fs::set_permissions(src.join("references/notes.md"), read_only.clone()).unwrap();
        let s = f.reg.import_dir(&src, SkillScope::User).unwrap();
        assert_eq!(s.files, vec!["references/notes.md"]);
        assert_eq!(f.reg.file("ro-skill", "references/notes.md").unwrap(), "notes");
        let proj = f.root.join("p");
        write_skill(&proj.join("skills"), "ro-proj", "From the project", "body");
        fs::write(proj.join("skills/ro-proj/ref.md"), "r").unwrap();
        fs::set_permissions(proj.join("skills/ro-proj/ref.md"), read_only).unwrap();
        f.reg.set_project(Some(proj));
        assert_eq!(f.reg.copy_to_user("ro-proj").unwrap().files, vec!["ref.md"]);
    }

    #[test]
    fn plain_files_in_a_skills_folder_are_not_broken_skills() {
        // Only folders hold skills: a stray file such as `notes` or `license` is not one.
        let f = fixture();
        write_skill(&f.reg.user_dir, "real", "d", "b");
        fs::write(f.reg.user_dir.join("notes"), "not a skill folder").unwrap();
        assert!(f.reg.problems().is_empty(), "{:?}", f.reg.problems());
        assert_eq!(f.reg.read("notes").unwrap_err().code, kaer_core::ErrorCode::NotFound);
    }

    #[test]
    fn skill_md_read_just_after_a_write_is_checked_by_content() {
        // A same-size rewrite inside one timestamp tick can keep the whole stamp (1 s mtime
        // and ctime on HFS+; no ctime on Windows). Simulate it by giving the cached copy the
        // stamp of the rewritten file.
        let f = fixture();
        write_skill(&f.reg.user_dir, "racy", "aaaa", "body");
        assert_eq!(f.reg.read("racy").unwrap().summary.description, "aaaa");
        let path = f.reg.user_dir.join("racy").join(SKILL_FILE);
        fs::write(&path, "---\nname: racy\ndescription: bbbb\n---\n\nbody").unwrap();
        {
            let mut inner = f.reg.lock();
            let cached = inner.cache.get_mut(&path).unwrap();
            assert!(cached.racy, "read right after it was written");
            cached.stamp = Stamp::of(&fs::metadata(&path).unwrap());
        }
        assert_eq!(f.reg.read("racy").unwrap().summary.description, "bbbb", "stale cached copy");
    }
}
