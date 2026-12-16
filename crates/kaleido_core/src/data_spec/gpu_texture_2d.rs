/// A 2D GPU texture with known dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuTexture2DDataSpec {
    /// Width in texels.
    pub width: usize,
    /// Height in texels.
    pub height: usize,
    /// Size of each texel in bytes.
    pub element_size: usize,
}
