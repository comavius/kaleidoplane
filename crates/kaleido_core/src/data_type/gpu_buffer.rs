/// The type of a GPU buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuBufferDataType {
    /// Size of each element in bytes.
    pub element_size: usize,
}
