use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use bevy_tasks::{ComputeTaskPool, TaskPoolBuilder};
use kaleido_core::{
    data::{Data, cpu_f32::CpuF32Data},
    data_spec::{CpuDataSpec, DataSpec, cpu_f32::CpuF32DataSpec},
    graph::{Edge, Graph, InputPort, NodeId, OutputPort},
    operator::{
        EvaluationResult, InputRequirement, Module, Operator, OutputRequirement, PortSpecs,
        RootModule,
    },
};
use kaleido_renderer::{
    GraphError, GraphSession, OperatorIssue, OutputValue, Renderer, RendererFrame,
    RendererOperator, demo_app,
    operator_examples::{
        AddF32, AddGpuF32, ConcatStrings, ConstantF32, ConstantString, CopyTexture2D,
        GrayscaleTexture, MinMaxF32, ScaleF32, SolidColor, UploadF32,
    },
};

const SIZE: [u32; 2] = [16, 16];

#[test]
fn renderer_operator_reports_the_variant_module() {
    let builtin: RendererOperator<ScalarOutput> = ConstantF32(1.0).into();
    let custom = RendererOperator::custom(ScalarOutput(OutputRequirement::Optional, None));

    assert_eq!(builtin.module(), ConstantF32::MODULE);
    assert_eq!(custom.module(), ScalarOutput::MODULE);
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn fixed_demo_apps_keep_separate_graph_state() {
    let renderer = open_renderer::<RendererOperator>();
    let mut first = demo_app(renderer.device().clone(), renderer.queue().clone());
    let mut second = demo_app(renderer.device().clone(), renderer.queue().clone());

    first.update();
    first.update();
    second.update();

    let first = first.world().resource::<RendererFrame>();
    let second = second.world().resource::<RendererFrame>();
    assert!(matches!(&first.values[&output(1)], OutputValue::Text(value) if value == "0.2500"));
    assert!(matches!(&second.values[&output(1)], OutputValue::Text(value) if value == "0.0000"));
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn removes_a_failed_operator_and_submits_the_successful_branch() {
    let mut renderer = open_renderer();
    let dropped = Arc::new(AtomicBool::new(false));
    let expected = [255, 0, 0, 255];
    let mut graph = Graph::default();
    graph.nodes.insert(
        NodeId(1),
        RendererOperator::custom(FailingScalar(dropped.clone())),
    );
    graph.nodes.insert(NodeId(2), ScaleF32(2.0).into());
    graph.nodes.insert(
        NodeId(3),
        SolidColor::new(renderer.device(), SIZE, expected).into(),
    );
    graph.nodes.insert(
        NodeId(4),
        CopyTexture2D::new(renderer.device(), SIZE).into(),
    );
    connect(&mut graph, 1, 2, 0);
    connect(&mut graph, 3, 4, 0);
    renderer.set_graph(graph);

    let frame = renderer.render_graph().unwrap();
    assert!(matches!(
        frame.errors.as_slice(),
        [GraphError::Evaluation {
            node: NodeId(1),
            ..
        }]
    ));
    assert!(dropped.load(Ordering::Relaxed));
    assert!(!frame.outputs.contains_key(&output(2)));
    let Data::GpuTexture2D(value) = &frame.outputs[&output(4)] else {
        panic!("expected a texture from the successful branch");
    };
    assert_submitted_texture_pixels(&renderer, &value.resource, expected);

    let next = renderer.render_graph().unwrap();
    assert!(next.errors.is_empty());
    assert!(next.outputs.contains_key(&output(4)));
    assert!(!next.outputs.contains_key(&output(2)));
    assert!(matches!(
        renderer.render_frame(output(2)),
        Err(GraphError::BlockedOutput(port)) if port == output(2)
    ));
}

struct FailingScalar(Arc<AtomicBool>);

#[test]
#[ignore = "requires a wgpu adapter"]
fn session_keeps_failed_and_blocked_nodes_in_the_graph_description() {
    let dropped = Arc::new(AtomicBool::new(false));
    let mut graph = Graph::default();
    graph.nodes.insert(
        NodeId(1),
        RendererOperator::custom(FailingScalar(dropped.clone())),
    );
    graph.nodes.insert(NodeId(2), ScaleF32(2.0).into());
    graph.nodes.insert(NodeId(3), ConstantF32(3.0).into());
    connect(&mut graph, 1, 2, 0);
    let edges = graph.edges.clone();
    let mut app = bevy_app::App::new();
    GraphSession::new(open_renderer(), graph).install(&mut app);

    app.update();
    let frame = app.world_mut().remove_resource::<RendererFrame>().unwrap();
    let description = frame.graph.unwrap();
    assert_eq!(description.edges, edges);
    let [failed, blocked, healthy] = description.operators.as_slice() else {
        panic!("expected all three nodes in the graph description");
    };
    assert!(
        matches!(&failed.issue, Some(OperatorIssue::Failed(message)) if message.contains("test operator failed"))
    );
    assert_eq!(blocked.issue, Some(OperatorIssue::Blocked));
    assert_eq!(healthy.issue, None);
    assert!(dropped.load(Ordering::Relaxed));
    assert!(matches!(&frame.values[&output(3)], OutputValue::Text(value) if value == "3.0000"));

    app.update();
    let next = app.world().resource::<RendererFrame>();
    assert!(next.graph.is_none());
    assert!(next.errors.is_empty());
    assert_eq!(next.values.len(), 1);
}

const TEST_MODULE: Module = Module {
    root: RootModule::Std,
    path: &["tests", "renderer"],
};

impl Operator for FailingScalar {
    const MODULE: Module = TEST_MODULE;

    fn display_name(&self) -> &str {
        "Failing scalar"
    }

    fn port_specs(&self) -> PortSpecs {
        ConstantF32(0.0).port_specs()
    }

    fn evaluate(&self, _: &wgpu::Device, _: Vec<Option<Data>>) -> EvaluationResult {
        Err("test operator failed".into())
    }
}

impl Drop for FailingScalar {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn rejected_submission_stops_evaluation_until_graph_replacement() {
    let mut renderer = open_renderer();
    let device = renderer.device();
    let source = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 4,
        usage: wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let target = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 4,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: true,
    });
    let evaluations = Arc::new(AtomicUsize::new(0));
    let mut graph = Graph::default();
    graph.nodes.insert(
        NodeId(1),
        CopyToBuffer {
            source,
            target,
            evaluations: evaluations.clone(),
        },
    );
    renderer.set_graph(graph);

    for _ in 0..2 {
        assert!(matches!(
            renderer.render_graph(),
            Err(GraphError::Submission(_))
        ));
    }
    assert_eq!(evaluations.load(Ordering::Relaxed), 1);
    renderer.set_graph(Graph::default());
    assert!(renderer.render_graph().is_ok());
}

struct CopyToBuffer {
    source: wgpu::Buffer,
    target: wgpu::Buffer,
    evaluations: Arc<AtomicUsize>,
}

impl Operator for CopyToBuffer {
    const MODULE: Module = TEST_MODULE;

    fn display_name(&self) -> &str {
        "Copy to buffer"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![],
            outputs: vec![],
        }
    }

    fn evaluate(&self, device: &wgpu::Device, _: Vec<Option<Data>>) -> EvaluationResult {
        self.evaluations.fetch_add(1, Ordering::Relaxed);
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.source, 0, &self.target, 0, 4);
        Ok((vec![], vec![encoder.finish()]))
    }
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn renders_wired_graph_and_reads_back_the_selected_output() {
    let mut renderer = open_renderer::<RendererOperator>();
    let mut graph = Graph::default();
    graph.nodes.insert(
        NodeId(1),
        SolidColor::new(renderer.device(), SIZE, [255, 0, 0, 255]).into(),
    );
    graph.nodes.insert(
        NodeId(2),
        CopyTexture2D::new(renderer.device(), SIZE).into(),
    );
    graph
        .nodes
        .insert(NodeId(3), ConstantString("unconnected".into()).into());
    connect(&mut graph, 1, 2, 0);
    renderer.set_graph(graph);
    assert_texture_pixels(&mut renderer, 2, [255, 0, 0, 255]);
    let frame = renderer
        .render_graph()
        .expect("evaluate every graph component");
    assert_eq!(frame.outputs.len(), 3);
    assert!(matches!(frame.outputs[&output(1)], Data::GpuTexture2D(_)));
    assert!(matches!(frame.outputs[&output(2)], Data::GpuTexture2D(_)));
    assert!(
        matches!(&frame.outputs[&output(3)], Data::CpuString(value) if value.0 == "unconnected")
    );

    let mut graph = Graph::default();
    graph.nodes.insert(
        NodeId(2),
        CopyTexture2D::new(renderer.device(), SIZE).into(),
    );
    renderer.set_graph(graph);
    let required = InputPort {
        node: NodeId(2),
        index: 0,
    };
    assert!(
        matches!(renderer.render_frame(output(2)), Err(GraphError::MissingInput(port)) if port == required)
    );
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn optional_outputs_reach_optional_inputs_and_reject_required_connections() {
    let mut renderer = open_renderer();
    for value in [None, Some(3.0)] {
        let mut graph = Graph::default();
        graph.nodes.insert(
            NodeId(1),
            RendererOperator::custom(ScalarOutput(OutputRequirement::Optional, value)),
        );
        graph.nodes.insert(NodeId(2), ConstantF32(2.0).into());
        graph.nodes.insert(NodeId(3), ScaleF32(5.0).into());
        connect(&mut graph, 2, 3, 0);
        connect(&mut graph, 1, 3, 1);
        renderer.set_graph(graph);

        let frame = renderer.render_graph().unwrap();
        assert!(frame.errors.is_empty());
        assert_eq!(frame.outputs.contains_key(&output(1)), value.is_some());
        let Data::CpuF32(scaled) = &frame.outputs[&output(3)] else {
            panic!("expected a CPU scalar");
        };
        assert_eq!(scaled.0, 2.0 * value.unwrap_or(5.0));
        assert_eq!(
            renderer.render_frame(output(1)).unwrap().data.map(|data| {
                let Data::CpuF32(scalar) = data else {
                    panic!("expected a CPU scalar");
                };
                scalar.0
            }),
            value,
        );

        let mut graph = Graph::default();
        graph.nodes.insert(
            NodeId(1),
            RendererOperator::custom(ScalarOutput(OutputRequirement::Optional, value)),
        );
        graph.nodes.insert(NodeId(2), ScaleF32(5.0).into());
        connect(&mut graph, 1, 2, 0);
        let edge = &graph.edges[0];
        let expected = GraphError::OptionalOutputToRequiredInput {
            source_port: edge.source,
            destination: edge.destination,
        };
        renderer.set_graph(graph);
        assert!(matches!(renderer.render_graph(), Err(error) if error == expected));
    }
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn rejects_missing_required_output() {
    let mut renderer = open_renderer();
    let mut graph = Graph::default();
    graph.nodes.insert(
        NodeId(1),
        RendererOperator::custom(ScalarOutput(OutputRequirement::Required, None)),
    );
    renderer.set_graph(graph);
    assert!(matches!(
        renderer.render_frame(output(1)),
        Err(GraphError::MissingOutput(port)) if port == output(1)
    ));
}

struct ScalarOutput(OutputRequirement, Option<f32>);

impl Operator for ScalarOutput {
    const MODULE: Module = TEST_MODULE;

    fn display_name(&self) -> &str {
        "Scalar output"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![],
            outputs: vec![(DataSpec::Cpu(CpuDataSpec::F32(CpuF32DataSpec)), self.0)],
        }
    }

    fn evaluate(&self, _: &wgpu::Device, _: Vec<Option<Data>>) -> EvaluationResult {
        Ok((
            vec![self.1.map(|value| Data::CpuF32(CpuF32Data(value)))],
            vec![],
        ))
    }
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn evaluates_operator_examples_across_cpu_and_gpu() {
    let mut renderer = open_renderer::<RendererOperator>();
    let device = renderer.device();
    let mut graph = Graph::default();
    graph.nodes.insert(NodeId(1), ConstantF32(1.25).into());
    graph.nodes.insert(NodeId(2), ConstantF32(0.75).into());
    graph.nodes.insert(NodeId(3), AddF32.into());
    graph.nodes.insert(NodeId(4), ScaleF32(0.25).into());
    graph
        .nodes
        .insert(NodeId(5), GrayscaleTexture::new(device, SIZE).into());
    graph.nodes.insert(NodeId(6), UploadF32::new(device).into());
    graph.nodes.insert(NodeId(7), UploadF32::new(device).into());
    graph.nodes.insert(NodeId(8), AddGpuF32::new(device).into());
    graph.nodes.insert(NodeId(9), ScaleF32(10.0).into());
    graph
        .nodes
        .insert(NodeId(10), ConstantString("虹".into()).into());
    graph
        .nodes
        .insert(NodeId(11), ConstantString(" plane".into()).into());
    graph.nodes.insert(
        NodeId(12),
        ConcatStrings::new("虹".len(), " plane".len()).into(),
    );
    graph
        .nodes
        .insert(NodeId(13), ConcatStrings::new(1, " plane".len()).into());
    graph.nodes.insert(NodeId(14), MinMaxF32.into());

    connect(&mut graph, 1, 3, 0);
    connect(&mut graph, 2, 3, 1);
    connect(&mut graph, 3, 4, 0);
    connect(&mut graph, 4, 5, 0);
    connect(&mut graph, 3, 6, 0);
    connect(&mut graph, 4, 7, 0);
    connect(&mut graph, 6, 8, 0);
    connect(&mut graph, 7, 8, 1);
    connect(&mut graph, 3, 9, 0);
    connect(&mut graph, 1, 14, 0);
    connect(&mut graph, 2, 14, 1);
    graph.edges.push(Edge {
        source: OutputPort {
            node: NodeId(14),
            index: 1,
        },
        destination: InputPort {
            node: NodeId(9),
            index: 1,
        },
    });
    connect(&mut graph, 10, 12, 0);
    connect(&mut graph, 11, 12, 1);
    connect(&mut graph, 10, 13, 0);
    connect(&mut graph, 11, 13, 1);
    renderer.set_graph(graph);

    assert_texture_pixels(&mut renderer, 5, [128, 128, 128, 255]);
    let Some(Data::GpuF32(value)) = renderer.render_frame(output(8)).unwrap().data else {
        panic!("expected a GPU scalar");
    };
    let readback = readback_buffer(&renderer, 4);
    let mut encoder = renderer
        .device()
        .create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(&value.0, 0, &readback, 0, 4);
    renderer.queue().submit([encoder.finish()]);
    assert_eq!(
        f32::from_le_bytes(read_mapped(&renderer, &readback).try_into().unwrap()),
        2.5
    );

    let Some(Data::CpuF32(scaled)) = renderer.render_frame(output(9)).unwrap().data else {
        panic!("expected a CPU scalar");
    };
    assert_eq!(scaled.0, 2.5);
    let Some(Data::CpuF32(minimum)) = renderer.render_frame(output(14)).unwrap().data else {
        panic!("expected the minimum CPU scalar");
    };
    assert_eq!(minimum.0, 0.75);
    let Some(Data::CpuString(joined)) = renderer.render_frame(output(12)).unwrap().data else {
        panic!("expected a CPU string");
    };
    assert_eq!(joined.0, "虹 plane");
    assert!(matches!(
        renderer.render_frame(output(13)),
        Err(GraphError::IncompatiblePorts { .. })
    ));
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn evaluates_independent_branches_concurrently() {
    let mut renderer = open_renderer();
    let rendezvous = Arc::new((Mutex::new(0), Condvar::new()));
    let mut graph = Graph::default();
    graph.nodes.insert(NodeId(1), ConstantF32(2.0).into());
    graph.nodes.insert(
        NodeId(2),
        RendererOperator::custom(ParallelProbe(rendezvous.clone())),
    );
    graph.nodes.insert(
        NodeId(3),
        RendererOperator::custom(ParallelProbe(rendezvous.clone())),
    );
    graph.nodes.insert(NodeId(4), AddF32.into());
    connect(&mut graph, 1, 2, 0);
    connect(&mut graph, 1, 3, 0);
    connect(&mut graph, 2, 4, 0);
    connect(&mut graph, 3, 4, 1);
    renderer.set_graph(graph);

    for _ in 0..2 {
        *rendezvous.0.lock().unwrap() = 0;
        let frame = renderer.render_frame(output(4)).unwrap();
        assert!(matches!(frame.data, Some(Data::CpuF32(CpuF32Data(4.0)))));
    }
}

struct ParallelProbe(Arc<(Mutex<usize>, Condvar)>);

impl Operator for ParallelProbe {
    const MODULE: Module = TEST_MODULE;

    fn display_name(&self) -> &str {
        "Parallel probe"
    }

    fn port_specs(&self) -> PortSpecs {
        let scalar = DataSpec::Cpu(CpuDataSpec::F32(CpuF32DataSpec));
        PortSpecs {
            inputs: vec![(scalar, InputRequirement::Required)],
            outputs: vec![(scalar, OutputRequirement::Required)],
        }
    }

    fn evaluate(&self, _: &wgpu::Device, mut inputs: Vec<Option<Data>>) -> EvaluationResult {
        let (started, ready) = &*self.0;
        let mut count = started.lock().unwrap();
        *count += 1;
        ready.notify_all();
        let (count, _) = ready
            .wait_timeout_while(count, Duration::from_secs(5), |count| *count < 2)
            .unwrap();
        assert_eq!(
            *count, 2,
            "both independent operators must enter evaluate together"
        );
        Ok((
            vec![Some(
                inputs.pop().flatten().expect("upstream scalar evaluated"),
            )],
            Vec::new(),
        ))
    }
}

fn open_renderer<O: Operator + 'static>() -> Renderer<O> {
    ComputeTaskPool::get_or_init(|| TaskPoolBuilder::new().num_threads(2).build());
    futures::executor::block_on(Renderer::new()).expect("open headless device")
}

fn connect(graph: &mut Graph<impl Operator>, source: u64, destination: u64, input: usize) {
    graph.edges.push(Edge {
        source: output(source),
        destination: InputPort {
            node: NodeId(destination),
            index: input,
        },
    });
}

fn output(node: u64) -> OutputPort {
    OutputPort {
        node: NodeId(node),
        index: 0,
    }
}

fn assert_texture_pixels(
    renderer: &mut Renderer<impl Operator + 'static>,
    node: u64,
    expected: [u8; 4],
) {
    let Some(Data::GpuTexture2D(value)) = renderer.render_frame(output(node)).unwrap().data else {
        panic!("expected a texture");
    };
    assert_submitted_texture_pixels(renderer, &value.resource, expected);
}

fn assert_submitted_texture_pixels(
    renderer: &Renderer<impl Operator + 'static>,
    texture: &wgpu::Texture,
    expected: [u8; 4],
) {
    let [width, height] = SIZE;
    let stride = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = readback_buffer(renderer, u64::from(stride * height));
    let mut encoder = renderer
        .device()
        .create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride),
                rows_per_image: None,
            },
        },
        texture.size(),
    );
    renderer.queue().submit([encoder.finish()]);
    let bytes = read_mapped(renderer, &buffer);
    for row in bytes.chunks_exact(stride as usize) {
        for pixel in row[..(width * 4) as usize].chunks_exact(4) {
            assert_eq!(pixel, expected);
        }
    }
}

fn readback_buffer(renderer: &Renderer<impl Operator + 'static>, size: u64) -> wgpu::Buffer {
    renderer.device().create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn read_mapped(renderer: &Renderer<impl Operator + 'static>, buffer: &wgpu::Buffer) -> Vec<u8> {
    let (send, receive) = std::sync::mpsc::channel();
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            send.send(result).unwrap()
        });
    renderer
        .device()
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    receive.recv().unwrap().unwrap();
    buffer
        .slice(..)
        .get_mapped_range()
        .expect("read mapped buffer")
        .to_vec()
}
