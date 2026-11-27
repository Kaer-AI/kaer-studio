//! `skills` tool — docs/TOOLS.md (skills). Phase 2 owner: engine-ext.
//!
//! Agents list, read and create craft skills; the person also updates,
//! deletes, enables/disables, customises (copy) and imports them. Every
//! mutation emits `skills.changed`.

mod imp;

pub(crate) use imp::run;
