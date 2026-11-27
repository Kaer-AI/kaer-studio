//! `edit` tool — docs/TOOLS.md (edit): batched, atomic, undoable scene edits.

mod imp;

pub(crate) use imp::run;
