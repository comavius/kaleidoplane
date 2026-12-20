//! Graph metadata and frame exchange using the public wgpu API.

use std::collections::HashMap;

use bevy_ecs::prelude::Resource;
use kaleido_core::{
    graph::{Edge, NodeId, OutputPort},
    operator::PortSpecs,
};

pub type RenderResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// A fatal graph evaluation error published in the renderer world.
#[derive(Resource)]
pub struct RenderFailure(pub Box<dyn std::error::Error + Send + Sync>);

/// Display metadata for an operator, independent of its implementation.
#[derive(Debug, Clone)]
pub struct OperatorDescription {
    pub id: NodeId,
    pub name: String,
    pub ports: PortSpecs,
    pub issue: Option<OperatorIssue>,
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
    /// A texture on the device used to evaluate the graph.
    pub texture: wgpu::Texture,
}

/// The latest completed graph evaluation published in the renderer world.
///
/// The GPU commands that produce these textures have been submitted on the renderer's
/// queue. A graph may reuse the textures in its next evaluation.
#[derive(Resource)]
pub struct RendererFrame {
    /// Sent when starting the session or when the graph description changes.
    pub graph: Option<GraphDescription>,
    /// Node errors reported alongside the successful outputs of this frame.
    pub errors: Vec<String>,
    pub values: HashMap<OutputPort, OutputValue>,
    pub textures: Vec<TextureFrame>,
}
