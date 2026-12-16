/// The port type for a decoded OSC message held on the CPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuOscDataType;

/// The port type for a variable-length vector of OSC messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuOscVectorDataType;
