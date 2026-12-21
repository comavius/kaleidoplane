//! Receives and sends MIDI messages in Kaleidoplane graphs.

use std::sync::{Arc, Mutex};

use kaleido_core::{
    data::{
        Data,
        cpu_midi::{CpuMidiData, CpuMidiVectorData},
    },
    data_spec::{CpuDataSpec, DataSpec, cpu_midi::CpuMidiVectorDataSpec},
    operator::{
        EvaluationResult, InputRequirement, Module, Operator, OutputRequirement, PortSpecs,
        RootModule,
    },
};
use midir::{ConnectError, MidiInputConnection, MidiOutputConnection};

pub use midir::{MidiInput, MidiInputPort, MidiOutput, MidiOutputPort};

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

const MIDI_MODULE: Module = Module {
    root: RootModule::Std,
    path: &["midi"],
};

impl Operator for MidiInputOperator {
    const MODULE: Module = MIDI_MODULE;

    fn display_name(&self) -> &str {
        "MIDI Input"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: Vec::new(),
            outputs: vec![(
                DataSpec::Cpu(CpuDataSpec::MidiVector(CpuMidiVectorDataSpec)),
                OutputRequirement::Required,
            )],
        }
    }

    fn evaluate(&self, _: &wgpu::Device, _inputs: Vec<Option<Data>>) -> EvaluationResult {
        let messages = std::mem::take(&mut *self.pending.lock().unwrap());
        Ok((
            vec![Some(Data::CpuMidiVector(CpuMidiVectorData { messages }))],
            Vec::new(),
        ))
    }
}

/// Sends a batch of raw MIDI messages to one port during graph evaluation.
///
/// Connect a `CpuMidiVector` to input 0. Full graph evaluation runs this sink.
/// Messages are sent immediately in vector order. The first send error ends
/// the batch and is returned to the renderer. Dropping the operator closes
/// the connection.
pub struct MidiOutputOperator {
    connection: Mutex<MidiOutputConnection>,
}

impl MidiOutputOperator {
    /// Opens a port selected from `output.ports()`.
    ///
    /// ```no_run
    /// use kaleido_operator_midi::{MidiOutput, MidiOutputOperator};
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let output = MidiOutput::new("Kaleidoplane")?;
    /// let ports = output.ports();
    /// let port = ports.first().ok_or("no MIDI output ports available")?;
    /// let operator = MidiOutputOperator::connect(output, port)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn connect(
        output: MidiOutput,
        port: &MidiOutputPort,
    ) -> Result<Self, ConnectError<MidiOutput>> {
        let connection = output.connect(port, "Kaleidoplane MIDI Output")?;
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }
}

impl Operator for MidiOutputOperator {
    const MODULE: Module = MIDI_MODULE;

    fn display_name(&self) -> &str {
        "MIDI Output"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![(
                DataSpec::Cpu(CpuDataSpec::MidiVector(CpuMidiVectorDataSpec)),
                InputRequirement::Required,
            )],
            outputs: Vec::new(),
        }
    }

    fn evaluate(&self, _: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        let [Some(Data::CpuMidiVector(batch))] = inputs.as_slice() else {
            return Err("MIDI Output expects a MIDI vector on input 0".into());
        };
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| "MIDI Output connection lock is poisoned")?;
        for message in &batch.messages {
            connection.send(&message.bytes)?;
        }
        Ok((Vec::new(), Vec::new()))
    }
}
