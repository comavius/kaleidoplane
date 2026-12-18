//! Graph metadata and frame exchange between a renderer and its viewer.

use std::{any::Any, collections::HashMap, sync::Arc};

use crate::{
    graph::{Edge, NodeId, OutputPort},
    operator::{DetailedView, PortSpecs},
};

pub type RenderResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Opens a session on the worker thread using the supplied device and its queue.
pub type RenderSessionFactory =
    Arc<dyn Fn(wgpu::Device, wgpu::Queue) -> RenderResult<Box<dyn RenderSession>> + Send + Sync>;

/// An active renderer session. Construct and use it on the worker thread.
pub trait RenderSession {
    /// Evaluates one frame and submits all writes to its textures on the supplied queue
    /// before returning. The caller can enqueue copies on that queue before requesting
    /// another frame, and must keep the texture handles alive through copy submission.
    /// The session may reuse the same textures on the next call.
    /// Node failures can be reported in the returned frame alongside successful outputs.
    fn next_frame(&mut self) -> RenderResult<RendererFrame>;
}

/// Display metadata for an operator, independent of its implementation.
#[derive(Debug, Clone)]
pub struct OperatorDescription {
    pub id: NodeId,
    pub name: String,
    pub ports: PortSpecs,
    pub issue: Option<OperatorIssue>,
    pub detailed_view: Option<DetailedView>,
}

impl OperatorDescription {
    pub fn detailed_view<T: Any + Clone + Send + Sync>(&self) -> Option<T> {
        self.detailed_view.as_ref()?.get()
    }
}

/// Why a node in the graph view stopped producing output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperatorIssue {
    Failed(String),
    Blocked,
}

#[derive(Debug, Clone)]
pub struct GraphDescription {
    pub operators: Vec<OperatorDescription>,
    pub edges: Vec<Edge>,
}

#[derive(Debug)]
pub enum OutputValue {
    Text(String),
    Texture { width: usize, height: usize },
}

pub struct TextureFrame {
    pub port: OutputPort,
    /// A texture on the device supplied to the session factory.
    pub texture: wgpu::Texture,
}

pub struct RendererFrame {
    /// Sent when starting the session or when the graph description changes.
    pub graph: Option<GraphDescription>,
    /// Node errors reported alongside the successful outputs of this frame.
    pub errors: Vec<String>,
    pub values: HashMap<OutputPort, OutputValue>,
    pub textures: Vec<TextureFrame>,
}
