use std::{sync::mpsc, time::Duration};

use futures::executor::block_on;
use kaleido_core::{
    data::{
        Data,
        cpu_f32::CpuF32Data,
        cpu_midi::{CpuMidiData, CpuMidiVectorData},
        gpu_buffer::GpuBufferData,
    },
    data_spec::{
        CpuDataSpec, DataSpec, GpuDataSpec,
        cpu_f32::CpuF32DataSpec,
        cpu_midi::{CpuMidiDataSpec, CpuMidiVectorDataSpec},
        gpu_buffer::GpuBufferDataSpec,
    },
    graph::{Edge, Graph, InputPort, NodeId, OutputPort},
    operator::{
        EvaluationResult, InputRequirement, Module, Operator, OutputRequirement, PortSpecs,
        RootModule,
    },
};
use kaleido_operator_wasm::{Error, WasmOperator};
use kaleido_renderer::{GraphError, Renderer};

const BUFFER: DataSpec = DataSpec::Gpu(GpuDataSpec::Buffer(GpuBufferDataSpec {
    len: 3,
    element_size: 4,
}));
const SCALAR: DataSpec = DataSpec::Cpu(CpuDataSpec::F32(CpuF32DataSpec));
const PLUGIN: NodeId = NodeId(1);
const DOWNSTREAM: NodeId = NodeId(2);
const UPSTREAM: NodeId = NodeId(3);

fn plugin_ports() -> PortSpecs {
    PortSpecs {
        inputs: [BUFFER, BUFFER, SCALAR]
            .into_iter()
            .map(|spec| (spec, InputRequirement::Required))
            .collect(),
        outputs: vec![
            (BUFFER, OutputRequirement::Required),
            (SCALAR, OutputRequirement::Required),
        ],
    }
}

fn gpu_buffer(device: &wgpu::Device, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 12,
        usage,
        mapped_at_creation: false,
    })
}

fn buffer_data(resource: &wgpu::Buffer) -> Data {
    Data::GpuBuffer(GpuBufferData {
        resource: resource.clone(),
        len: 3,
        element_size: 4,
    })
}

#[derive(Clone)]
struct Inputs {
    upload: wgpu::Buffer,
    source: wgpu::Buffer,
    destination: wgpu::Buffer,
    control: f32,
}

const TEST_MODULE: Module = Module {
    root: RootModule::Std,
    path: &["tests", "wasm"],
};

impl Operator for Inputs {
    const MODULE: Module = TEST_MODULE;

    fn display_name(&self) -> &str {
        "Inputs"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![],
            outputs: vec![
                (BUFFER, OutputRequirement::Required),
                (BUFFER, OutputRequirement::Required),
                (SCALAR, OutputRequirement::Required),
            ],
        }
    }

    fn evaluate(&self, device: &wgpu::Device, _: Vec<Option<Data>>) -> EvaluationResult {
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.upload, 0, &self.source, 0, Some(12));
        Ok((
            vec![
                Some(buffer_data(&self.source)),
                Some(buffer_data(&self.destination)),
                Some(Data::CpuF32(CpuF32Data(self.control))),
            ],
            vec![encoder.finish()],
        ))
    }
}

struct Readback(wgpu::Buffer);

impl Operator for Readback {
    const MODULE: Module = TEST_MODULE;

    fn display_name(&self) -> &str {
        "Readback"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![(BUFFER, InputRequirement::Required)],
            outputs: vec![],
        }
    }

    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        let mut encoder = device.create_command_encoder(&Default::default());
        let Some(Data::GpuBuffer(input)) = &inputs[0] else {
            panic!("expected buffer");
        };
        encoder.copy_buffer_to_buffer(&input.resource, 0, &self.0, 0, Some(12));
        Ok((vec![], vec![encoder.finish()]))
    }
}

enum TestOperator {
    Inputs(Inputs),
    Plugin(WasmOperator),
    Readback(Readback),
}

impl Operator for TestOperator {
    const MODULE: Module = TEST_MODULE;

    fn display_name(&self) -> &str {
        match self {
            Self::Inputs(operator) => operator.display_name(),
            Self::Plugin(operator) => operator.display_name(),
            Self::Readback(operator) => operator.display_name(),
        }
    }

    fn port_specs(&self) -> PortSpecs {
        match self {
            Self::Inputs(operator) => operator.port_specs(),
            Self::Plugin(operator) => operator.port_specs(),
            Self::Readback(operator) => operator.port_specs(),
        }
    }

    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        match self {
            Self::Inputs(operator) => operator.evaluate(device, inputs),
            Self::Plugin(operator) => operator.evaluate(device, inputs),
            Self::Readback(operator) => operator.evaluate(device, inputs),
        }
    }
}

