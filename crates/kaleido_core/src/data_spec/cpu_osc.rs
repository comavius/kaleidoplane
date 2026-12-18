/// The specification for a decoded OSC message.
///
/// The address, number of arguments, and argument types can vary per message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuOscDataSpec;

/// A vector of OSC messages whose length is determined at evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuOscVectorDataSpec;
