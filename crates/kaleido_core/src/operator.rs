//! Eager and lazy operators for graph nodes.

use crate::data::{CpuData, Data, GpuData};
use crate::data_spec::{CpuDataSpec, DataSpec, GpuDataSpec};
use crate::data_type::{CpuDataType, DataType, GpuDataType};

/// Input and output port types for an eager operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EagerOperatorSignature {
    /// CPU input types in port order.
    pub inputs: Vec<CpuDataType>,
    /// CPU or GPU output types in port order.
    pub outputs: Vec<DataType>,
}

/// Input and output port types for a lazy operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LazyOperatorSignature {
    /// CPU or GPU input types in port order.
    pub inputs: Vec<DataType>,
    /// GPU output types in port order.
    pub outputs: Vec<GpuDataType>,
}

/// Size-resolved input and output port specifications for an eager operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EagerPortSpecs {
    /// CPU input specifications in port order.
    pub inputs: Vec<CpuDataSpec>,
    /// CPU or GPU output specifications in port order.
    pub outputs: Vec<DataSpec>,
}

/// Size-resolved input and output port specifications for a lazy operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LazyPortSpecs {
    /// CPU or GPU input specifications in port order.
    pub inputs: Vec<DataSpec>,
    /// GPU output specifications in port order.
    pub outputs: Vec<GpuDataSpec>,
}

/// An operator that evaluates CPU inputs immediately.
pub trait EagerOperator {
    /// Evaluation context supplied by the runtime.
    type Context: ?Sized;

    /// Returns the size-resolved specifications for the input and output ports.
    fn port_specs(&self) -> EagerPortSpecs;

    /// Consumes CPU inputs in port order and returns CPU or GPU outputs in port order.
    fn evaluate(&self, context: &mut Self::Context, inputs: Vec<CpuData>) -> Vec<Data>;
}

/// An operator that executes on demand to produce GPU outputs.
pub trait LazyOperator {
    /// Execution context supplied by the runtime.
    type Context: ?Sized;

    /// Returns the size-resolved specifications for the input and output ports.
    fn port_specs(&self) -> LazyPortSpecs;

    /// Consumes CPU or GPU inputs in port order and returns GPU outputs in port order.
    fn execute(&self, context: &mut Self::Context, inputs: Vec<Data>) -> Vec<GpuData>;
}
