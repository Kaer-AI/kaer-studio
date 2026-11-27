//! Database schema and migrations, versioned with `PRAGMA user_version`.

use crate::util::DbResult;
use kaer_core::{KaerError, Result};
use rusqlite::Connection;

/// Migrations in order; `MIGRATIONS[i]` takes the schema from version `i` to `i + 1`.
const MIGRATIONS: &[&str] = &[V1];

/// Current schema version.
pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

const V1: &str = r#"
CREATE TABLE meta (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    doc TEXT NOT NULL,
    updated_ms INTEGER NOT NULL
);
CREATE TABLE scenes (
    id TEXT PRIMARY KEY,
    ord INTEGER NOT NULL,
    kind TEXT NOT NULL,
    doc TEXT NOT NULL,
    info TEXT NOT NULL,
    rev INTEGER NOT NULL,
    deleted_ms INTEGER
);
CREATE INDEX scenes_live ON scenes(deleted_ms, ord, id);
CREATE TABLE txns (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    scene TEXT NOT NULL REFERENCES scenes(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    rev_before INTEGER NOT NULL,
    rev INTEGER NOT NULL,
    author TEXT NOT NULL,
    author_kind TEXT NOT NULL,
    session TEXT,
    summary TEXT NOT NULL,
    op_count INTEGER NOT NULL,
    ops TEXT NOT NULL,
    inverse TEXT NOT NULL,
    focus TEXT,
    created_ms INTEGER NOT NULL,
    undo_of INTEGER,
    undone_by INTEGER
);
CREATE INDEX txns_scene ON txns(scene, id);
CREATE INDEX txns_scene_author ON txns(scene, author, id);
CREATE INDEX txns_scene_session ON txns(scene, session, id);
CREATE INDEX txns_author ON txns(author, id);
CREATE TABLE checkpoints (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    scene TEXT REFERENCES scenes(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    scene_count INTEGER NOT NULL,
    snapshot TEXT NOT NULL,
    created_ms INTEGER NOT NULL
);
CREATE TABLE library (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    doc TEXT NOT NULL,
    created_ms INTEGER NOT NULL
);
CREATE TABLE assets (
    hash TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    mime TEXT NOT NULL,
    name TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    w INTEGER,
    h INTEGER,
    duration_ms INTEGER,
    source TEXT,
    created_ms INTEGER NOT NULL
);
CREATE INDEX assets_kind ON assets(kind, created_ms);
CREATE TABLE reviews (
    id TEXT PRIMARY KEY,
    scene TEXT NOT NULL REFERENCES scenes(id) ON DELETE CASCADE,
    frame INTEGER NOT NULL,
    message TEXT NOT NULL,
    status TEXT NOT NULL,
    note TEXT,
    author TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    decided_ms INTEGER,
    image TEXT
);
CREATE INDEX reviews_created ON reviews(created_ms);
CREATE TABLE comments (
    id TEXT PRIMARY KEY,
    scene TEXT NOT NULL REFERENCES scenes(id) ON DELETE CASCADE,
    frame INTEGER,
    x REAL,
    y REAL,
    text TEXT NOT NULL,
    author TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    resolved INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX comments_scene ON comments(scene, created_ms);
CREATE TABLE threads (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    doc TEXT NOT NULL,
    updated_ms INTEGER NOT NULL
);
CREATE TABLE kv (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_ms INTEGER NOT NULL
);
"#;

/// Connection pragmas applied on every open.
pub(crate) fn configure(conn: &Connection) -> Result<()> {
    conn.busy_timeout(std::time::Duration::from_secs(5)).db()?;
    let mode: String = conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0)).db()?;
    if !mode.eq_ignore_ascii_case("wal") {
        tracing::warn!(mode, "project database is not in WAL mode");
    }
    conn.pragma_update(None, "synchronous", "NORMAL").db()?;
    conn.pragma_update(None, "foreign_keys", "ON").db()?;
    conn.set_prepared_statement_cache_capacity(64);
    Ok(())
}

/// Bring the schema up to [`SCHEMA_VERSION`].
pub(crate) fn migrate(conn: &mut Connection) -> Result<()> {
    let version: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).db()?;
    if version > SCHEMA_VERSION {
        return Err(KaerError::unsupported(format!(
            "project database schema v{version} is newer than this build supports (v{SCHEMA_VERSION})"
        ))
        .with_hint("update Kaer Studio to open this project"));
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
        let tx = conn.transaction().db()?;
        tx.execute_batch(sql).db()?;
        tx.pragma_update(None, "user_version", (i + 1) as u32).db()?;
        tx.commit().db()?;
    }
    Ok(())
}
