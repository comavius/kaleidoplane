use std::collections::{HashMap, HashSet, VecDeque};

use iced::widget::{button, column, container, row, shader, text, tooltip};
use iced::{Element, Fill, Point, Theme};
use iced_nodegraph::{
    Ids, NodeGraph, NodeStyle, PinDirection, PinRef, PinSide, edge, node, node_pin,
};
use kaleido_core::{
    data_spec::{CpuDataSpec, DataSpec, GpuDataSpec},
    graph::{Edge, NodeId, OutputPort},
    renderer::{GraphDescription, OperatorDescription, OperatorIssue, OutputValue as Value},
};

use super::{
    Message, State, detail::DetailedView, viewer::Viewer, window_renderer::WindowRenderer,
};

pub(super) const GRAPH_ID: &str = "kaleido-render-graph";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum NodeKey {
    Operator(NodeId),
    Data(OutputPort),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Pin {
    In(usize),
    Out(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct GraphIds;

impl Ids for GraphIds {
    type NodeId = NodeKey;
    type PinId = Pin;
    type EdgeId = usize;
    type AnchorId = usize;
    type Payload = ();
}

#[derive(Debug)]
pub(super) struct Scene {
    operators: Vec<OperatorDescription>,
    edges: Vec<Edge>,
    positions: HashMap<NodeKey, Point>,
}

impl Scene {
    pub(super) fn position(&self, key: NodeKey) -> Option<Point> {
        self.positions.get(&key).copied()
    }

    pub(super) fn detail(&self, node: NodeId) -> Option<(String, DetailedView)> {
        let operator = self.operators.iter().find(|operator| operator.id == node)?;
        Some((operator.name.clone(), editor(operator)?))
    }

    pub(super) fn from_description(
        GraphDescription { operators, edges }: GraphDescription,
    ) -> Self {
        let positions = positions(&operators, &edges);
        Self {
            operators,
            edges,
            positions,
        }
    }
}

type GraphElement<'a> = Element<'a, Message, Theme, WindowRenderer>;

pub(super) fn view(
    state: &State,
    scene: &Scene,
    values: &HashMap<OutputPort, Value>,
    displayable: &HashSet<OutputPort>,
) -> GraphElement<'static> {
    let mut graph = NodeGraph::<GraphIds, _, _, _>::new()
        .id(GRAPH_ID)
        .on_move(Message::Move)
        .can_connect(|_, _| false);

    let position = |key| {
        state
            .positions
            .get(&key)
            .copied()
            .unwrap_or(scene.positions[&key])
    };
    let mut edge_id = 0;
    for operator in &scene.operators {
        let operator_key = NodeKey::Operator(operator.id);
        let mut title = row![text(operator.name.clone()).size(17).width(Fill)]
            .spacing(6)
            .align_y(iced::Center);
        if let Some(issue) = &operator.issue {
            let reason = match issue {
                OperatorIssue::Failed(message) => message.clone(),
                OperatorIssue::Blocked => "Skipped because an upstream operator failed".to_owned(),
            };
            let warning = text("⚠︎").size(17).style(|theme: &Theme| text::Style {
                color: Some(theme.palette().warning),
            });
            title = title.push(
                tooltip(
                    warning,
                    container(text(reason).size(13)).max_width(360),
                    tooltip::Position::Top,
                )
                .style(container::rounded_box),
            );
        }
        if editor(operator).is_some() {
            title = title
                .push(button(text("Edit").size(12)).on_press(Message::OpenDetail(operator.id)));
        }
        let body = column(
            std::iter::once(title.into())
                .chain(
                    operator
                        .ports
                        .inputs
                        .iter()
                        .enumerate()
                        .map(|(index, &(spec, _))| {
                            pin(
                                PinSide::Left,
                                Pin::In(index),
                                PinDirection::Input,
                                format!("In {}  {}", index + 1, spec_label(spec)),
                            )
                        }),
                )
                .chain(
                    operator
                        .ports
                        .outputs
                        .iter()
                        .enumerate()
                        .map(|(index, &spec)| {
                            pin(
                                PinSide::Right,
                                Pin::Out(index),
                                PinDirection::Output,
                                format!("Out {}  {}", index + 1, spec_label(spec)),
                            )
                        }),
                ),
        )
        .spacing(6)
        .padding(10)
        .width(146);
        graph = graph
            .push_node(node(operator_key, position(operator_key), body).style(NodeStyle::process));
        for (index, &spec) in operator.ports.outputs.iter().enumerate() {
            let port = OutputPort {
                node: operator.id,
                index,
            };
            let data_key = NodeKey::Data(port);
            let body = data_body(
                state,
                port,
                spec,
                values.get(&port),
                operator.issue.is_some(),
                displayable.contains(&port),
            );
            graph =
                graph.push_node(node(data_key, position(data_key), body).style(NodeStyle::output));
            graph = graph.push_edge(edge(
                edge_id,
                PinRef::new(operator_key, Pin::Out(index)),
                PinRef::new(data_key, Pin::In(0)),
            ));
            edge_id += 1;
        }
    }

    for connection in &scene.edges {
        graph = graph.push_edge(edge(
            edge_id,
            PinRef::new(NodeKey::Data(connection.source), Pin::Out(0)),
            PinRef::new(
                NodeKey::Operator(connection.destination.node),
                Pin::In(connection.destination.index),
            ),
        ));
        edge_id += 1;
    }
    graph.into()
}

fn editor(operator: &OperatorDescription) -> Option<DetailedView> {
    if operator.issue.is_some() {
        return None;
    }
    operator.detailed_view::<DetailedView>()
}

fn data_body(
    state: &State,
    port: OutputPort,
    spec: DataSpec,
    value: Option<&Value>,
    unavailable: bool,
    displayable: bool,
) -> GraphElement<'static> {
    let content: GraphElement<'static> = match value {
        Some(Value::Text(value)) => text(value.clone()).size(18).into(),
        Some(Value::Texture { width, height }) => {
            let scale = (126.0 / *width as f32).min(82.0 / *height as f32);
            let preview = shader::Shader::new(Viewer::data(state.shared.clone(), port))
                .width(*width as f32 * scale)
                .height(*height as f32 * scale);
            column![
                container(preview).center_x(Fill),
                text(format!("{width} × {height}")).size(12)
            ]
            .spacing(4)
            .into()
        }
        None if unavailable => text("No output").size(12).into(),
        None => text("Waiting for output").size(12).into(),
    };

    let mut body = column![
        row![
            pin(
                PinSide::Left,
                Pin::In(0),
                PinDirection::Input,
                format!("Data · {}", spec_label(spec))
            ),
            container(pin(
                PinSide::Right,
                Pin::Out(0),
                PinDirection::Output,
                " ".to_owned()
            ))
            .align_right(Fill),
        ],
        content,
    ];
    if displayable {
        body = body.push(button(text("Open window").size(12)).on_press(Message::OpenPreview(port)));
    }
    body.padding(10).spacing(6).width(146).into()
}

