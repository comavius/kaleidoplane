//! Operators for graph nodes.

use crate::data::Data;
use crate::data_spec::DataSpec;
use crate::data_type::DataType;

/// Input and output port types for an operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorSignature {
    /// CPU or GPU input types in port order.
    pub inputs: Vec<DataType>,
    /// CPU or GPU output types in port order.
    pub outputs: Vec<DataType>,
}

/// Size-resolved input and output port specifications for an operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortSpecs {
    /// CPU or GPU input specifications in port order.
    pub inputs: Vec<DataSpec>,
    /// CPU or GPU output specifications in port order.
    pub outputs: Vec<DataSpec>,
}

/// Evaluates a graph node and records any GPU work for the runtime to submit.
pub trait Operator {
    /// Returns the size-resolved specifications for the input and output ports.
    fn port_specs(&self) -> PortSpecs;

    /// Consumes inputs and returns outputs in port order.
    ///
    /// CPU outputs are ready on return. GPU outputs can depend on commands recorded
    /// in the encoder, which the runtime submits after evaluation.
    fn evaluate(&self, encoder: &mut wgpu::CommandEncoder, inputs: Vec<Data>) -> Vec<Data>;
}
