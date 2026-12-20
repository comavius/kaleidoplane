use std::sync::{Arc, Mutex};

use crate::{
    GraphEvaluation, GraphSession, Renderer,
    operator_examples::{
        AddF32, ConstantF32, ConstantString, CopyTexture2D, GrayscaleTexture, UploadF32,
    },
};
use bevy_app::{App, Update};
use bevy_ecs::prelude::*;
use kaleido_core::{
    data::Data,
    graph::{Edge, Graph, InputPort, NodeId, OutputPort},
    operator::{EvaluationResult, Operator, PortSpecs},
};

/// Creates a renderer app for the fixed demo graph on the supplied GPU device and queue.
pub fn demo_app(device: wgpu::Device, queue: wgpu::Queue) -> App {
    let renderer = Renderer::from_device(device, queue);
    let intensity = Arc::new(Mutex::new(0.0));
    let graph = demo_graph(&renderer, intensity.clone());
    let mut app = App::new();
    GraphSession::new(renderer, graph).install(&mut app);
    app.insert_resource(DemoAnimation {
        intensity,
        frame: 0,
    })
    .add_systems(Update, animate.before(GraphEvaluation));
    app
}

#[derive(Resource)]
struct DemoAnimation {
    intensity: Arc<Mutex<f32>>,
    frame: usize,
}

fn animate(mut animation: ResMut<DemoAnimation>) {
    let intensities = [0.0, 0.25, 0.5];
    *animation.intensity.lock().expect("animated f32 intensity") = intensities[animation.frame];
    animation.frame = (animation.frame + 1) % intensities.len();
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
