/// The port type for a MIDI message held on the CPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuMidiDataType;

/// The port type for a variable-length vector of MIDI messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuMidiVectorDataType;
