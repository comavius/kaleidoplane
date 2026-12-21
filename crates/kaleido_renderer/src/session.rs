use std::{collections::HashMap, sync::mpsc};

use bevy_app::{App, Update};
use bevy_ecs::prelude::*;
use kaleido_core::{
    data::Data,
    graph::{Graph, OutputPort},
    operator::Operator,
};

use crate::{
    GraphDescription, GraphError, OperatorDescription, OperatorIssue, OutputValue, RenderFailure,
    RenderResult, Renderer, RendererFrame, RendererOperator, TextureFrame,
};

/// The renderer app's graph evaluation in its `Update` schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, SystemSet)]
pub struct GraphEvaluation;

/// Evaluates a graph and exposes its values and GPU textures.
pub struct GraphSession<O: Operator = RendererOperator> {
    renderer: Renderer<O>,
    graph: GraphDescription,
    graph_changed: bool,
}

impl<O: Operator + 'static> GraphSession<O> {
    pub fn new(mut renderer: Renderer<O>, graph: Graph<O>) -> Self {
        let description = describe_graph(&graph);
        renderer.set_graph(graph);
        Self {
            renderer,
            graph: description,
            graph_changed: true,
        }
    }

    /// Installs this session and publishes a frame resource on each renderer app update.
    pub fn install(self, app: &mut App) {
        app.insert_non_send(self)
            .add_systems(Update, Self::evaluate.in_set(GraphEvaluation));
    }

    /// Evaluates one frame and submits its GPU work on the renderer queue.
    pub fn next_frame(&mut self) -> RenderResult<RendererFrame> {
        let frame = self.renderer.render_graph()?;
        let mut errors = Vec::with_capacity(frame.errors.len());
        if !frame.errors.is_empty() {
            let mut failed = HashMap::new();
            for error in frame.errors {
                let message = error.to_string();
                if let GraphError::Evaluation { node, .. }
                | GraphError::OutputCount { node, .. }
                | GraphError::MissingOutput(OutputPort { node, .. }) = error
                {
                    failed.insert(node, message.clone());
                }
                errors.push(message);
            }
            for operator in &mut self.graph.operators {
                if let Some(message) = failed.remove(&operator.id) {
                    operator.issue = Some(OperatorIssue::Failed(message));
                } else if operator.issue.is_none() && self.renderer.blocked.contains(&operator.id) {
                    operator.issue = Some(OperatorIssue::Blocked);
                }
            }
            self.graph_changed = true;
        }
        let values = inspect_values(&self.renderer, &frame.outputs)?;
        let textures = frame
            .outputs
            .into_iter()
            .filter_map(|(port, data)| match data {
                Data::GpuTexture2D(texture) => Some(TextureFrame {
                    port,
                    texture: texture.resource,
                }),
                _ => None,
            })
            .collect();
        Ok(RendererFrame {
            graph: std::mem::take(&mut self.graph_changed).then(|| self.graph.clone()),
            errors,
            values,
            textures,
        })
    }

    fn evaluate(mut session: NonSendMut<Self>, mut commands: Commands) {
        match session.next_frame() {
            Ok(frame) => {
                commands.remove_resource::<RenderFailure>();
                commands.insert_resource(frame);
            }
            Err(error) => {
                commands.remove_resource::<RendererFrame>();
                commands.insert_resource(RenderFailure(error));
            }
        }
    }
}

