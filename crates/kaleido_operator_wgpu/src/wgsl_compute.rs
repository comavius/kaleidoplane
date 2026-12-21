//! Dispatches a WGSL compute shader into a storage buffer.

use kaleido_core::{
    data::{Data, gpu_buffer::GpuBufferData},
    data_spec::{DataSpec, GpuDataSpec, gpu_buffer::GpuBufferDataSpec},
    operator::{EvaluationResult, Module, Operator, OutputRequirement, PortSpecs, RootModule},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("output buffer size must be a nonzero multiple of 4 bytes up to {max_bytes} bytes")]
    InvalidOutputSize { max_bytes: u64 },
    #[error("workgroup count {workgroups:?} exceeds the per-axis limit of {max_per_axis}")]
    InvalidWorkgroupCount {
        workgroups: [u32; 3],
        max_per_axis: u32,
    },
    #[error("could not create the WGSL compute pipeline: {0}")]
    Wgpu(#[from] wgpu::Error),
}

/// Runs a WGSL compute shader with no graph inputs and one GPU buffer output.
///
/// The shader must have a single `@compute` entry point. To write results,
/// declare a `var<storage, read_write>` at `@group(0) @binding(0)`.
/// Each evaluation binds a fresh, zero-initialized output buffer. The caller
/// supplies its element count and element size, including any WGSL stride padding.
pub struct WgslCompute {
    output: GpuBufferDataSpec,
    output_size: wgpu::BufferSize,
    workgroups: [u32; 3],
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

impl WgslCompute {
    /// Compiles the shader using the device that will evaluate the graph.
    ///
    /// `workgroups` is the number of workgroups dispatched along each axis.
    /// The shader's `@workgroup_size` sets the number of invocations per workgroup.
    pub fn new(
        device: &wgpu::Device,
        output: GpuBufferDataSpec,
        workgroups: [u32; 3],
        source: &str,
    ) -> Result<Self, Error> {
        let limits = device.limits();
        let max_bytes = limits
            .max_buffer_size
            .min(u64::from(limits.max_storage_buffer_binding_size));
        let output_size = output
            .len
            .checked_mul(output.element_size)
            .and_then(|bytes| wgpu::BufferSize::new(bytes as u64))
            .filter(|size| size.get().is_multiple_of(4) && size.get() <= max_bytes)
            .ok_or(Error::InvalidOutputSize { max_bytes })?;
        let max_per_axis = limits.max_compute_workgroups_per_dimension;
        if workgroups.iter().any(|&axis| axis > max_per_axis) {
            return Err(Error::InvalidWorkgroupCount {
                workgroups,
                max_per_axis,
            });
        }

        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("WGSL compute shader"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        if let Some(error) = futures::executor::block_on(validation.pop()) {
            return Err(error.into());
        }

        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("WGSL compute output"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: Some(output_size),
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("WGSL compute layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("WGSL compute"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: None,
            compilation_options: Default::default(),
            cache: None,
        });
        let errors = [validation.pop(), internal.pop()];
        if let Some(error) = errors.into_iter().find_map(futures::executor::block_on) {
            return Err(error.into());
        }

        Ok(Self {
            output,
            output_size,
            workgroups,
            layout,
            pipeline,
        })
    }
}

impl Operator for WgslCompute {
    const MODULE: Module = Module {
        root: RootModule::Std,
        path: &["wgpu"],
    };

    fn display_name(&self) -> &str {
        "WGSL compute"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![],
            outputs: vec![(
                DataSpec::Gpu(GpuDataSpec::Buffer(self.output)),
                OutputRequirement::Required,
            )],
        }
    }

    fn evaluate(&self, device: &wgpu::Device, _: Vec<Option<Data>>) -> EvaluationResult {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("WGSL compute output"),
            size: self.output_size.get(),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("WGSL compute output"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut pass = encoder.begin_compute_pass(&Default::default());
        let [x, y, z] = self.workgroups;
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.dispatch_workgroups(x, y, z);
        drop(pass);

        let output = Data::GpuBuffer(GpuBufferData {
            resource: buffer,
            len: self.output.len,
            element_size: self.output.element_size,
        });
        Ok((vec![Some(output)], vec![encoder.finish()]))
    }
}
