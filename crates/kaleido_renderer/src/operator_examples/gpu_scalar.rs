use kaleido_core::{
    data::{Data, gpu_f32::GpuF32Data},
    data_spec::{DataSpec, GpuDataSpec, gpu_f32::GpuF32DataSpec},
    operator::{
        EvaluationResult, InputRequirement, Module, Operator, OutputRequirement, PortSpecs,
        RootModule,
    },
};
use wgpu::util::DeviceExt;

use super::scalar::CPU_F32;

const GPU_F32: DataSpec = DataSpec::Gpu(GpuDataSpec::F32(GpuF32DataSpec));
const SCALAR_BYTES: u64 = size_of::<f32>() as u64;

/// Encodes a transfer from CPU scalar input 0 to a GPU storage buffer.
pub struct UploadF32(wgpu::Device);

impl UploadF32 {
    pub fn new(device: &wgpu::Device) -> Self {
        Self(device.clone())
    }
}

const EXAMPLE_MODULE: Module = Module {
    root: RootModule::Std,
    path: &["examples", "gpu_scalar"],
};

impl Operator for UploadF32 {
    const MODULE: Module = EXAMPLE_MODULE;

    fn display_name(&self) -> &str {
        "Upload f32"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![(CPU_F32, InputRequirement::Required)],
            outputs: vec![(GPU_F32, OutputRequirement::Required)],
        }
    }

    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        let mut encoder = device.create_command_encoder(&Default::default());
        let [Some(Data::CpuF32(value))] = inputs.as_slice() else {
            panic!("UploadF32 requires one CPU scalar");
        };
        let source = self
            .0
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("operator scalar upload"),
                contents: &value.0.to_le_bytes(),
                usage: wgpu::BufferUsages::COPY_SRC,
            });
        let output = storage_scalar(&self.0);
        encoder.copy_buffer_to_buffer(&source, 0, &output, 0, SCALAR_BYTES);
        Ok((
            vec![Some(Data::GpuF32(GpuF32Data(output)))],
            vec![encoder.finish()],
        ))
    }
}

/// Adds two GPU scalars with one compute invocation.
///
/// The input buffers must have `STORAGE` usage. `UploadF32` produces compatible inputs.
pub struct AddGpuF32 {
    device: wgpu::Device,
    pipeline: wgpu::ComputePipeline,
}

impl AddGpuF32 {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("add_f32.wgsl"));
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("add GPU scalars"),
            layout: None,
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self {
            device: device.clone(),
            pipeline,
        }
    }
}

impl Operator for AddGpuF32 {
    const MODULE: Module = EXAMPLE_MODULE;

    fn display_name(&self) -> &str {
        "Add GPU f32"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![(GPU_F32, InputRequirement::Required); 2],
            outputs: vec![(GPU_F32, OutputRequirement::Required)],
        }
    }

    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        let mut encoder = device.create_command_encoder(&Default::default());
        let [Some(Data::GpuF32(left)), Some(Data::GpuF32(right))] = inputs.as_slice() else {
            panic!("AddGpuF32 requires two GPU scalars");
        };
        let output = storage_scalar(&self.device);
        let bindings = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("GPU scalar bindings"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: left.0.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: right.0.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: output.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.dispatch_workgroups(1, 1, 1);
        drop(pass);
        Ok((
            vec![Some(Data::GpuF32(GpuF32Data(output)))],
            vec![encoder.finish()],
        ))
    }
}

fn storage_scalar(device: &wgpu::Device) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("operator GPU scalar"),
        size: SCALAR_BYTES,
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}
