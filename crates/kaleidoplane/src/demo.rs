use std::sync::{Arc, Mutex};

use kaleido_core::{
    data::Data,
    graph::{Edge, Graph, InputPort, NodeId, OutputPort},
    operator::{EvaluationResult, Operator, PortSpecs},
    renderer::{RenderResult, RenderSession, RendererFrame},
};
use kaleido_renderer::{
    GraphSession, Renderer,
    operator_examples::{
        AddF32, ConstantF32, ConstantString, CopyTexture2D, GrayscaleTexture, UploadF32,
    },
};

pub fn open(device: wgpu::Device, queue: wgpu::Queue) -> RenderResult<Box<dyn RenderSession>> {
    let renderer = Renderer::from_device(device, queue);
    let intensity = Arc::new(Mutex::new(0.0));
    let graph = demo_graph(&renderer, intensity.clone());
    Ok(Box::new(Demo {
        session: GraphSession::new(renderer, graph),
        intensity,
        frame: 0,
    }))
}

struct Demo {
    session: GraphSession,
    intensity: Arc<Mutex<f32>>,
    frame: usize,
}

impl RenderSession for Demo {
    fn next_frame(&mut self) -> RenderResult<RendererFrame> {
        let intensities = [0.0, 0.25, 0.5];
        *self.intensity.lock().expect("animated f32 intensity") = intensities[self.frame];
        let frame = self.session.next_frame()?;
        self.frame = (self.frame + 1) % intensities.len();
        Ok(frame)
    }
}

struct AnimatedF32(Arc<Mutex<f32>>);

impl Operator for AnimatedF32 {
    fn display_name(&self) -> &str {
        "Animated f32"
    }

    fn port_specs(&self) -> PortSpecs {
        ConstantF32(0.0).port_specs()
    }

    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        let intensity = *self.0.lock().expect("animated f32 intensity");
        ConstantF32(intensity).evaluate(device, inputs)
    }
}

fn demo_graph(renderer: &Renderer, intensity: Arc<Mutex<f32>>) -> Graph {
    let device = renderer.device();
    let size = [128, 128];
    let operators: [(u64, Box<dyn Operator>); 7] = [
        (1, Box::new(AnimatedF32(intensity))),
        (2, Box::new(ConstantF32(0.25))),
        (3, Box::new(AddF32)),
        (4, Box::new(GrayscaleTexture::new(device, size))),
        (5, Box::new(CopyTexture2D::new(device, size))),
        (6, Box::new(UploadF32::new(device))),
        (7, Box::new(ConstantString("Kaleido".into()))),
    ];
    let mut graph = Graph::default();
    graph
        .nodes
        .extend(operators.map(|(id, operator)| (NodeId(id), operator)));
    graph
        .edges
        .extend([(1, 3, 0), (2, 3, 1), (3, 4, 0), (4, 5, 0), (3, 6, 0)].map(
            |(source, destination, input)| Edge {
                source: OutputPort {
                    node: NodeId(source),
                    index: 0,
                },
                destination: InputPort {
                    node: NodeId(destination),
                    index: input,
                },
            },
        ));
    graph
}
