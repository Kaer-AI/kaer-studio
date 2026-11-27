//! # kaer-store
//!
//! Storage for Kaer Studio: the workspace folder and its trash, one SQLite
//! database per project (scenes, append-only history, checkpoints, library,
//! reviews, comments, assistant threads), content-addressed asset files, the
//! per-user config dir, and path helpers for exports and file serving.
//!
//! ```text
//! <workspace>/<slug>/project.kaer   SQLite (WAL)
//! <workspace>/<slug>/assets/ab/<hash>
//! <workspace>/<slug>/exports/  renders/
//! <workspace>/.kaer/server.json
//! <workspace>/.trash/<slug>-<ts>/
//! ```

pub mod assets;
pub mod config;
pub mod paths;
pub mod project;
mod util;
pub mod workspace;

/// Id of a committed transaction (increasing).
pub type TxnId = i64;

pub use assets::{AssetLimits, AssetStore};
pub use config::{ConfigDir, Settings};
pub use project::{
    Checkpoint, CheckpointInfo, Comment, HistoryQuery, NewComment, NewReview, NewTxn, Project, ProjectOptions, Review, ReviewStatus, SceneInfo,
    ThreadInfo, TxnKind, TxnRecord, TxnSummary, UndoScope,
};
pub use workspace::{ProjectSummary, ServerInfo, TrashEntry, Workspace};