fn inspect_values(
    renderer: &Renderer<impl Operator + 'static>,
    outputs: &HashMap<OutputPort, Data>,
) -> RenderResult<HashMap<OutputPort, OutputValue>> {
    let mut values = HashMap::new();
    let mut downloads = Vec::new();
    let mut encoder = renderer
        .device()
        .create_command_encoder(&Default::default());
    for (&port, output) in outputs {
        let source = match output {
            Data::GpuF32(value) => Some((&value.0, 4, true)),
            Data::GpuBuffer(value) => {
                let bytes = value.resource.size().min(16);
                Some((
                    &value.resource,
                    bytes - bytes % wgpu::COPY_BUFFER_ALIGNMENT,
                    false,
                ))
            }
            _ => None,
        };
        if let Some((source, bytes, scalar)) = source
            && bytes > 0
            && bytes <= source.size()
            && source.usage().contains(wgpu::BufferUsages::COPY_SRC)
        {
            let target = renderer.device().create_buffer(&wgpu::BufferDescriptor {
                label: Some("graph data inspection"),
                size: bytes,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            encoder.copy_buffer_to_buffer(source, 0, &target, 0, bytes);
            downloads.push((port, target, scalar));
        } else {
            values.insert(port, summarize(output));
        }
    }

    if !downloads.is_empty() {
        renderer.queue().submit([encoder.finish()]);
        let pending: Vec<_> = downloads
            .into_iter()
            .map(|(port, buffer, scalar)| {
                let (send, receive) = mpsc::channel();
                buffer
                    .slice(..)
                    .map_async(wgpu::MapMode::Read, move |result| {
                        let _ = send.send(result);
                    });
                (port, buffer, scalar, receive)
            })
            .collect();
        renderer
            .device()
            .poll(wgpu::PollType::wait_indefinitely())?;
        for (port, buffer, scalar, done) in pending {
            done.recv()??;
            let bytes = buffer.slice(..).get_mapped_range()?;
            let text = if scalar {
                let value = f32::from_le_bytes(bytes[..4].try_into()?);
                format!("{value:.4}")
            } else {
                bytes
                    .iter()
                    .map(|byte| format!("{byte:02X}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            values.insert(port, OutputValue::Text(text));
        }
    }
    Ok(values)
}

fn summarize(value: &Data) -> OutputValue {
    match value {
        Data::CpuF32(value) => OutputValue::Text(format!("{:.4}", value.0)),
        Data::CpuMidi(message) => OutputValue::Text(summarize_midi(&message.bytes)),
        Data::CpuMidiVector(value) => {
            summarize_vector(&value.messages, |message| summarize_midi(&message.bytes))
        }
        Data::CpuOsc(message) => OutputValue::Text(format!(
            "{} ({} args)",
            message.address,
            message.arguments.len()
        )),
        Data::CpuOscVector(value) => {
            summarize_vector(&value.messages, |message| message.address.clone())
        }
        Data::CpuString(value) => OutputValue::Text(value.0.clone()),
        Data::Vector(value) => summarize_vector(&value.elements, |element| match element {
            Data::CpuF32(value) => format!("{:.4}", value.0),
            Data::CpuMidi(message) => summarize_midi(&message.bytes),
            Data::CpuOsc(message) => message.address.clone(),
            Data::CpuString(value) => format!("{:?}", value.0),
            _ => "…".to_owned(),
        }),
        Data::GpuF32(_) => OutputValue::Text("GPU value unavailable".into()),
        Data::GpuBuffer(value) => {
            OutputValue::Text(format!("{} × {} B", value.len, value.element_size))
        }
        Data::GpuTexture2D(value) => OutputValue::Texture {
            width: value.width,
            height: value.height,
        },
        Data::GpuTexture3D(value) => OutputValue::Text(format!(
            "{} × {} × {}",
            value.width, value.height, value.depth
        )),
    }
}

fn summarize_midi(bytes: &[u8]) -> String {
    let mut text = format!("{:02X?}", &bytes[..bytes.len().min(16)]);
    if bytes.len() > 16 {
        text.push('…');
    }
    text
}

fn summarize_vector<T>(elements: &[T], summarize_element: impl FnMut(&T) -> String) -> OutputValue {
    let mut parts: Vec<_> = elements.iter().take(4).map(summarize_element).collect();
    if elements.len() > 4 {
        parts.push("…".to_owned());
    }
    OutputValue::Text(format!("[{}]", parts.join(", ")))
}

fn describe_graph(graph: &Graph<impl Operator>) -> GraphDescription {
    let mut operators: Vec<_> = graph
        .nodes
        .iter()
        .map(|(&id, operator)| OperatorDescription {
            id,
            name: operator.display_name().to_owned(),
            ports: operator.port_specs(),
            issue: None,
        })
        .collect();
    operators.sort_by_key(|operator| operator.id.0);
    GraphDescription {
        operators,
        edges: graph.edges.clone(),
    }
}
