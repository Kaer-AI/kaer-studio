//! Raster paint engine: brushes, flood fill, gradients, filled polygons and tiled
//! layer storage. Layers are premultiplied RGBA8 in memory and 256×256
//! straight-alpha PNG tiles on disk.

pub(crate) mod blur;
pub mod brush;
pub(crate) mod curve;
pub mod fill;
pub mod layer;
pub mod noise;
pub mod poly;

pub use brush::{Brush, BrushPreset};
pub use fill::{clear, flood_fill, gradient, try_gradient, MAX_EXPAND};
pub use poly::{fill_polygon, MAX_FEATHER};
pub use layer::{decode_png_rgba, encode_rgba_png, premultiply, tile_rect, tileset_hash, unpremultiply, DecodedTile, DirtyRect, LayerPixels};

/// Paint a stroke (`[x, y, pressure]` in layer px; pressure < 0 = unknown) onto the layer.
pub fn stroke(layer: &mut LayerPixels, points: &[[f32; 3]], brush: &Brush) -> DirtyRect {
    brush::stroke(layer, points, brush)
}