fn pin(side: PinSide, pin: Pin, direction: PinDirection, label: String) -> GraphElement<'static> {
    node_pin(side, pin, text(label).size(12))
        .direction(direction)
        .into()
}

fn spec_label(spec: DataSpec) -> &'static str {
    match spec {
        DataSpec::Cpu(CpuDataSpec::F32(_)) => "f32",
        DataSpec::Cpu(CpuDataSpec::Osc(_)) => "OSC",
        DataSpec::Cpu(CpuDataSpec::OscVector(_)) => "Vector<OSC>",
        DataSpec::Cpu(CpuDataSpec::Midi(_)) => "MIDI",
        DataSpec::Cpu(CpuDataSpec::MidiVector(_)) => "Vector<MIDI>",
        DataSpec::Cpu(CpuDataSpec::String(_)) => "String",
        DataSpec::Cpu(CpuDataSpec::Vector(_)) => "Vector",
        DataSpec::Gpu(GpuDataSpec::F32(_)) => "GPU f32",
        DataSpec::Gpu(GpuDataSpec::Buffer(_)) => "Buffer",
        DataSpec::Gpu(GpuDataSpec::Texture2D(_)) => "Texture 2D",
        DataSpec::Gpu(GpuDataSpec::Texture3D(_)) => "Texture 3D",
    }
}

fn positions(operators: &[OperatorDescription], edges: &[Edge]) -> HashMap<NodeKey, Point> {
    let mut ranks: HashMap<_, _> = operators.iter().map(|node| (node.id, 0)).collect();
    let mut incoming = HashMap::<NodeId, usize>::new();
    let mut outgoing = HashMap::<NodeId, Vec<NodeId>>::new();
    for edge in edges {
        outgoing
            .entry(edge.source.node)
            .or_default()
            .push(edge.destination.node);
        *incoming.entry(edge.destination.node).or_default() += 1;
    }
    let mut ready: VecDeque<_> = operators
        .iter()
        .map(|node| node.id)
        .filter(|id| !incoming.contains_key(id))
        .collect();
    while let Some(id) = ready.pop_front() {
        let next_rank = ranks[&id] + 2;
        for destination in outgoing.get(&id).into_iter().flatten() {
            let rank = ranks.get_mut(destination).expect("edge destination");
            *rank = (*rank).max(next_rank);
            let pending = incoming.get_mut(destination).expect("incoming edge");
            *pending -= 1;
            if *pending == 0 {
                ready.push_back(*destination);
            }
        }
    }
    let mut rows = HashMap::<usize, usize>::new();
    let mut place = |column: usize| {
        let row = rows.entry(column).or_default();
        let point = Point::new(column as f32 * 190.0, *row as f32 * 184.0);
        *row += 1;
        point
    };
    let mut positions = HashMap::new();
    for node in operators {
        let rank = ranks[&node.id];
        positions.insert(NodeKey::Operator(node.id), place(rank));
        for index in 0..node.ports.outputs.len() {
            let key = NodeKey::Data(OutputPort {
                node: node.id,
                index,
            });
            positions.insert(key, place(rank + 1));
        }
    }
    positions
}
