//! Headless evaluation of Kaleido operator graphs on an independent GPU device.

use std::collections::HashMap;

mod execution;
pub mod operator_examples;
mod plan;
mod session;
pub use operator_examples::SolidColor;
pub use session::GraphSession;

use bevy_ecs::prelude::*;
use kaleido_core::{
    data::Data,
    graph::{Graph, NodeId, OutputPort},
};

use execution::FrameWork;
pub use plan::GraphError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not select a GPU adapter: {0}")]
    Adapter(#[from] wgpu::RequestAdapterError),
    #[error("could not open a GPU device: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
    #[error(transparent)]
    Graph(#[from] GraphError),
}

#[derive(Resource)]
struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

#[derive(Default, Resource)]
struct OperatorGraph(Graph);

/// One evaluated graph output and the associated GPU submission.
pub struct Frame {
    pub data: Data,
    pub submission: wgpu::SubmissionIndex,
}

/// A single evaluation of the whole graph, including every intermediate output.
pub struct GraphFrame {
    pub outputs: HashMap<OutputPort, Data>,
    pub submission: wgpu::SubmissionIndex,
}

/// Owns the GPU device and ECS schedule. A caller controls when a frame is evaluated.
pub struct Renderer {
    world: World,
    schedule: Option<(Option<NodeId>, Schedule)>,
}

impl Renderer {
    pub async fn new() -> Result<Self, Error> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle().with_env());
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor::default())
            .await?;
        Ok(Self::from_device(device, queue))
    }

    /// Creates a renderer using the given device and the queue returned with it.
    pub fn from_device(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let mut world = World::new();
        world.insert_resource(Gpu { device, queue });
        world.init_resource::<OperatorGraph>();
        Self {
            world,
            schedule: None,
        }
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.world.resource::<Gpu>().device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.world.resource::<Gpu>().queue
    }

    pub fn set_graph(&mut self, graph: Graph) {
        self.world.insert_resource(OperatorGraph(graph));
        self.schedule = None;
    }

    pub fn render_frame(&mut self, output: OutputPort) -> Result<Frame, GraphError> {
        let mut frame = self.render(Some(output))?;
        Ok(Frame {
            data: frame
                .outputs
                .remove(&output)
                .expect("selected output evaluated"),
            submission: frame.submission,
        })
    }

    pub fn render_graph(&mut self) -> Result<GraphFrame, GraphError> {
        self.render(None)
    }

    fn render(&mut self, output: Option<OutputPort>) -> Result<GraphFrame, GraphError> {
        // Operators may report updated port specs even when the graph's wiring is unchanged.
        let plan = plan::Plan::build(&self.world.resource::<OperatorGraph>().0, output)?;
        let root = output.map(|port| port.node);
        if self
            .schedule
            .as_ref()
            .is_none_or(|(cached, _)| *cached != root)
        {
            self.schedule = Some((root, execution::schedule(&plan)));
        }
        let (_, schedule) = self.schedule.as_mut().expect("execution schedule");
        self.world.insert_resource(FrameWork::new(plan));
        schedule.run(&mut self.world);
        let work = self
            .world
            .remove_resource::<FrameWork>()
            .expect("frame work");
        let (outputs, commands) = work.finish()?;
        Ok(GraphFrame {
            outputs,
            submission: self.queue().submit(commands),
        })
    }
}
