/// A 3D GPU texture with known dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuTexture3DDataSpec {
    /// Width in texels.
    pub width: usize,
    /// Height in texels.
    pub height: usize,
    /// Depth in texels.
    pub depth: usize,
    /// Size of each texel in bytes.
    pub element_size: usize,
}
