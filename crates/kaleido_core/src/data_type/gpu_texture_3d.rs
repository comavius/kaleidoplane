/// The type of a three-dimensional GPU texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuTexture3DDataType {
    /// Size of each texel in bytes.
    pub element_size: usize,
}
