//! Receives MIDI input for Kaleidoplane graphs.

use std::sync::{Arc, Mutex};

use kaleido_core::{
    data::{
        Data,
        cpu_midi::{CpuMidiData, CpuMidiVectorData},
    },
    data_spec::{CpuDataSpec, DataSpec, cpu_midi::CpuMidiVectorDataSpec},
    operator::{EvaluationResult, Operator, PortSpecs},
};
use midir::{ConnectError, MidiInputConnection};

pub use midir::{MidiInput, MidiInputPort};

/// Receives MIDI from one port and emits one vector of messages per evaluation.
///
/// Each evaluation drains the received messages in order. An empty interval
/// produces an empty vector. Dropping the operator closes the connection.
pub struct MidiInputOperator {
    // The connection is Send, while the operator must also be Sync.
    _connection: Mutex<MidiInputConnection<()>>,
    pending: Arc<Mutex<Vec<CpuMidiData>>>,
}

impl MidiInputOperator {
    /// Connects to a port selected from `input.ports()` and starts receiving messages.
    ///
    /// ```no_run
    /// use kaleido_operator_midi::{MidiInput, MidiInputOperator};
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let input = MidiInput::new("Kaleidoplane")?;
    /// let ports = input.ports();
    /// let port = ports.first().ok_or("no MIDI input ports available")?;
    /// let operator = MidiInputOperator::connect(input, port)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn connect(
        input: MidiInput,
        port: &MidiInputPort,
    ) -> Result<Self, ConnectError<MidiInput>> {
        let pending = Arc::new(Mutex::new(Vec::new()));
        let received = Arc::clone(&pending);
        let connection = input.connect(
            port,
            "Kaleidoplane MIDI Input",
            move |timestamp_micros, bytes, _| {
                let message = CpuMidiData {
                    timestamp_micros,
                    bytes: bytes.to_vec(),
                };
                received.lock().unwrap().push(message);
            },
            (),
        )?;

        Ok(Self {
            _connection: Mutex::new(connection),
            pending,
        })
    }
}

impl Operator for MidiInputOperator {
    fn display_name(&self) -> &str {
        "MIDI Input"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: Vec::new(),
            outputs: vec![DataSpec::Cpu(CpuDataSpec::MidiVector(
                CpuMidiVectorDataSpec,
            ))],
        }
    }

    fn evaluate(&self, _: &wgpu::Device, _inputs: Vec<Option<Data>>) -> EvaluationResult {
        let messages = std::mem::take(&mut *self.pending.lock().unwrap());
        Ok((
            vec![Data::CpuMidiVector(CpuMidiVectorData { messages })],
            Vec::new(),
        ))
    }
}
