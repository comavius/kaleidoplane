/// A GPU resource holding a 3D texture with dimensions in texels.
#[derive(Debug, Clone)]
pub struct GpuTexture3DData {
    pub resource: wgpu::Texture,
    pub width: usize,
    pub height: usize,
    pub depth: usize,
    /// Size of each texel in bytes.
    pub element_size: usize,
}
