//! GPU operators backed by wgpu.

pub mod wgsl_compute;
pub mod wgsl_render;

pub use wgsl_compute::WgslCompute;
pub use wgsl_render::WgslRender;
