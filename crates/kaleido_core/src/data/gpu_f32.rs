/// A GPU resource holding a single 32-bit floating-point value.
#[derive(Debug, Clone)]
pub struct GpuF32Data(pub wgpu::Buffer);
