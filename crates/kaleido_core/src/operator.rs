//! Operators for graph nodes.

use crate::data::Data;
use crate::data_spec::DataSpec;
use crate::data_type::DataType;

/// Input and output port types for an operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorSignature {
    /// Input types and their requirements in port order.
    pub inputs: Vec<(DataType, InputRequirement)>,
    /// CPU or GPU output types and their requirements in port order.
    pub outputs: Vec<(DataType, OutputRequirement)>,
}

/// Whether an input port requires a value for evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputRequirement {
    /// The caller must supply a value.
    Required,
    /// The caller may omit the value.
    Optional,
}

/// Whether an output port always produces a value on successful evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputRequirement {
    /// The operator must produce a value.
    Required,
    /// The operator may omit the value.
    Optional,
}

/// Size-resolved input and output port specifications for an operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortSpecs {
    /// Input specifications and their requirements in port order.
    pub inputs: Vec<(DataSpec, InputRequirement)>,
    /// CPU or GPU output specifications and their requirements in port order.
    pub outputs: Vec<(DataSpec, OutputRequirement)>,
}

/// The port outputs and GPU command buffers produced by one evaluation.
pub type EvaluationResult =
    Result<(Vec<Option<Data>>, Vec<wgpu::CommandBuffer>), Box<dyn std::error::Error + Send + Sync>>;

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

    /// Consumes inputs and returns outputs in port order and command buffers in submission order.
    ///
    /// Callers supply one entry per input port. Required inputs must be `Some`,
    /// and omitted optional inputs are passed as `None`.
    /// Successful evaluations return one entry per output port. Required outputs
    /// must be `Some`, and omitted optional outputs are returned as `None`.
    ///
    /// CPU outputs are ready on return. GPU outputs can depend on the returned commands.
    /// An evaluation without GPU work returns an empty command list.
    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult;
}
