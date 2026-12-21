use std::collections::{HashMap, HashSet};

use kaleido_core::{
    graph::{Graph, InputPort, NodeId, OutputPort},
    operator::{InputRequirement, Operator, OutputRequirement, PortSpecs},
};

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum GraphError {
    #[error("missing node {0:?}")]
    MissingNode(NodeId),
    #[error("no such input port: {0:?}")]
    InvalidInput(InputPort),
    #[error("no such output port: {0:?}")]
    InvalidOutput(OutputPort),
    #[error("output is blocked by a failed operator: {0:?}")]
    BlockedOutput(OutputPort),
    #[error("multiple edges connected to {0:?}")]
    MultipleInputs(InputPort),
    #[error("missing required input: {0:?}")]
    MissingInput(InputPort),
    #[error("incompatible port specifications: {source_port:?} to {destination:?}")]
    IncompatiblePorts {
        source_port: OutputPort,
        destination: InputPort,
    },
    #[error("optional output {source_port:?} cannot connect to required input {destination:?}")]
    OptionalOutputToRequiredInput {
        source_port: OutputPort,
        destination: InputPort,
    },
    #[error("graph contains a cycle through {0:?}")]
    Cycle(NodeId),
    #[error("node {node:?} failed: {message}")]
    Evaluation { node: NodeId, message: String },
    #[error("GPU frame submission failed: {0}")]
    Submission(String),
    #[error("node {node:?} produced {actual} outputs, expected {expected}")]
    OutputCount {
        node: NodeId,
        actual: usize,
        expected: usize,
    },
    #[error("missing required output: {0:?}")]
    MissingOutput(OutputPort),
}

pub(crate) struct Plan {
    pub(crate) nodes: Vec<Node>,
}

pub(crate) struct Node {
    pub(crate) id: NodeId,
    pub(crate) inputs: Vec<Option<OutputPort>>,
    pub(crate) outputs: Vec<OutputRequirement>,
}

impl Plan {
    pub(crate) fn build(
        graph: &Graph<impl Operator>,
        blocked: &HashSet<NodeId>,
        output: Option<OutputPort>,
    ) -> Result<Self, GraphError> {
        let mut edges = HashMap::<_, Vec<_>>::new();
        for edge in &graph.edges {
            if blocked.contains(&edge.destination.node) {
                continue;
            }
            if output.is_none() && !graph.nodes.contains_key(&edge.destination.node) {
                return Err(GraphError::MissingNode(edge.destination.node));
            }
            edges.entry(edge.destination.node).or_default().push(edge);
        }

        let mut specs: HashMap<_, PortSpecs> = HashMap::new();
        let roots = match output {
            Some(port) if blocked.contains(&port.node) => {
                return Err(GraphError::BlockedOutput(port));
            }
            Some(port) => vec![port.node],
            None => {
                let mut nodes: Vec<_> = graph
                    .nodes
                    .keys()
                    .copied()
                    .filter(|node| !blocked.contains(node))
                    .collect();
                nodes.sort_by_key(|node| node.0);
                nodes
            }
        };

        let mut reachable = HashSet::new();
        let mut pending = roots.clone();
        while let Some(node) = pending.pop() {
            if reachable.insert(node) {
                let operator = graph
                    .nodes
                    .get(&node)
                    .ok_or(GraphError::MissingNode(node))?;
                specs.insert(node, operator.port_specs());
                if let Some(incoming) = edges.get(&node) {
                    pending.extend(incoming.iter().map(|edge| edge.source.node));
                }
            }
        }
        if let Some(output) = output
            && specs[&output.node].outputs.get(output.index).is_none()
        {
            return Err(GraphError::InvalidOutput(output));
        }

        let mut nodes = Vec::with_capacity(reachable.len());
        let mut complete = HashSet::new();
        let mut visiting = HashSet::new();
        let mut stack: Vec<_> = roots.into_iter().rev().map(|node| (node, None)).collect();
        while let Some((id, inputs)) = stack.pop() {
            if let Some(inputs) = inputs {
                visiting.remove(&id);
                complete.insert(id);
                nodes.push(Node {
                    id,
                    inputs,
                    outputs: specs[&id]
                        .outputs
                        .iter()
                        .map(|&(_, requirement)| requirement)
                        .collect(),
                });
                continue;
            }
            if complete.contains(&id) {
                continue;
            }
            if !visiting.insert(id) {
                return Err(GraphError::Cycle(id));
            }

            let mut sources = vec![None; specs[&id].inputs.len()];
            for edge in edges.get(&id).into_iter().flatten() {
                let input = edge.destination;
                let source = edge.source;
                let slot = sources
                    .get_mut(input.index)
                    .ok_or(GraphError::InvalidInput(input))?;
                if slot.replace(source).is_some() {
                    return Err(GraphError::MultipleInputs(input));
                }
                let &(source_spec, output_requirement) = specs[&source.node]
                    .outputs
                    .get(source.index)
                    .ok_or(GraphError::InvalidOutput(source))?;
                let (input_spec, input_requirement) = specs[&id].inputs[input.index];
                if source_spec != input_spec {
                    return Err(GraphError::IncompatiblePorts {
                        source_port: source,
                        destination: input,
                    });
                }
                if output_requirement == OutputRequirement::Optional
                    && input_requirement == InputRequirement::Required
                {
                    return Err(GraphError::OptionalOutputToRequiredInput {
                        source_port: source,
                        destination: input,
                    });
                }
            }
            for (index, (_, requirement)) in specs[&id].inputs.iter().enumerate() {
                if *requirement == InputRequirement::Required && sources[index].is_none() {
                    return Err(GraphError::MissingInput(InputPort { node: id, index }));
                }
            }

            let dependencies = sources
                .iter()
                .flatten()
                .map(|source| (source.node, None))
                .collect::<Vec<_>>();
            stack.push((id, Some(sources)));
            stack.extend(dependencies.into_iter().rev());
        }
        Ok(Self { nodes })
    }
}
