//! Operators for graph nodes.

use std::{any::Any, fmt, sync::Arc};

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

/// The port outputs and GPU command buffers produced by one evaluation.
pub type EvaluationResult =
    Result<(Vec<Data>, Vec<wgpu::CommandBuffer>), Box<dyn std::error::Error + Send + Sync>>;

/// An operator's editor factory, transported across threads without a UI dependency.
#[derive(Clone)]
pub struct DetailedView(Arc<dyn Any + Send + Sync>);

impl DetailedView {
    pub fn new<T: Any + Send + Sync>(view: T) -> Self {
        Self(Arc::new(view))
    }

    pub fn get<T: Any + Clone + Send + Sync>(&self) -> Option<T> {
        self.0.downcast_ref::<T>().cloned()
    }
}

impl fmt::Debug for DetailedView {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DetailedView")
            .finish_non_exhaustive()
    }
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

    /// Returns an optional editor factory for the graph viewer.
    fn detailed_view_factory(&self) -> Option<DetailedView> {
        None
    }

    /// Consumes inputs and returns outputs in port order and command buffers in submission order.
    ///
    /// Callers supply one entry per input port. Required inputs must be `Some`,
    /// and omitted optional inputs are passed as `None`.
    ///
    /// CPU outputs are ready on return. GPU outputs can depend on the returned commands.
    /// The renderer submits successful evaluations' commands in graph dependency order.
    /// An error removes this operator from the renderer's graph. An evaluation that needs
    /// no GPU work returns an empty command list.
    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult;
}
