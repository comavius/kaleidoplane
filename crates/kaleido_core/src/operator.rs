//! Operators for graph nodes.

use crate::data::Data;
use crate::data_spec::DataSpec;
use crate::data_type::DataType;

/// Input and output port types for an operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorSignature {
    /// Input types and their requirements in port order.
    pub inputs: Vec<(DataType, InputRequirement)>,
    /// CPU or GPU output types in port order.
    pub outputs: Vec<DataType>,
}

/// Whether an input port requires a value for evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputRequirement {
    /// The caller must supply a value.
    Required,
    /// The caller may omit the value.
    Optional,
}

/// Size-resolved input and output port specifications for an operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortSpecs {
    /// Input specifications and their requirements in port order.
    pub inputs: Vec<(DataSpec, InputRequirement)>,
    /// CPU or GPU output specifications in port order.
    pub outputs: Vec<DataSpec>,
}

/// Evaluates a graph node and records any GPU work for the runtime to submit.
///
/// Operators can be moved between threads and accessed through shared references.
pub trait Operator: Send + Sync {
    /// Returns the operator's human-readable name.
    ///
    /// Callers may query the name every frame, cache it, or skip the query entirely.
    /// Keep this method cheap and free of side effects.
    fn display_name(&self) -> &str;

    /// Returns the size-resolved specifications for the input and output ports.
    fn port_specs(&self) -> PortSpecs;

    /// Consumes inputs and returns outputs in port order.
    ///
    /// Callers supply one entry per input port. Required inputs must be `Some`,
    /// and omitted optional inputs are passed as `None`.
    ///
    /// CPU outputs are ready on return. GPU outputs can depend on commands recorded
    /// in the encoder, which the runtime submits after evaluation.
    fn evaluate(&self, encoder: &mut wgpu::CommandEncoder, inputs: Vec<Option<Data>>) -> Vec<Data>;
}
