use std::sync::{Arc, Mutex};

use crate::{
    GraphEvaluation, GraphSession, Renderer, RendererOperator,
    operator_examples::{
        AddF32, ConstantF32, ConstantString, CopyTexture2D, GrayscaleTexture, UploadF32,
    },
};
use bevy_app::{App, Update};
use bevy_ecs::prelude::*;
use kaleido_core::{
    data::Data,
    graph::{Edge, Graph, InputPort, NodeId, OutputPort},
    operator::{EvaluationResult, Module, Operator, PortSpecs, RootModule},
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
    const MODULE: Module = Module {
        root: RootModule::Std,
        path: &["demo"],
    };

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

type DemoOperator = RendererOperator<AnimatedF32>;

fn demo_graph(
    renderer: &Renderer<DemoOperator>,
    intensity: Arc<Mutex<f32>>,
) -> Graph<DemoOperator> {
    let device = renderer.device();
    let size = [128, 128];
    let operators = [
        (1, DemoOperator::custom(AnimatedF32(intensity))),
        (2, ConstantF32(0.25).into()),
        (3, AddF32.into()),
        (4, GrayscaleTexture::new(device, size).into()),
        (5, CopyTexture2D::new(device, size).into()),
        (6, UploadF32::new(device).into()),
        (7, ConstantString("Kaleido".into()).into()),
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
