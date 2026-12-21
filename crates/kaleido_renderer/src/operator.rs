use enum_dispatch::enum_dispatch;
use kaleido_core::{
    data::Data,
    operator::{EvaluationResult, Module, Operator, PortSpecs, RootModule},
};

use crate::operator_examples::{
    AddF32, AddGpuF32, ConcatStrings, ConstantF32, ConstantString, CopyTexture2D, GrayscaleTexture,
    MinMaxF32, ScaleF32, SolidColor, UploadF32,
};

const RENDERER_MODULE: Module = Module {
    root: RootModule::Std,
    path: &["renderer"],
};

// enum_dispatch delegates methods. The associated constant belongs to each Operator impl.
#[enum_dispatch]
trait Dispatch {
    fn module(&self) -> Module;
    fn display_name(&self) -> &str;
    fn port_specs(&self) -> PortSpecs;
    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult;
}

/// The renderer's built-in operators, with an optional statically typed extension.
#[enum_dispatch(Dispatch)]
pub enum RendererOperator<O: Operator = NoExtension> {
    AddF32,
    AddGpuF32,
    ConcatStrings,
    ConstantF32,
    ConstantString,
    CopyTexture2D,
    GrayscaleTexture,
    MinMaxF32,
    ScaleF32,
    SolidColor,
    UploadF32,
    Custom(CustomOperator<O>),
}

trait BuiltinOperator: Operator {}

macro_rules! builtin_operators {
    ($($operator:ident),+ $(,)?) => { $(impl BuiltinOperator for $operator {})+ };
}

builtin_operators!(
    AddF32,
    AddGpuF32,
    ConcatStrings,
    ConstantF32,
    ConstantString,
    CopyTexture2D,
    GrayscaleTexture,
    MinMaxF32,
    ScaleF32,
    SolidColor,
    UploadF32,
);

impl<T: BuiltinOperator> Dispatch for T {
    fn module(&self) -> Module {
        Operator::module(self)
    }

    fn display_name(&self) -> &str {
        Operator::display_name(self)
    }

    fn port_specs(&self) -> PortSpecs {
        Operator::port_specs(self)
    }

    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        Operator::evaluate(self, device, inputs)
    }
}

impl<O: Operator> RendererOperator<O> {
    /// Adds a caller-defined operator to the enum.
    pub fn custom(operator: O) -> Self {
        Self::Custom(CustomOperator(operator))
    }
}

impl<O: Operator> Operator for RendererOperator<O> {
    const MODULE: Module = RENDERER_MODULE;

    fn module(&self) -> Module {
        Dispatch::module(self)
    }

    fn display_name(&self) -> &str {
        Dispatch::display_name(self)
    }

    fn port_specs(&self) -> PortSpecs {
        Dispatch::port_specs(self)
    }

    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        Dispatch::evaluate(self, device, inputs)
    }
}

/// The payload of a caller-defined operator variant.
pub struct CustomOperator<O>(pub O);

impl<O: Operator> Dispatch for CustomOperator<O> {
    fn module(&self) -> Module {
        self.0.module()
    }

    fn display_name(&self) -> &str {
        self.0.display_name()
    }

    fn port_specs(&self) -> PortSpecs {
        self.0.port_specs()
    }

    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        self.0.evaluate(device, inputs)
    }
}

/// The uninhabited extension type for graphs that use the built-in variants only.
pub enum NoExtension {}

impl Operator for NoExtension {
    const MODULE: Module = RENDERER_MODULE;

    fn display_name(&self) -> &str {
        match *self {}
    }

    fn port_specs(&self) -> PortSpecs {
        match *self {}
    }

    fn evaluate(&self, _device: &wgpu::Device, _inputs: Vec<Option<Data>>) -> EvaluationResult {
        match *self {}
    }
}
