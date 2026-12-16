/// A variable-length sequence stored on the CPU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VectorData<Element> {
    /// The elements in order.
    pub elements: Vec<Element>,
}

impl<Element> VectorData<Element> {
    /// Creates an empty vector.
    pub fn new() -> Self {
        Self {
            elements: Vec::new(),
        }
    }
}
