//! `paint` tool — docs/TOOLS.md (paint), docs/ENGINE.md (Paint).
//!
//! Raster painting on paint layers: clear → gradient → fills → polygons →
//! strokes (or the call's `order`), applied to a decoded copy of one cel ([`kaer_render::paint::LayerPixels`], cached in
//! [`PaintState`]). Only the tiles whose pixels changed are encoded, stored as
//! assets in one batch and committed as one `Op::Tiles`, so undo is a pointer
//! swap back to the old tile hashes.

mod cache;
mod imp;
mod request;
mod tiles;

pub(crate) use cache::PaintState;
pub(crate) use imp::run;
