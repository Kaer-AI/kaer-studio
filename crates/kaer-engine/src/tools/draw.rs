//! `draw` tool — docs/TOOLS.md (draw). SVG markup, ink strokes and generated
//! shapes become editable nodes in one group, committed as one undo step.

mod imp;

pub(crate) use imp::run;
