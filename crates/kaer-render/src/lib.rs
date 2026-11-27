//! # kaer-render
//!
//! Scene → SVG (shared by the UI and exports), rasterisation with resvg, node
//! geometry, contact sheets, and the raster paint engine.

mod fonts;
mod geometry;
pub mod ink;
pub mod paint;
pub mod raster;
pub mod sheet;
pub mod svg;

pub use image::RgbaImage;
pub use raster::{encode_jpeg, encode_png, encode_webp, AssetSource, NoAssets, NodeGeom, RenderOptions, Renderer};
pub use sheet::{contact_sheet, onion_skin};
pub use svg::{layer_version, scene_svg, scene_svg_ext, SvgExtras, SvgOptions};
