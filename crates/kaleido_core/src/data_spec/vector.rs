/// A vector with a known number of elements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VectorDataSpec {
    /// Number of elements in the vector.
    pub len: usize,
}
