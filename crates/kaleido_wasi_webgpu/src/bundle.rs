use std::ops::Range;
use wasmtime::component::Resource;
use wasmtime::{Result, ensure, format_err};

use crate::{
    BindGroup, Buffer, Context, LogicalDevice, RenderBundle, RenderPipeline,
    encoder::{binding_error, buffer_range, checked_slice, counted_range, index_format},
    texture_format,
    webgpu::*,
};

enum Draw {
    BindGroup(u32, Option<wgpu::BindGroup>, Vec<u32>),
    Immediates(u32, Vec<u8>),
    Pipeline(wgpu::RenderPipeline),
    Index(wgpu::Buffer, Range<u64>, wgpu::IndexFormat),
    Vertex(u32, Option<(wgpu::Buffer, Range<u64>)>),
    Direct(Range<u32>, Range<u32>),
    Indexed(Range<u32>, i32, Range<u32>),
    Indirect(wgpu::Buffer, u64, bool),
}

pub struct BundleEncoder {
    device: LogicalDevice,
    formats: Vec<Option<wgpu::TextureFormat>>,
    depth: Option<wgpu::RenderBundleDepthStencil>,
    sample_count: u32,
    label: String,
    commands: Option<Vec<Draw>>,
    debug_depth: usize,
}

impl BundleEncoder {
    pub fn new(device: LogicalDevice, desc: GpuRenderBundleEncoderDescriptor) -> Result<Self> {
        ensure!(!device.is_destroyed(), "device is destroyed");
        ensure!(
            desc.color_formats.len() <= device.limits().max_color_attachments as usize,
            "too many color attachments"
        );
        Ok(Self {
            device,
            formats: desc
                .color_formats
                .into_iter()
                .map(|f| f.map(texture_format::to_native))
                .collect(),
            depth: desc
                .depth_stencil_format
                .map(|format| wgpu::RenderBundleDepthStencil {
                    format: texture_format::to_native(format),
                    depth_read_only: desc.depth_read_only.unwrap_or_default(),
                    stencil_read_only: desc.stencil_read_only.unwrap_or_default(),
                }),
            sample_count: desc.sample_count.unwrap_or(1),
            label: desc.label.unwrap_or_default(),
            commands: Some(Vec::new()),
            debug_depth: 0,
        })
    }

    fn record(&mut self, command: Draw) -> Result<()> {
        ensure!(!self.device.is_destroyed(), "device is destroyed");
        self.commands
            .as_mut()
            .ok_or_else(|| format_err!("render bundle is finished"))?
            .push(command);
        Ok(())
    }
}

