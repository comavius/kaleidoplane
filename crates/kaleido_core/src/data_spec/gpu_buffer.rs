/// A GPU buffer with a known number of elements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuBufferDataSpec {
    /// Number of elements in the buffer.
    pub len: usize,
    /// Size of each element in bytes.
    pub element_size: usize,
}