fn graph_with_plugin(inputs: Inputs, plugin: WasmOperator) -> Graph<TestOperator> {
    let mut graph = Graph::default();
    graph.nodes.insert(UPSTREAM, TestOperator::Inputs(inputs));
    graph.nodes.insert(PLUGIN, TestOperator::Plugin(plugin));
    for index in 0..3 {
        graph.edges.push(Edge {
            source: OutputPort {
                node: UPSTREAM,
                index,
            },
            destination: InputPort {
                node: PLUGIN,
                index,
            },
        });
    }
    graph
}

fn map_bytes(device: &wgpu::Device, buffer: &wgpu::Buffer) -> Vec<u8> {
    let slice = buffer.slice(..);
    let (sender, receiver) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        sender.send(result).unwrap()
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    receiver.recv().unwrap().unwrap();
    let bytes = slice.get_mapped_range().unwrap().to_vec();
    buffer.unmap();
    bytes
}

fn component() -> Vec<u8> {
    let path = std::env::var_os("KALEIDO_TEST_PLUGIN")
        .expect("set KALEIDO_TEST_PLUGIN to the built graph_test_plugin.wasm");
    wit_component::ComponentEncoder::default()
        .module(&std::fs::read(path).unwrap())
        .unwrap()
        .adapter(
            "wasi_snapshot_preview1",
            wasi_preview1_component_adapter_provider::WASI_SNAPSHOT_PREVIEW1_REACTOR_ADAPTER,
        )
        .unwrap()
        .validate(true)
        .encode()
        .unwrap()
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn midi_values_and_optional_outputs_round_trip_through_guest() {
    let renderer = block_on(Renderer::<WasmOperator>::new()).unwrap();
    let midi = DataSpec::Cpu(CpuDataSpec::Midi(CpuMidiDataSpec));
    let batch = DataSpec::Cpu(CpuDataSpec::MidiVector(CpuMidiVectorDataSpec));
    let ports = PortSpecs {
        inputs: vec![
            (midi, InputRequirement::Required),
            (batch, InputRequirement::Required),
        ],
        outputs: vec![
            (midi, OutputRequirement::Required),
            (batch, OutputRequirement::Required),
            (midi, OutputRequirement::Optional),
        ],
    };
    let guest = WasmOperator::new(
        renderer.device(),
        renderer.queue(),
        "MIDI passthrough",
        ports,
        component(),
        Duration::from_secs(2),
    )
    .unwrap()
    .reuse_instance();
    let message = CpuMidiData {
        timestamp_micros: u64::from(u32::MAX) + 1,
        bytes: vec![0x90, 60, 127],
    };
    let sysex = CpuMidiData {
        timestamp_micros: message.timestamp_micros + 1,
        bytes: vec![0xf0, 0x7d, 1, 2, 3, 0xf7],
    };
    for messages in [vec![message.clone(), sysex], vec![]] {
        let batch = CpuMidiVectorData { messages };
        let (outputs, commands) = guest
            .evaluate(
                renderer.device(),
                vec![
                    Some(Data::CpuMidi(message.clone())),
                    Some(Data::CpuMidiVector(batch.clone())),
                ],
            )
            .unwrap();
        let [
            Some(Data::CpuMidi(output_message)),
            Some(Data::CpuMidiVector(output_batch)),
            optional_message,
        ] = outputs.as_slice()
        else {
            panic!("expected a MIDI message and batch");
        };
        assert_eq!(output_message, &message);
        assert_eq!(output_batch, &batch);
        match (optional_message, batch.messages.first()) {
            (Some(Data::CpuMidi(actual)), Some(expected)) => assert_eq!(actual, expected),
            (None, None) => {}
            _ => panic!("expected the optional output to match the first MIDI message"),
        }
        assert!(commands.is_empty());
    }
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn submitted_commands_follow_graph_and_guest_order() {
    let component = component();
    let mut renderer = block_on(Renderer::new()).unwrap();
    let device = renderer.device();
    let upload = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 12,
        usage: wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: true,
    });
    upload
        .slice(..)
        .get_mapped_range_mut()
        .unwrap()
        .copy_from_slice(&[7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    upload.unmap();
    let readback = gpu_buffer(
        device,
        wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
    );
    let inputs = Inputs {
        upload,
        control: -42.5,
        source: gpu_buffer(
            device,
            wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::STORAGE,
        ),
        destination: gpu_buffer(
            device,
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
        ),
    };
    let plugin = WasmOperator::new(
        device,
        renderer.queue(),
        "Wasm copy",
        plugin_ports(),
        &component,
        Duration::from_secs(2),
    )
    .unwrap();
    let mut graph = graph_with_plugin(inputs, plugin);
    graph.nodes.insert(
        DOWNSTREAM,
        TestOperator::Readback(Readback(readback.clone())),
    );
    graph.edges.push(Edge {
        source: OutputPort {
            node: PLUGIN,
            index: 0,
        },
        destination: InputPort {
            node: DOWNSTREAM,
            index: 0,
        },
    });
    renderer.set_graph(graph);
    let frame = renderer.render_graph().unwrap();
    let scalar_port = OutputPort {
        node: PLUGIN,
        index: 1,
    };
    assert!(matches!(&frame.outputs[&scalar_port], Data::CpuF32(value) if value.0 == -42.5));
    assert_eq!(
        map_bytes(renderer.device(), &readback),
        [7, 0, 0, 0, 0xa6, 0, 0, 0, 0xbb, 0, 0, 0]
    );
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn rejects_a_device_from_another_instance() {
    let renderer = block_on(Renderer::<WasmOperator>::new()).unwrap();
    let other = block_on(Renderer::<WasmOperator>::new()).unwrap();
    let plugin = WasmOperator::new(
        renderer.device(),
        renderer.queue(),
        "Wasm copy",
        plugin_ports(),
        component(),
        Duration::from_secs(2),
    )
    .unwrap()
    .reuse_instance();

    let error = plugin.evaluate(other.device(), Vec::new()).unwrap_err();
    assert!(matches!(error.downcast_ref(), Some(Error::DeviceMismatch)));
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn timeout_discards_guest_commands_and_allows_another_frame() {
    let component = component();
    let mut renderer = block_on(Renderer::new()).unwrap();
    let device = renderer.device();
    let upload = gpu_buffer(
        device,
        wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
    );
    let uploaded = [7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    renderer.queue().write_buffer(&upload, 0, &uploaded);
    let source = gpu_buffer(
        device,
        wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::STORAGE,
    );
    let destination = gpu_buffer(
        device,
        wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
    );
    let mut input = Inputs {
        control: 1.0,
        upload,
        source: source.clone(),
        destination,
    };
    let guest = WasmOperator::new(
        device,
        renderer.queue(),
        "Loop",
        plugin_ports(),
        &component,
        Duration::from_millis(150),
    )
    .unwrap()
    .reuse_instance();
    for _ in 0..2 {
        let result = guest.evaluate(
            device,
            vec![
                Some(buffer_data(&input.source)),
                Some(buffer_data(&input.destination)),
                Some(Data::CpuF32(CpuF32Data(input.control))),
            ],
        );
        assert!(result.unwrap_err().to_string().contains("deadline"));
    }

    renderer.set_graph(graph_with_plugin(input.clone(), guest));
    let frame = renderer.render_graph().unwrap();
    assert!(matches!(
        frame.errors.as_slice(),
        [GraphError::Evaluation { node: PLUGIN, message }] if message.contains("deadline")
    ));
    assert!(!frame.outputs.keys().any(|port| port.node == PLUGIN));
    let device = renderer.device();
    let readback = gpu_buffer(
        device,
        wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
    );
    for (buffer, expected) in [(&source, uploaded), (&input.destination, [0; 12])] {
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(buffer, 0, &readback, 0, Some(12));
        renderer.queue().submit([encoder.finish()]);
        assert_eq!(map_bytes(device, &readback), expected);
    }
    assert!(renderer.render_graph().unwrap().errors.is_empty());

    input.control = 2.0;
    let invalid = WasmOperator::new(
        renderer.device(),
        renderer.queue(),
        "Out-of-bounds copy",
        plugin_ports(),
        &component,
        Duration::from_secs(2),
    )
    .unwrap();
    renderer.set_graph(graph_with_plugin(input.clone(), invalid));
    let frame = renderer.render_graph().unwrap();
    assert!(matches!(
        frame.errors.as_slice(),
        [GraphError::Evaluation { node: PLUGIN, message }] if message.to_lowercase().contains("copy")
    ));

    let device = renderer.device();
    let readback = gpu_buffer(
        device,
        wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
    );
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(&source, 0, &readback, 0, Some(12));
    renderer.queue().submit([encoder.finish()]);
    assert_eq!(map_bytes(device, &readback), uploaded);

    input.control = 0.0;
    let guest = WasmOperator::new(
        device,
        renderer.queue(),
        "Wasm copy",
        plugin_ports(),
        &component,
        Duration::from_secs(2),
    )
    .unwrap();
    renderer.set_graph(graph_with_plugin(input, guest));
    assert!(renderer.render_graph().unwrap().errors.is_empty());
}
