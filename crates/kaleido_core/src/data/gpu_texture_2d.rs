/// A GPU resource holding a 2D texture with dimensions in texels.
#[derive(Debug, Clone)]
pub struct GpuTexture2DData {
    pub resource: wgpu::Texture,
    pub width: usize,
    pub height: usize,
    /// Size of each texel in bytes.
    pub element_size: usize,
}
