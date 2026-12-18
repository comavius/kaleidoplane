//! Graph nodes and their directed connections.

use std::collections::HashMap;

use crate::operator::Operator;

/// Identifies a node within a graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub u64);

/// An output port, indexed in the order returned by `Operator::port_specs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OutputPort {
    pub node: NodeId,
    pub index: usize,
}

/// An input port, indexed in the order returned by `Operator::port_specs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InputPort {
    pub node: NodeId,
    pub index: usize,
}

/// A connection carrying a value from an output port to an input port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    pub source: OutputPort,
    pub destination: InputPort,
}

/// A graph of operators connected by directed edges.
#[derive(Default)]
pub struct Graph {
    pub nodes: HashMap<NodeId, Box<dyn Operator>>,
    pub edges: Vec<Edge>,
}
