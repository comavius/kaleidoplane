/// The type of a two-dimensional GPU texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuTexture2DDataType {
    /// Size of each texel in bytes.
    pub element_size: usize,
}
