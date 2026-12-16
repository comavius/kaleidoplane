//! Graph metadata and frame exchange between a renderer and its viewer.

use std::{collections::HashMap, sync::Arc};

use crate::{
    graph::{Edge, NodeId, OutputPort},
    operator::PortSpecs,
};

pub mod vulkan;

use vulkan::{AdapterId, SharedImage, SyncToken};

pub type RenderResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub type TextureReleases = HashMap<OutputPort, SyncToken>;

/// Opens a session on the worker thread. An adapter ID requests Vulkan image sharing.
pub type RenderSessionFactory =
    Arc<dyn Fn(Option<AdapterId>) -> RenderResult<Box<dyn RenderSession>> + Send + Sync>;

/// An active preview producer. Construct and use the session on the worker thread.
pub trait RenderSession {
    /// Evaluates a frame and publishes its preview textures.
    ///
    /// # Safety
    /// The first call must receive an empty map. On subsequent calls each fence must
    /// belong to its keyed output's previous shared image and must be signaled after
    /// the viewer's final GPU access. Every published image must be acknowledged once.
    unsafe fn next_frame(&mut self, released: TextureReleases) -> RenderResult<RendererFrame>;
}

/// Display metadata for an operator, independent of its implementation.
#[derive(Debug)]
pub struct OperatorDescription {
    pub id: NodeId,
    pub name: String,
    pub ports: PortSpecs,
}

#[derive(Debug)]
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
    /// Present on the first frame and whenever the backing allocation changes.
    pub image: Option<SharedImage>,
    pub ready: SyncToken,
}

pub struct RendererFrame {
    /// Sent when starting the session or when the graph description changes.
    pub graph: Option<GraphDescription>,
    pub values: HashMap<OutputPort, OutputValue>,
    pub textures: Vec<TextureFrame>,
}
