use std::{collections::HashMap, sync::OnceLock};

use bevy_ecs::{prelude::*, schedule::MultiThreadedExecutor};
use kaleido_core::{
    data::Data,
    graph::{Graph, NodeId, OutputPort},
    operator::{Operator, OutputRequirement},
};

use crate::{
    Gpu, GraphError, OperatorGraph,
    plan::{Node, Plan},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, SystemSet)]
struct OperatorSet(NodeId);

pub(crate) fn schedule<O: Operator + 'static>(plan: &Plan) -> Schedule {
    let mut schedule = Schedule::default();
    schedule.set_executor(MultiThreadedExecutor::new());
    for node in &plan.nodes {
        let id = node.id;
        let evaluate = move |graph: Res<OperatorGraph<O>>, gpu: Res<Gpu>, work: Res<FrameWork>| {
            work.evaluate_node(id, &graph.0, &gpu.device);
        };
        let mut system = evaluate.in_set(OperatorSet(id));
        for source in node.inputs.iter().flatten() {
            system = system.after(OperatorSet(source.node));
        }
        schedule.add_systems(system);
    }
    schedule
}

#[derive(Resource)]
pub(crate) struct FrameWork {
    nodes: Vec<NodeWork>,
    indices: HashMap<NodeId, usize>,
}

struct NodeWork {
    node: Node,
    result: OnceLock<Result<RecordedNode, GraphError>>,
}

struct RecordedNode {
    outputs: Vec<Option<Data>>,
    commands: Vec<wgpu::CommandBuffer>,
}

pub(crate) struct RecordedFrame {
    pub(crate) outputs: HashMap<OutputPort, Data>,
    pub(crate) commands: Vec<wgpu::CommandBuffer>,
    pub(crate) failures: Vec<(NodeId, GraphError)>,
}

impl FrameWork {
    pub(crate) fn new(plan: Plan) -> Self {
        let indices = plan
            .nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (node.id, index))
            .collect();
        let nodes = plan
            .nodes
            .into_iter()
            .map(|node| NodeWork {
                node,
                result: OnceLock::new(),
            })
            .collect();
        Self { nodes, indices }
    }

    fn evaluate_node(&self, id: NodeId, graph: &Graph<impl Operator>, device: &wgpu::Device) {
        let work = &self.nodes[self.indices[&id]];
        let mut inputs = Vec::with_capacity(work.node.inputs.len());
        for source in &work.node.inputs {
            let input = match source {
                None => None,
                Some(source) => {
                    let upstream = &self.nodes[self.indices[&source.node]];
                    // Skip this node when an upstream evaluation failed or was skipped.
                    let Some(Ok(recorded)) = upstream.result.get() else {
                        return;
                    };
                    recorded.outputs[source.index].clone()
                }
            };
            inputs.push(input);
        }

        let result = match graph.nodes[&id].evaluate(device, inputs) {
            Ok((outputs, _)) if outputs.len() != work.node.outputs.len() => {
                Err(GraphError::OutputCount {
                    node: id,
                    actual: outputs.len(),
                    expected: work.node.outputs.len(),
                })
            }
            Ok((outputs, commands)) => {
                let missing =
                    outputs
                        .iter()
                        .zip(&work.node.outputs)
                        .position(|(data, &requirement)| {
                            data.is_none() && requirement == OutputRequirement::Required
                        });
                match missing {
                    Some(index) => Err(GraphError::MissingOutput(OutputPort { node: id, index })),
                    None => Ok(RecordedNode { outputs, commands }),
                }
            }
            Err(error) => Err(GraphError::Evaluation {
                node: id,
                message: error.to_string(),
            }),
        };
        assert!(
            work.result.set(result).is_ok(),
            "operator evaluated twice in one frame"
        );
    }

    pub(crate) fn finish(self) -> RecordedFrame {
        let mut outputs = HashMap::new();
        let mut commands = Vec::with_capacity(self.nodes.len());
        let mut failures = Vec::new();
        // The plan's topological order also orders GPU execution, regardless of the
        // order in which independent ECS systems finished recording their commands.
        for work in self.nodes {
            match work.result.into_inner() {
                Some(Ok(recorded)) => {
                    commands.extend(recorded.commands);
                    outputs.extend(recorded.outputs.into_iter().enumerate().filter_map(
                        |(index, data)| {
                            Some((
                                OutputPort {
                                    node: work.node.id,
                                    index,
                                },
                                data?,
                            ))
                        },
                    ));
                }
                Some(Err(error)) => failures.push((work.node.id, error)),
                None => {}
            }
        }
        RecordedFrame {
            outputs,
            commands,
            failures,
        }
    }
}
