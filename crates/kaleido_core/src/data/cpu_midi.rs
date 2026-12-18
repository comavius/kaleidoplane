/// A MIDI message held on the CPU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuMidiData {
    /// Timestamp in microseconds from a reference point fixed for the connection.
    pub timestamp_micros: u64,
    /// The original MIDI message bytes, including the status byte.
    pub bytes: Vec<u8>,
}

/// A batch of MIDI messages whose length can vary between evaluations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuMidiVectorData {
    /// The messages in receive order.
    pub messages: Vec<CpuMidiData>,
}
