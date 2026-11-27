//! # kaer-core
//!
//! The pure heart of Kaer Studio: the scene model agents and humans edit, the
//! invertible operations that change it, property validation, target resolution
//! and animation evaluation. No IO, no rendering, no async.

pub mod anim;
pub mod color;
pub mod edit;
pub mod error;
pub mod geom;
pub mod ids;
pub mod model;
pub mod ops;
pub mod outline;
pub mod props;
pub mod resolve;

pub use error::{ErrorCode, KaerError, Result};
pub use model::*;
