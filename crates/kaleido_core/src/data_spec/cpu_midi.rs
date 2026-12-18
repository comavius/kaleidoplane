/// The specification for a MIDI message of variable byte length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuMidiDataSpec;

/// A vector of MIDI messages whose length is determined at evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuMidiVectorDataSpec;
