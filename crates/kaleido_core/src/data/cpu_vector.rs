/// A variable-length sequence of CPU values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuVectorData<Element> {
    /// The elements in order.
    pub elements: Vec<Element>,
}

impl<Element> CpuVectorData<Element> {
    /// Creates an empty vector.
    pub fn new() -> Self {
        Self {
            elements: Vec::new(),
        }
    }
}
