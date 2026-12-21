//! Headless evaluation of Kaleido operator graphs on an independent GPU device.

use std::collections::{HashMap, HashSet};

mod demo;
mod execution;
mod frame;
mod operator;
pub mod operator_examples;
mod plan;
mod session;
pub use demo::demo_app;
pub use frame::{
    GraphDescription, OperatorDescription, OperatorIssue, OutputValue, RenderFailure, RenderResult,
    RendererFrame, TextureFrame,
};
pub use operator::{CustomOperator, NoExtension, RendererOperator};
pub use operator_examples::SolidColor;
pub use session::{GraphEvaluation, GraphSession};

use bevy_ecs::prelude::*;
use kaleido_core::{
    data::Data,
    graph::{Graph, NodeId, OutputPort},
    operator::Operator,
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

#[derive(Resource)]
struct OperatorGraph<O: Operator>(Graph<O>);

/// One evaluated graph output and the associated GPU submission.
pub struct Frame {
    /// The output value, or `None` when an optional output is omitted.
    pub data: Option<Data>,
    pub submission: wgpu::SubmissionIndex,
}

/// The successful outputs and node errors from a graph evaluation.
pub struct GraphFrame {
    /// Output ports that produced a value.
    pub outputs: HashMap<OutputPort, Data>,
    pub submission: wgpu::SubmissionIndex,
    /// Evaluation errors for operators removed during this frame.
    pub errors: Vec<GraphError>,
}

/// Owns the GPU device and ECS schedule. A caller controls when a frame is evaluated.
pub struct Renderer<O: Operator = RendererOperator> {
    world: World,
    schedule: Option<(Option<NodeId>, Schedule)>,
    blocked: HashSet<NodeId>,
    submission_error: Option<GraphError>,
    operators: std::marker::PhantomData<O>,
}

impl<O: Operator + 'static> Renderer<O> {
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
        world.insert_resource(OperatorGraph(Graph::<O>::default()));
        Self {
            world,
            schedule: None,
            blocked: HashSet::new(),
            submission_error: None,
            operators: std::marker::PhantomData,
        }
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.world.resource::<Gpu>().device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.world.resource::<Gpu>().queue
    }

    pub fn set_graph(&mut self, graph: Graph<O>) {
        self.world.insert_resource(OperatorGraph(graph));
        self.schedule = None;
        self.blocked.clear();
        self.submission_error = None;
    }

    pub(crate) fn graph(&self) -> &Graph<O> {
        &self.world.resource::<OperatorGraph<O>>().0
    }

    pub fn render_frame(&mut self, output: OutputPort) -> Result<Frame, GraphError> {
        let mut frame = self.render(Some(output))?;
        let data = frame.outputs.remove(&output);
        if data.is_none()
            && let Some(error) = frame.errors.into_iter().next()
        {
            return Err(error);
        }
        Ok(Frame {
            data,
            submission: frame.submission,
        })
    }

    /// Submits the successful part of the graph and returns any node errors with its outputs.
    ///
    /// A batch submission error stops evaluation until the graph is replaced.
    pub fn render_graph(&mut self) -> Result<GraphFrame, GraphError> {
        self.render(None)
    }

    fn render(&mut self, output: Option<OutputPort>) -> Result<GraphFrame, GraphError> {
        if let Some(error) = &self.submission_error {
            return Err(error.clone());
        }
        // Operators may report updated port specs even when the graph's wiring is unchanged.
        let plan = plan::Plan::build(self.graph(), &self.blocked, output)?;
        let root = output.map(|port| port.node);
        if self
            .schedule
            .as_ref()
            .is_none_or(|(cached, _)| *cached != root)
        {
            self.schedule = Some((root, execution::schedule::<O>(&plan)));
        }
        let (_, schedule) = self.schedule.as_mut().expect("execution schedule");
        self.world.insert_resource(FrameWork::new(plan));
        schedule.run(&mut self.world);
        let work = self
            .world
            .remove_resource::<FrameWork>()
            .expect("frame work");
        let recorded = work.finish();
        if !recorded.failures.is_empty() {
            self.remove_failed_operators(recorded.failures.iter().map(|(id, _)| *id));
        }
        let submission = self.submit(recorded.commands).inspect_err(|error| {
            // A rejected batch does not identify the operator that caused it. Stop until
            // graph replacement drops state that might depend on the rejected commands.
            self.submission_error = Some(error.clone());
        })?;
        Ok(GraphFrame {
            outputs: recorded.outputs,
            submission,
            errors: recorded
                .failures
                .into_iter()
                .map(|(_, error)| error)
                .collect(),
        })
    }

    fn remove_failed_operators(&mut self, failed: impl Iterator<Item = NodeId>) {
        let mut graph = self.world.resource_mut::<OperatorGraph<O>>();
        let graph = &mut graph.0;
        let failed: HashSet<_> = failed.collect();
        let mut dependents = HashMap::<_, Vec<_>>::new();
        for edge in &graph.edges {
            dependents
                .entry(edge.source.node)
                .or_default()
                .push(edge.destination.node);
        }

        let mut pending = Vec::new();
        for &node in &failed {
            graph.nodes.remove(&node);
            pending.push(node);
        }
        while let Some(node) = pending.pop() {
            if self.blocked.insert(node) {
                pending.extend(dependents.remove(&node).into_iter().flatten());
            }
        }
        graph.edges.retain(|edge| {
            !failed.contains(&edge.source.node) && !failed.contains(&edge.destination.node)
        });
        self.schedule = None;
    }

    fn submit(
        &self,
        commands: Vec<wgpu::CommandBuffer>,
    ) -> Result<wgpu::SubmissionIndex, GraphError> {
        let device = self.device();
        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let out_of_memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let submission = self.queue().submit(commands);
        let errors = [validation.pop(), out_of_memory.pop(), internal.pop()];
        if let Some(error) = errors
            .map(futures::executor::block_on)
            .into_iter()
            .flatten()
            .next()
        {
            return Err(GraphError::Submission(error.to_string()));
        }
        Ok(submission)
    }
}
