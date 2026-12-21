use kaleido_core::{
    data::{Data, cpu_string::CpuStringData},
    data_spec::{CpuDataSpec, DataSpec, cpu_string::CpuStringDataSpec},
    operator::{
        EvaluationResult, InputRequirement, Module, Operator, OutputRequirement, PortSpecs,
        RootModule,
    },
};

/// Produces a UTF-8 string at output 0, with its byte length in the port spec.
pub struct ConstantString(pub String);

const EXAMPLE_MODULE: Module = Module {
    root: RootModule::Std,
    path: &["examples", "string"],
};

impl Operator for ConstantString {
    const MODULE: Module = EXAMPLE_MODULE;

    fn display_name(&self) -> &str {
        "Constant string"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![],
            outputs: vec![(string_spec(self.0.len()), OutputRequirement::Required)],
        }
    }

    fn evaluate(&self, _: &wgpu::Device, _: Vec<Option<Data>>) -> EvaluationResult {
        Ok((
            vec![Some(Data::CpuString(CpuStringData(self.0.clone())))],
            Vec::new(),
        ))
    }
}

/// Concatenates two strings. Lengths count UTF-8 bytes.
pub struct ConcatStrings {
    left_len: usize,
    right_len: usize,
    output_len: usize,
}

impl ConcatStrings {
    pub fn new(left_len: usize, right_len: usize) -> Self {
        let output_len = left_len
            .checked_add(right_len)
            .expect("combined string length");
        Self {
            left_len,
            right_len,
            output_len,
        }
    }
}

impl Operator for ConcatStrings {
    const MODULE: Module = EXAMPLE_MODULE;

    fn display_name(&self) -> &str {
        "Join strings"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![
                (string_spec(self.left_len), InputRequirement::Required),
                (string_spec(self.right_len), InputRequirement::Required),
            ],
            outputs: vec![(string_spec(self.output_len), OutputRequirement::Required)],
        }
    }

    fn evaluate(&self, _: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        let inputs: [Option<Data>; 2] = inputs.try_into().expect("two string input ports");
        let [
            Some(Data::CpuString(CpuStringData(mut left))),
            Some(Data::CpuString(right)),
        ] = inputs
        else {
            panic!("ConcatStrings requires two CPU strings");
        };
        left.push_str(&right.0);
        Ok((vec![Some(Data::CpuString(CpuStringData(left)))], Vec::new()))
    }
}

fn string_spec(len: usize) -> DataSpec {
    DataSpec::Cpu(CpuDataSpec::String(CpuStringDataSpec { len }))
}
