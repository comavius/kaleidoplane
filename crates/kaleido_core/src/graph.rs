//! Graph nodes and their directed connections.

use std::collections::HashMap;

use crate::operator::Operator;

/// Identifies a node within a graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub u64);

/// A graph of operators connected by directed edges.
#[derive(Default)]
pub struct Graph {
    /// Operators indexed by node ID.
    pub nodes: HashMap<NodeId, Box<dyn Operator>>,
    /// Directed edges stored as `(source, destination)` node IDs.
    pub edges: Vec<(NodeId, NodeId)>,
}
