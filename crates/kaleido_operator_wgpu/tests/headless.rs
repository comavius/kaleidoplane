use bevy_tasks::{ComputeTaskPool, TaskPoolBuilder};
use kaleido_core::{
    data::Data,
    data_spec::{DataSpec, GpuDataSpec, gpu_buffer::GpuBufferDataSpec},
    graph::{Edge, Graph, InputPort, NodeId, OutputPort},
    operator::{Operator, OutputRequirement},
};
use kaleido_operator_wgpu::{
    WgslCompute, WgslRender, wgsl_compute::Error as WgslComputeError,
    wgsl_render::Error as WgslRenderError,
};
use kaleido_renderer::{Renderer, RendererOperator, operator_examples::CopyTexture2D};

const SIZE: [u32; 2] = [16, 16];
const COMPUTE_OUTPUT: GpuBufferDataSpec = GpuBufferDataSpec {
    len: 4,
    element_size: size_of::<u32>(),
};
const COMPUTE_SHADER: &str = r#"
    @group(0) @binding(0)
    var<storage, read_write> output: array<u32, 4>;

    @compute @workgroup_size(2)
    fn fill(@builtin(global_invocation_id) id: vec3<u32>) {
        output[id.x] = id.x * id.x + 1u;
    }
"#;

#[test]
#[ignore = "requires a wgpu adapter"]
fn dispatches_a_compute_shader_and_reads_the_graph_buffer() {
    let mut renderer = open_renderer();
    let compute =
        WgslCompute::new(renderer.device(), COMPUTE_OUTPUT, [2, 1, 1], COMPUTE_SHADER).unwrap();
    assert_eq!(
        compute.port_specs().outputs,
        [(
            DataSpec::Gpu(GpuDataSpec::Buffer(COMPUTE_OUTPUT)),
            OutputRequirement::Required
        )]
    );
    let mut graph = Graph::default();
    graph.nodes.insert(NodeId(1), compute);
    renderer.set_graph(graph);

    let Some(Data::GpuBuffer(value)) = renderer.render_frame(output(1)).unwrap().data else {
        panic!("expected a GPU buffer");
    };
    assert_eq!(value.len, COMPUTE_OUTPUT.len);
    assert_eq!(value.element_size, COMPUTE_OUTPUT.element_size);
    let size = value.resource.size();
    let staging = readback_buffer(&renderer, size);
    let mut encoder = renderer
        .device()
        .create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(&value.resource, 0, &staging, 0, size);
    renderer.queue().submit([encoder.finish()]);
    let bytes = read_mapped(&renderer, &staging);
    assert_eq!(bytes, [1u32, 2, 5, 10].map(u32::to_le_bytes).concat());
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn rejects_invalid_compute_dispatch_and_output_sizes() {
    let renderer = open_renderer::<RendererOperator>();
    let device = renderer.device();
    let too_many = device.limits().max_compute_workgroups_per_dimension + 1;
    assert!(matches!(
        WgslCompute::new(device, COMPUTE_OUTPUT, [1, too_many, 1], COMPUTE_SHADER),
        Err(WgslComputeError::InvalidWorkgroupCount { .. })
    ));

    let unaligned = GpuBufferDataSpec {
        len: 1,
        element_size: 3,
    };
    assert!(matches!(
        WgslCompute::new(device, unaligned, [1, 1, 1], COMPUTE_SHADER),
        Err(WgslComputeError::InvalidOutputSize { .. })
    ));

    let too_short = GpuBufferDataSpec {
        len: 1,
        ..COMPUTE_OUTPUT
    };
    assert!(matches!(
        WgslCompute::new(device, too_short, [1, 1, 1], COMPUTE_SHADER),
        Err(WgslComputeError::Wgpu(wgpu::Error::Validation { .. }))
    ));
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn renders_a_fragment_shader_to_a_graph_texture() {
    let mut renderer = open_renderer();
    let fragment = r#"
        @fragment
        fn shade(@location(0) uv: vec2<f32>, @builtin(position) pixel: vec4<f32>)
            -> @location(0) vec4<f32> {
            if any(abs(uv * 16.0 - pixel.xy) > vec2<f32>(0.001)) {
                discard;
            }
            return vec4<f32>(0.0, 0.5, 1.0, 1.0);
        }
    "#;
    let mut graph = Graph::default();
    graph.nodes.insert(
        NodeId(1),
        RendererOperator::custom(WgslRender::new(renderer.device(), SIZE, fragment).unwrap()),
    );
    graph.nodes.insert(
        NodeId(2),
        CopyTexture2D::new(renderer.device(), SIZE).into(),
    );
    connect(&mut graph, 1, 2, 0);
    renderer.set_graph(graph);
    assert_texture_pixels(&mut renderer, 2, [0, 128, 255, 255]);
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn reports_wgsl_shader_and_pipeline_validation_errors() {
    let renderer = open_renderer::<RendererOperator>();
    let device = renderer.device();
    for fragment in [
        "@fragment fn broken(",
        "@compute @workgroup_size(1) fn main() {}",
    ] {
        assert!(matches!(
            WgslRender::new(device, SIZE, fragment),
            Err(WgslRenderError::Wgpu(wgpu::Error::Validation { .. }))
        ));
    }

    let fragment = "@fragment fn main() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";
    assert!(matches!(
        WgslRender::new(device, [0, 16], fragment),
        Err(WgslRenderError::InvalidSize { .. })
    ));
    assert!(WgslRender::new(device, SIZE, fragment).is_ok());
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
