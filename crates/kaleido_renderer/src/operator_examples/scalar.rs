use kaleido_core::{
    data::{Data, cpu_f32::CpuF32Data},
    data_spec::{CpuDataSpec, DataSpec, cpu_f32::CpuF32DataSpec},
    operator::{
        EvaluationResult, InputRequirement, Module, Operator, OutputRequirement, PortSpecs,
        RootModule,
    },
};

pub(super) const CPU_F32: DataSpec = DataSpec::Cpu(CpuDataSpec::F32(CpuF32DataSpec));

/// Produces a constant CPU scalar at output 0.
pub struct ConstantF32(pub f32);

const EXAMPLE_MODULE: Module = Module {
    root: RootModule::Std,
    path: &["examples", "scalar"],
};

impl Operator for ConstantF32 {
    const MODULE: Module = EXAMPLE_MODULE;

    fn display_name(&self) -> &str {
        "Constant f32"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![],
            outputs: vec![(CPU_F32, OutputRequirement::Required)],
        }
    }

    fn evaluate(&self, _: &wgpu::Device, _: Vec<Option<Data>>) -> EvaluationResult {
        Ok((vec![Some(Data::CpuF32(CpuF32Data(self.0)))], Vec::new()))
    }
}

/// Adds two required CPU scalars, left at input 0 and right at input 1.
pub struct AddF32;

impl Operator for AddF32 {
    const MODULE: Module = EXAMPLE_MODULE;

    fn display_name(&self) -> &str {
        "Add f32"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![(CPU_F32, InputRequirement::Required); 2],
            outputs: vec![(CPU_F32, OutputRequirement::Required)],
        }
    }

    fn evaluate(&self, _: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        let [Some(Data::CpuF32(left)), Some(Data::CpuF32(right))] = inputs.as_slice() else {
            panic!("AddF32 requires two CPU scalars");
        };
        Ok((
            vec![Some(Data::CpuF32(CpuF32Data(left.0 + right.0)))],
            Vec::new(),
        ))
    }
}

/// Returns the minimum at output 0 and the maximum at output 1.
pub struct MinMaxF32;

impl Operator for MinMaxF32 {
    const MODULE: Module = EXAMPLE_MODULE;

    fn display_name(&self) -> &str {
        "Min/max f32"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![(CPU_F32, InputRequirement::Required); 2],
            outputs: vec![(CPU_F32, OutputRequirement::Required); 2],
        }
    }

    fn evaluate(&self, _: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        let [Some(Data::CpuF32(left)), Some(Data::CpuF32(right))] = inputs.as_slice() else {
            panic!("MinMaxF32 requires two CPU scalars");
        };
        Ok((
            vec![
                Some(Data::CpuF32(CpuF32Data(left.0.min(right.0)))),
                Some(Data::CpuF32(CpuF32Data(left.0.max(right.0)))),
            ],
            Vec::new(),
        ))
    }
}

/// Multiplies input 0 by input 1, or by the stored factor when input 1 is omitted.
pub struct ScaleF32(pub f32);

impl Operator for ScaleF32 {
    const MODULE: Module = EXAMPLE_MODULE;

    fn display_name(&self) -> &str {
        "Scale f32"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![
                (CPU_F32, InputRequirement::Required),
                (CPU_F32, InputRequirement::Optional),
            ],
            outputs: vec![(CPU_F32, OutputRequirement::Required)],
        }
    }

    fn evaluate(&self, _: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        let [Some(Data::CpuF32(value)), factor] = inputs.as_slice() else {
            panic!("ScaleF32 requires a CPU scalar and an optional factor");
        };
        let factor = match factor {
            Some(Data::CpuF32(factor)) => factor.0,
            None => self.0,
            Some(_) => panic!("ScaleF32 requires a CPU scalar factor"),
        };
        Ok((
            vec![Some(Data::CpuF32(CpuF32Data(value.0 * factor)))],
            Vec::new(),
        ))
    }
}
