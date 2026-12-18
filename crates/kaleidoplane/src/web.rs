use kaleido_core::{
    graph::{Graph, NodeId},
    renderer::{RenderResult, RenderSession},
};
use kaleido_operator_web::WebOperator;
use kaleido_renderer::{GraphSession, Renderer};

pub(crate) fn open(
    device: wgpu::Device,
    queue: wgpu::Queue,
    size: [u32; 2],
    initial_url: Option<&str>,
) -> RenderResult<Box<dyn RenderSession>> {
    let web = WebOperator::new(&device, size, initial_url)?;
    let mut graph = Graph::default();
    graph.nodes.insert(NodeId(0), Box::new(web));
    let renderer = Renderer::from_device(device, queue);
    Ok(Box::new(GraphSession::new(renderer, graph)))
}
