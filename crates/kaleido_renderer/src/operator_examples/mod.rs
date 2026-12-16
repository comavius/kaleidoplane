//! Small, deterministic operators for wiring tests and renderer examples.
//!
//! Port indices start at zero. GPU operators must be constructed with the
//! device used to evaluate their graph.

mod gpu_scalar;
mod scalar;
mod string;
mod texture;

pub use gpu_scalar::{AddGpuF32, UploadF32};
pub use scalar::{AddF32, ConstantF32, MinMaxF32, ScaleF32};
pub use string::{ConcatStrings, ConstantString};
pub use texture::{CopyTexture2D, GrayscaleTexture, SolidColor};
