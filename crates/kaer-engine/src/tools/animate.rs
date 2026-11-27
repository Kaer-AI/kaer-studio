//! `animate` tool — docs/TOOLS.md (animate). Keyframe presets compiled by
//! [`crate::presets::compile`] and applied as one edit batch (one undo step).

mod imp;

pub(crate) use imp::run;