impl HostGpuRenderBundleEncoder for Context<'_> {
    fn finish(
        &mut self,
        handle: Resource<BundleEncoder>,
        desc: Option<GpuRenderBundleDescriptor>,
    ) -> Result<Resource<RenderBundle>> {
        let bundle = self.table.get_mut(&handle)?;
        ensure!(
            bundle.debug_depth == 0,
            "render bundle has open debug groups"
        );
        let commands = bundle
            .commands
            .take()
            .ok_or_else(|| format_err!("render bundle is finished"))?;
        let mut encoder =
            self.device
                .create_render_bundle_encoder(&wgpu::RenderBundleEncoderDescriptor {
                    label: Some(&bundle.label),
                    color_formats: &bundle.formats,
                    depth_stencil: bundle.depth,
                    sample_count: bundle.sample_count,
                    multiview: None,
                });
        for command in &commands {
            match command {
                Draw::BindGroup(index, group, offsets) => {
                    encoder.set_bind_group(*index, group.as_ref(), offsets)
                }
                Draw::Immediates(offset, data) => encoder.set_immediates(*offset, data),
                Draw::Pipeline(pipeline) => encoder.set_pipeline(pipeline),
                Draw::Index(buffer, range, format) => {
                    encoder.set_index_buffer(buffer.slice(range.clone()), *format)
                }
                Draw::Vertex(slot, binding) => encoder
                    .set_vertex_buffer(*slot, binding.as_ref().map(|(b, r)| b.slice(r.clone()))),
                Draw::Direct(vertices, instances) => {
                    encoder.draw(vertices.clone(), instances.clone())
                }
                Draw::Indexed(indices, vertex, instances) => {
                    encoder.draw_indexed(indices.clone(), *vertex, instances.clone())
                }
                Draw::Indirect(buffer, offset, false) => encoder.draw_indirect(buffer, *offset),
                Draw::Indirect(buffer, offset, true) => {
                    encoder.draw_indexed_indirect(buffer, *offset)
                }
            }
        }
        let label = desc.and_then(|d| d.label).unwrap_or_default();
        let native = encoder.finish(&wgpu::RenderBundleDescriptor {
            label: Some(&label),
        });
        let logical = bundle.device.clone();
        Ok(self.table.push(RenderBundle::new(logical, native, label))?)
    }

    fn label(&mut self, handle: Resource<BundleEncoder>) -> Result<String> {
        Ok(self.table.get(&handle)?.label.clone())
    }
    fn set_label(&mut self, handle: Resource<BundleEncoder>, label: String) -> Result<()> {
        self.table.get_mut(&handle)?.label = label;
        Ok(())
    }
    fn push_debug_group(&mut self, handle: Resource<BundleEncoder>, _label: String) -> Result<()> {
        let bundle = self.table.get_mut(&handle)?;
        ensure!(bundle.commands.is_some(), "render bundle is finished");
        bundle.debug_depth += 1;
        Ok(())
    }
    fn pop_debug_group(&mut self, handle: Resource<BundleEncoder>) -> Result<()> {
        let bundle = self.table.get_mut(&handle)?;
        ensure!(
            bundle.commands.is_some() && bundle.debug_depth > 0,
            "render bundle has no open debug group"
        );
        bundle.debug_depth -= 1;
        Ok(())
    }
    fn insert_debug_marker(
        &mut self,
        handle: Resource<BundleEncoder>,
        _label: String,
    ) -> Result<()> {
        ensure!(
            self.table.get(&handle)?.commands.is_some(),
            "render bundle is finished"
        );
        Ok(())
    }

    fn set_bind_group(
        &mut self,
        handle: Resource<BundleEncoder>,
        index: u32,
        group: Option<Resource<BindGroup>>,
        offsets: Option<Vec<u32>>,
        start: Option<u64>,
        length: Option<u32>,
    ) -> Result<std::result::Result<(), SetBindGroupError>> {
        let Some(offsets) = checked_slice(
            offsets.as_deref().unwrap_or(&[]),
            start,
            length.map(u64::from),
        ) else {
            return Ok(Err(binding_error()));
        };
        let device = &self.table.get(&handle)?.device;
        let group = group
            .map(|g| self.table.get(&g)?.native(device).cloned())
            .transpose()?;
        self.table
            .get_mut(&handle)?
            .record(Draw::BindGroup(index, group, offsets.to_vec()))?;
        Ok(Ok(()))
    }

    fn set_immediates(
        &mut self,
        handle: Resource<BundleEncoder>,
        offset: u32,
        data: Vec<u8>,
        start: Option<u64>,
        size: Option<u64>,
    ) -> Result<()> {
        let bytes = checked_slice(&data, start, size)
            .ok_or_else(|| format_err!("invalid immediate data range"))?;
        let bundle = self.table.get_mut(&handle)?;
        ensure!(
            u64::from(offset) + bytes.len() as u64
                <= u64::from(bundle.device.limits().max_immediate_size),
            "immediate data exceeds logical GPU device limit"
        );
        bundle.record(Draw::Immediates(offset, bytes.to_vec()))
    }

    fn set_pipeline(
        &mut self,
        handle: Resource<BundleEncoder>,
        pipeline: Resource<RenderPipeline>,
    ) -> Result<()> {
        let device = &self.table.get(&handle)?.device;
        let pipeline = self.table.get(&pipeline)?.native(device)?.clone();
        self.table
            .get_mut(&handle)?
            .record(Draw::Pipeline(pipeline))
    }

    fn set_index_buffer(
        &mut self,
        handle: Resource<BundleEncoder>,
        buffer: Resource<Buffer>,
        format: GpuIndexFormat,
        offset: Option<u64>,
        size: Option<u64>,
    ) -> Result<()> {
        let device = &self.table.get(&handle)?.device;
        let buffer = self.table.get(&buffer)?.native(device)?.clone();
        let range = buffer_range(&buffer, offset, size)?;
        self.table
            .get_mut(&handle)?
            .record(Draw::Index(buffer, range, index_format(format)))
    }

    fn set_vertex_buffer(
        &mut self,
        handle: Resource<BundleEncoder>,
        slot: u32,
        buffer: Option<Resource<Buffer>>,
        offset: Option<u64>,
        size: Option<u64>,
    ) -> Result<()> {
        let device = &self.table.get(&handle)?.device;
        let buffer = buffer
            .map(|b| -> Result<_> {
                let buffer = self.table.get(&b)?.native(device)?;
                Ok((buffer.clone(), buffer_range(buffer, offset, size)?))
            })
            .transpose()?;
        self.table
            .get_mut(&handle)?
            .record(Draw::Vertex(slot, buffer))
    }

    fn draw(
        &mut self,
        handle: Resource<BundleEncoder>,
        vertices: u32,
        instances: Option<u32>,
        first_vertex: Option<u32>,
        first_instance: Option<u32>,
    ) -> Result<()> {
        self.table.get_mut(&handle)?.record(Draw::Direct(
            counted_range(first_vertex.unwrap_or_default(), vertices)?,
            counted_range(first_instance.unwrap_or_default(), instances.unwrap_or(1))?,
        ))
    }

    fn draw_indexed(
        &mut self,
        handle: Resource<BundleEncoder>,
        indices: u32,
        instances: Option<u32>,
        first_index: Option<u32>,
        base_vertex: Option<i32>,
        first_instance: Option<u32>,
    ) -> Result<()> {
        self.table.get_mut(&handle)?.record(Draw::Indexed(
            counted_range(first_index.unwrap_or_default(), indices)?,
            base_vertex.unwrap_or_default(),
            counted_range(first_instance.unwrap_or_default(), instances.unwrap_or(1))?,
        ))
    }

    fn draw_indirect(
        &mut self,
        handle: Resource<BundleEncoder>,
        buffer: Resource<Buffer>,
        offset: u64,
    ) -> Result<()> {
        record_indirect(self, handle, buffer, offset, false)
    }

    fn draw_indexed_indirect(
        &mut self,
        handle: Resource<BundleEncoder>,
        buffer: Resource<Buffer>,
        offset: u64,
    ) -> Result<()> {
        record_indirect(self, handle, buffer, offset, true)
    }

    fn drop(&mut self, handle: Resource<BundleEncoder>) -> Result<()> {
        self.table.delete(handle)?;
        Ok(())
    }
}

fn record_indirect(
    context: &mut Context<'_>,
    handle: Resource<BundleEncoder>,
    buffer: Resource<Buffer>,
    offset: u64,
    indexed: bool,
) -> Result<()> {
    let device = &context.table.get(&handle)?.device;
    let buffer = context.table.get(&buffer)?.native(device)?.clone();
    context
        .table
        .get_mut(&handle)?
        .record(Draw::Indirect(buffer, offset, indexed))
}
