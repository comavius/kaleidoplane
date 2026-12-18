/// A decoded OSC message held on the CPU.
#[derive(Debug, Clone, PartialEq)]
pub struct CpuOscData {
    /// The OSC address pattern from the message.
    pub address: String,
    /// The arguments in message order.
    pub arguments: Vec<OscArgument>,
}

/// A batch of OSC messages whose length can vary between evaluations.
#[derive(Debug, Clone, PartialEq)]
pub struct CpuOscVectorData {
    /// The messages in receive order.
    pub messages: Vec<CpuOscData>,
}

/// An OSC argument identified by its type tag.
#[derive(Debug, Clone, PartialEq)]
pub enum OscArgument {
    I32(i32),
    F32(f32),
    String(String),
    Blob(Vec<u8>),
    I64(i64),
    /// An NTP 32.32 time tag. Zero seconds and a fractional field of one mean immediately.
    Timetag {
        /// Whole seconds since 1900-01-01 00:00:00 UTC.
        seconds: u32,
        /// Fractional seconds in units of 2^-32 seconds.
        fractional: u32,
    },
    F64(f64),
    Symbol(String),
    Char(char),
    Rgba {
        red: u8,
        green: u8,
        blue: u8,
        alpha: u8,
    },
    Midi {
        port: u8,
        status: u8,
        data1: u8,
        data2: u8,
    },
    Bool(bool),
    Nil,
    Infinitum,
    Array(Vec<OscArgument>),
}
