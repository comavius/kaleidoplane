use wasmtime::component::Resource;
use wasmtime::{Result, ensure};

use crate::{Context, LogicalDevice, webgpu::*};

macro_rules! gpu_resources {
    ($($resource:ident),+ $(,)?) => {$(
        pub struct $resource {
            device: LogicalDevice,
            native: wgpu::$resource,
            label: String,
        }

        impl $resource {
            pub fn new(device: LogicalDevice, native: wgpu::$resource, label: String) -> Self {
                Self { device, native, label }
            }

            pub fn native(&self, device: &LogicalDevice) -> Result<&wgpu::$resource> {
                ensure!(&self.device == device, "GPU resource belongs to another device");
                ensure!(!device.is_destroyed(), "device is destroyed");
                Ok(&self.native)
            }
        }
    )+};
}

gpu_resources!(
    BindGroup,
    BindGroupLayout,
    ComputePipeline,
    PipelineLayout,
    RenderPipeline,
    RenderBundle,
    Sampler
);

macro_rules! resource_labels {
    ($resource:ident) => {
        fn label(&mut self, handle: Resource<$resource>) -> Result<String> {
            Ok(self.table.get(&handle)?.label.clone())
        }

        fn set_label(&mut self, handle: Resource<$resource>, label: String) -> Result<()> {
            self.table.get_mut(&handle)?.label = label;
            Ok(())
        }

        fn drop(&mut self, handle: Resource<$resource>) -> Result<()> {
            self.table.delete(handle)?;
            Ok(())
        }
    };
}

macro_rules! host_resources {
    ($($host:ident => $resource:ident),+ $(,)?) => {$(
        impl $host for Context<'_> {
            resource_labels!($resource);
        }
    )+};
}

host_resources!(
    HostGpuBindGroup => BindGroup,
    HostGpuBindGroupLayout => BindGroupLayout,
    HostGpuPipelineLayout => PipelineLayout,
    HostGpuRenderBundle => RenderBundle,
    HostGpuSampler => Sampler,
);

impl HostGpuComputePipeline for Context<'_> {
    resource_labels!(ComputePipeline);

    fn get_bind_group_layout(
        &mut self,
        handle: Resource<ComputePipeline>,
        index: u32,
    ) -> Result<Resource<BindGroupLayout>> {
        let pipeline = self.table.get(&handle)?;
        let layout = pipeline
            .native(&pipeline.device)?
            .get_bind_group_layout(index);
        Ok(self.table.push(BindGroupLayout::new(
            pipeline.device.clone(),
            layout,
            String::new(),
        ))?)
    }
}

impl HostGpuRenderPipeline for Context<'_> {
    resource_labels!(RenderPipeline);

    fn get_bind_group_layout(
        &mut self,
        handle: Resource<RenderPipeline>,
        index: u32,
    ) -> Result<Resource<BindGroupLayout>> {
        let pipeline = self.table.get(&handle)?;
        let layout = pipeline
            .native(&pipeline.device)?
            .get_bind_group_layout(index);
        Ok(self.table.push(BindGroupLayout::new(
            pipeline.device.clone(),
            layout,
            String::new(),
        ))?)
    }
}

pub struct QuerySet {
    device: LogicalDevice,
    native: wgpu::QuerySet,
    label: String,
    destroyed: bool,
}

impl QuerySet {
    pub fn new(
        device: &wgpu::Device,
        logical: LogicalDevice,
        descriptor: GpuQuerySetDescriptor,
    ) -> Result<Self> {
        ensure!(!logical.is_destroyed(), "device is destroyed");
        let ty = match descriptor.type_ {
            GpuQueryType::Occlusion => wgpu::QueryType::Occlusion,
            GpuQueryType::Timestamp => {
                ensure!(
                    logical.features().contains(wgpu::Features::TIMESTAMP_QUERY),
                    "timestamp queries are not enabled"
                );
                wgpu::QueryType::Timestamp
            }
        };
        let label = descriptor.label.unwrap_or_default();
        let native = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some(&label),
            ty,
            count: descriptor.count,
        });
        Ok(Self {
            device: logical,
            native,
            label,
            destroyed: false,
        })
    }

    pub fn native(&self, device: &LogicalDevice) -> Result<&wgpu::QuerySet> {
        ensure!(
            &self.device == device,
            "query set belongs to another device"
        );
        ensure!(
            !device.is_destroyed() && !self.destroyed,
            "query set is destroyed"
        );
        Ok(&self.native)
    }
}

impl HostGpuQuerySet for Context<'_> {
    resource_labels!(QuerySet);

    fn destroy(&mut self, handle: Resource<QuerySet>) -> Result<()> {
        self.table.get_mut(&handle)?.destroyed = true;
        Ok(())
    }

    fn type_(&mut self, handle: Resource<QuerySet>) -> Result<GpuQueryType> {
        Ok(match self.table.get(&handle)?.native.ty() {
            wgpu::QueryType::Occlusion => GpuQueryType::Occlusion,
            wgpu::QueryType::Timestamp => GpuQueryType::Timestamp,
            _ => {
                return Err(wasmtime::format_err!(
                    "query type is unavailable in WASI WebGPU"
                ));
            }
        })
    }

    fn count(&mut self, handle: Resource<QuerySet>) -> Result<u32> {
        Ok(self.table.get(&handle)?.native.count())
    }
}
