/// A GPU resource holding a buffer of elements of equal size.
#[derive(Debug, Clone)]
pub struct GpuBufferData {
    pub resource: wgpu::Buffer,
    /// Number of elements in the buffer.
    pub len: usize,
    /// Size of each element in bytes.
    pub element_size: usize,
}
