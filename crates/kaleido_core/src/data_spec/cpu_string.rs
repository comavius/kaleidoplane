/// A CPU string with a known UTF-8 byte length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuStringDataSpec {
    /// Length of the UTF-8 string in bytes.
    pub len: usize,
}
