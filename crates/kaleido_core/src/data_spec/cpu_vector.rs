/// A CPU vector with a known number of elements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuVectorDataSpec {
    /// Number of elements in the vector.
    pub len: usize,
}
