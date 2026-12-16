use std::{collections::HashMap, sync::OnceLock};

use bevy_ecs::{prelude::*, schedule::MultiThreadedExecutor};
use kaleido_core::{
    data::Data,
    graph::{Graph, NodeId, OutputPort},
};

use crate::{
    Gpu, GraphError, OperatorGraph,
    plan::{Node, Plan},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, SystemSet)]
struct OperatorSet(NodeId);

pub(crate) fn schedule(plan: &Plan) -> Schedule {
    let mut schedule = Schedule::default();
    schedule.set_executor(MultiThreadedExecutor::new());
    for node in &plan.nodes {
        let id = node.id;
        let evaluate = move |graph: Res<OperatorGraph>, gpu: Res<Gpu>, work: Res<FrameWork>| {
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
    outputs: Vec<Data>,
    commands: wgpu::CommandBuffer,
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

    fn evaluate_node(&self, id: NodeId, graph: &Graph, device: &wgpu::Device) {
        let work = &self.nodes[self.indices[&id]];
        let mut inputs = Vec::with_capacity(work.node.inputs.len());
        for source in &work.node.inputs {
            let input = match source {
                None => None,
                Some(source) => {
                    let upstream = &self.nodes[self.indices[&source.node]];
                    // An absent or failed result means an upstream operator failed. Skip
                    // dependent nodes and report the original error when collecting results.
                    let Some(Ok(recorded)) = upstream.result.get() else {
                        return;
                    };
                    Some(recorded.outputs[source.index].clone())
                }
            };
            inputs.push(input);
        }

        let mut encoder = device.create_command_encoder(&Default::default());
        let outputs = graph.nodes[&id].evaluate(&mut encoder, inputs);
        let result = if outputs.len() == work.node.output_count {
            Ok(RecordedNode {
                outputs,
                commands: encoder.finish(),
            })
        } else {
            Err(GraphError::OutputCount {
                node: id,
                actual: outputs.len(),
                expected: work.node.output_count,
            })
        };
        assert!(
            work.result.set(result).is_ok(),
            "operator evaluated twice in one frame"
        );
    }

    pub(crate) fn finish(
        self,
    ) -> Result<(HashMap<OutputPort, Data>, Vec<wgpu::CommandBuffer>), GraphError> {
        let mut outputs = HashMap::new();
        let mut commands = Vec::with_capacity(self.nodes.len());
        // The plan's topological order also orders GPU execution, regardless of the
        // order in which independent ECS systems finished recording their commands.
        for work in self.nodes {
            let recorded = work
                .result
                .into_inner()
                .expect("scheduled operator did not run")?;
            commands.push(recorded.commands);
            outputs.extend(
                recorded
                    .outputs
                    .into_iter()
                    .enumerate()
                    .map(|(index, data)| {
                        (
                            OutputPort {
                                node: work.node.id,
                                index,
                            },
                            data,
                        )
                    }),
            );
        }
        Ok((outputs, commands))
    }
}
