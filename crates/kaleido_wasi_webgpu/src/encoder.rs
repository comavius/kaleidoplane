use std::ops::Range;
use std::sync::{Arc, atomic::AtomicBool};

use wasmtime::component::{Resource, ResourceTable};
use wasmtime::{Result, ensure, format_err};

use crate::{
    Buffer, Command, Context, LogicalDevice, QuerySet,
    texture::{aspect, extent},
    webgpu::*,
};

pub struct Encoder {
    device: LogicalDevice,
    native: Option<wgpu::CommandEncoder>,
    label: String,
    upload_mappings: Vec<Arc<AtomicBool>>,
}

impl Encoder {
    pub fn new(device: &wgpu::Device, logical: LogicalDevice, label: String) -> Result<Self> {
        ensure!(!logical.is_destroyed(), "device is destroyed");
        Ok(Self {
            device: logical,
            native: Some(
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some(&label),
                }),
            ),
            label,
            upload_mappings: Vec::new(),
        })
    }

    fn native(&mut self) -> Result<&mut wgpu::CommandEncoder> {
        ensure!(!self.device.is_destroyed(), "device is destroyed");
        self.native
            .as_mut()
            .ok_or_else(|| format_err!("command encoder is finished"))
    }
}

fn track_mapping(
    table: &mut ResourceTable,
    encoder: &Resource<Encoder>,
    buffer: &Resource<Buffer>,
) -> Result<()> {
    if let Some(mapping) = table.get(buffer)?.upload_mapping() {
        table.get_mut(encoder)?.upload_mappings.push(mapping);
    }
    Ok(())
}

pub type ComputePass = Pass<wgpu::ComputePass<'static>>;
pub type RenderPass = Pass<wgpu::RenderPass<'static>>;

pub struct Pass<P> {
    device: LogicalDevice,
    native: Option<P>,
    label: String,
}

impl<P> Pass<P> {
    fn native(&mut self) -> Result<&mut P> {
        ensure!(!self.device.is_destroyed(), "device is destroyed");
        self.native
            .as_mut()
            .ok_or_else(|| format_err!("pass has ended"))
    }
}

fn copy_buffer<'a>(
    table: &'a ResourceTable,
    device: &LogicalDevice,
    copy: GpuTexelCopyBufferInfo,
) -> Result<wgpu::TexelCopyBufferInfo<'a>> {
    Ok(wgpu::TexelCopyBufferInfo {
        buffer: table.get(&copy.buffer)?.native(device)?,
        layout: wgpu::TexelCopyBufferLayout {
            offset: copy.offset.unwrap_or_default(),
            bytes_per_row: copy.bytes_per_row,
            rows_per_image: copy.rows_per_image,
        },
    })
}

pub(crate) fn copy_texture<'a>(
    table: &'a ResourceTable,
    device: &LogicalDevice,
    copy: GpuTexelCopyTextureInfo,
) -> Result<wgpu::TexelCopyTextureInfo<'a>> {
    Ok(wgpu::TexelCopyTextureInfo {
        texture: table.get(&copy.texture)?.native(device)?,
        mip_level: copy.mip_level.unwrap_or_default(),
        origin: copy
            .origin
            .map_or(wgpu::Origin3d::ZERO, |origin| wgpu::Origin3d {
                x: origin.x.unwrap_or_default(),
                y: origin.y.unwrap_or_default(),
                z: origin.z.unwrap_or_default(),
            }),
        aspect: aspect(copy.aspect),
    })
}

fn command<T>(
    table: &mut ResourceTable,
    encoder: Resource<Encoder>,
    record: impl FnOnce(&ResourceTable, &LogicalDevice, &mut wgpu::CommandEncoder) -> Result<T>,
) -> Result<T> {
    let key = Resource::<Encoder>::new_borrow(encoder.rep());
    let (device, mut native) = {
        let encoder = table.get_mut(&key)?;
        let device = encoder.device.clone();
        encoder.native()?;
        (
            device,
            encoder.native.take().expect("checked command encoder"),
        )
    };
    let result = record(table, &device, &mut native);
    table.get_mut(&key)?.native = Some(native);
    result
}

impl HostGpuCommandEncoder for Context<'_> {
    fn begin_compute_pass(
        &mut self,
        encoder: Resource<Encoder>,
        descriptor: Option<GpuComputePassDescriptor>,
    ) -> Result<Resource<ComputePass>> {
        let pass = command(self.table, encoder, |table, device, encoder| {
            let descriptor = descriptor.unwrap_or(GpuComputePassDescriptor {
                timestamp_writes: None,
                label: None,
            });
            let label = descriptor.label.unwrap_or_default();
            let timestamp_writes = descriptor
                .timestamp_writes
                .map(|writes| -> Result<_> {
                    Ok(wgpu::ComputePassTimestampWrites {
                        query_set: table.get(&writes.query_set)?.native(device)?,
                        beginning_of_pass_write_index: writes.beginning_of_pass_write_index,
                        end_of_pass_write_index: writes.end_of_pass_write_index,
                    })
                })
                .transpose()?;
            let pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some(&label),
                timestamp_writes,
            });
            Ok(Pass {
                device: device.clone(),
                native: Some(pass.forget_lifetime()),
                label,
            })
        })?;
        Ok(self.table.push(pass)?)
    }

    fn begin_render_pass(
        &mut self,
        encoder: Resource<Encoder>,
        descriptor: GpuRenderPassDescriptor,
    ) -> Result<Resource<RenderPass>> {
        let pass = command(self.table, encoder, |table, device, encoder| {
            let color_attachments = descriptor
                .color_attachments
                .into_iter()
                .map(|attachment| {
                    attachment
                        .map(|a| -> Result<_> {
                            Ok(wgpu::RenderPassColorAttachment {
                                view: table.get(&a.view)?.native(device)?,
                                depth_slice: a.depth_slice,
                                resolve_target: a
                                    .resolve_target
                                    .map(|r| table.get(&r)?.native(device))
                                    .transpose()?,
                                ops: wgpu::Operations {
                                    load: load(
                                        a.load_op,
                                        a.clear_value
                                            .map(color)
                                            .unwrap_or(wgpu::Color::TRANSPARENT),
                                    ),
                                    store: store(a.store_op),
                                },
                            })
                        })
                        .transpose()
                })
                .collect::<Result<Vec<_>>>()?;
            let depth_stencil_attachment = descriptor
                .depth_stencil_attachment
                .map(|a| -> Result<_> {
                    Ok(wgpu::RenderPassDepthStencilAttachment {
                        view: table.get(&a.view)?.native(device)?,
                        depth_ops: if a.depth_read_only.unwrap_or_default() {
                            None
                        } else {
                            ops(
                                a.depth_load_op,
                                a.depth_store_op,
                                a.depth_clear_value.unwrap_or_default(),
                            )
                        },
                        stencil_ops: if a.stencil_read_only.unwrap_or_default() {
                            None
                        } else {
                            ops(
                                a.stencil_load_op,
                                a.stencil_store_op,
                                a.stencil_clear_value.unwrap_or_default(),
                            )
                        },
                    })
                })
                .transpose()?;
            let timestamp_writes = descriptor
                .timestamp_writes
                .map(|writes| -> Result<_> {
                    Ok(wgpu::RenderPassTimestampWrites {
                        query_set: table.get(&writes.query_set)?.native(device)?,
                        beginning_of_pass_write_index: writes.beginning_of_pass_write_index,
                        end_of_pass_write_index: writes.end_of_pass_write_index,
                    })
                })
                .transpose()?;
            let occlusion_query_set = descriptor
                .occlusion_query_set
                .map(|query| table.get(&query)?.native(device))
                .transpose()?;
            let label = descriptor.label.unwrap_or_default();
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(&label),
                color_attachments: &color_attachments,
                depth_stencil_attachment,
                timestamp_writes,
                occlusion_query_set,
                multiview_mask: None,
            });
            Ok(Pass {
                device: device.clone(),
                native: Some(pass.forget_lifetime()),
                label,
            })
        })?;
        Ok(self.table.push(pass)?)
    }

    fn copy_buffer_to_buffer(
        &mut self,
        encoder: Resource<Encoder>,
        source: Resource<Buffer>,
        source_offset: Option<u64>,
        destination: Resource<Buffer>,
        destination_offset: Option<u64>,
        size: Option<u64>,
    ) -> Result<()> {
        track_mapping(self.table, &encoder, &source)?;
        track_mapping(self.table, &encoder, &destination)?;
        command(self.table, encoder, |table, device, encoder| {
            let source = table.get(&source)?.native(device)?;
            let destination = table.get(&destination)?.copy_destination(device)?;
            encoder.copy_buffer_to_buffer(
                source,
                source_offset.unwrap_or_default(),
                destination,
                destination_offset.unwrap_or_default(),
                size,
            );
            Ok(())
        })
    }

    fn copy_buffer_to_texture(
        &mut self,
        encoder: Resource<Encoder>,
        source: GpuTexelCopyBufferInfo,
        destination: GpuTexelCopyTextureInfo,
        size: GpuExtent3D,
    ) -> Result<()> {
        track_mapping(self.table, &encoder, &source.buffer)?;
        command(self.table, encoder, |table, device, encoder| {
            encoder.copy_buffer_to_texture(
                copy_buffer(table, device, source)?,
                copy_texture(table, device, destination)?,
                extent(size),
            );
            Ok(())
        })
    }

    fn copy_texture_to_buffer(
        &mut self,
        encoder: Resource<Encoder>,
        source: GpuTexelCopyTextureInfo,
        destination: GpuTexelCopyBufferInfo,
        size: GpuExtent3D,
    ) -> Result<()> {
        track_mapping(self.table, &encoder, &destination.buffer)?;
        command(self.table, encoder, |table, device, encoder| {
            table.get(&destination.buffer)?.copy_destination(device)?;
            encoder.copy_texture_to_buffer(
                copy_texture(table, device, source)?,
                copy_buffer(table, device, destination)?,
                extent(size),
            );
            Ok(())
        })
    }

    fn copy_texture_to_texture(
        &mut self,
        encoder: Resource<Encoder>,
        source: GpuTexelCopyTextureInfo,
        destination: GpuTexelCopyTextureInfo,
        size: GpuExtent3D,
    ) -> Result<()> {
        command(self.table, encoder, |table, device, encoder| {
            encoder.copy_texture_to_texture(
                copy_texture(table, device, source)?,
                copy_texture(table, device, destination)?,
                extent(size),
            );
            Ok(())
        })
    }

    fn clear_buffer(
        &mut self,
        encoder: Resource<Encoder>,
        buffer: Resource<Buffer>,
        offset: Option<u64>,
        size: Option<u64>,
    ) -> Result<()> {
        command(self.table, encoder, |table, device, encoder| {
            encoder.clear_buffer(
                table.get(&buffer)?.copy_destination(device)?,
                offset.unwrap_or_default(),
                size,
            );
            Ok(())
        })
    }

    fn resolve_query_set(
        &mut self,
        encoder: Resource<Encoder>,
        query: Resource<QuerySet>,
        first: u32,
        count: u32,
        destination: Resource<Buffer>,
        offset: u64,
    ) -> Result<()> {
        command(self.table, encoder, |table, device, encoder| {
            let query = table.get(&query)?.native(device)?;
            let destination = table.get(&destination)?.native(device)?;
            encoder.resolve_query_set(query, counted_range(first, count)?, destination, offset);
            Ok(())
        })
    }

    fn finish(
        &mut self,
        encoder: Resource<Encoder>,
        descriptor: Option<GpuCommandBufferDescriptor>,
    ) -> Result<Resource<Command>> {
        let encoder = self.table.get_mut(&encoder)?;
        encoder.native()?;
        let buffer = encoder
            .native
            .take()
            .expect("checked command encoder")
            .finish();
        let mut command = Command::new(
            encoder.device.clone(),
            buffer,
            descriptor.and_then(|d| d.label).unwrap_or_default(),
        );
        command.track_upload_mappings(std::mem::take(&mut encoder.upload_mappings));
        Ok(self.table.push(command)?)
    }

    fn label(&mut self, encoder: Resource<Encoder>) -> Result<String> {
        Ok(self.table.get(&encoder)?.label.clone())
    }

    fn set_label(&mut self, encoder: Resource<Encoder>, label: String) -> Result<()> {
        self.table.get_mut(&encoder)?.label = label;
        Ok(())
    }

    fn push_debug_group(&mut self, encoder: Resource<Encoder>, label: String) -> Result<()> {
        self.table
            .get_mut(&encoder)?
            .native()?
            .push_debug_group(&label);
        Ok(())
    }

    fn pop_debug_group(&mut self, encoder: Resource<Encoder>) -> Result<()> {
        self.table.get_mut(&encoder)?.native()?.pop_debug_group();
        Ok(())
    }

    fn insert_debug_marker(&mut self, encoder: Resource<Encoder>, label: String) -> Result<()> {
        self.table
            .get_mut(&encoder)?
            .native()?
            .insert_debug_marker(&label);
        Ok(())
    }

    fn drop(&mut self, encoder: Resource<Encoder>) -> Result<()> {
        self.table.delete(encoder)?;
        Ok(())
    }
}

pub(crate) fn color(color: GpuColor) -> wgpu::Color {
    wgpu::Color {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    }
}

fn load<T>(operation: GpuLoadOp, clear: T) -> wgpu::LoadOp<T> {
    match operation {
        GpuLoadOp::Clear => wgpu::LoadOp::Clear(clear),
        GpuLoadOp::Load => wgpu::LoadOp::Load,
    }
}

fn store(operation: GpuStoreOp) -> wgpu::StoreOp {
    match operation {
        GpuStoreOp::Store => wgpu::StoreOp::Store,
        GpuStoreOp::Discard => wgpu::StoreOp::Discard,
    }
}

fn ops<T>(
    load_op: Option<GpuLoadOp>,
    store_op: Option<GpuStoreOp>,
    clear: T,
) -> Option<wgpu::Operations<T>> {
    Some(wgpu::Operations {
        load: load(load_op?, clear),
        store: store(store_op?),
    })
}

pub(crate) fn counted_range(first: u32, count: u32) -> Result<Range<u32>> {
    Ok(first
        ..first
            .checked_add(count)
            .ok_or_else(|| format_err!("range overflows u32"))?)
}

fn with_pass<P, T>(
    table: &mut ResourceTable,
    handle: Resource<Pass<P>>,
    run: impl FnOnce(&ResourceTable, &LogicalDevice, &mut P) -> Result<T>,
) -> Result<T>
where
    P: Send + 'static,
{
    let (device, mut native) = {
        let pass = table.get_mut(&handle)?;
        pass.native()?;
        (
            pass.device.clone(),
            pass.native.take().expect("checked pass"),
        )
    };
    let result = run(table, &device, &mut native);
    table.get_mut(&handle)?.native = Some(native);
    result
}

pub(crate) fn checked_slice<T>(
    slice: &[T],
    start: Option<u64>,
    length: Option<u64>,
) -> Option<&[T]> {
    let start = usize::try_from(start.unwrap_or_default()).ok()?;
    let slice = slice.get(start..)?;
    let length = length.map_or(Some(slice.len()), |value| usize::try_from(value).ok())?;
    slice.get(..length)
}

pub(crate) fn binding_error() -> SetBindGroupError {
    SetBindGroupError {
        kind: SetBindGroupErrorKind::RangeError,
        message: "invalid dynamic binding offset range".into(),
    }
}

macro_rules! common_pass_methods {
    ($pass:ident) => {
        fn end(&mut self, handle: Resource<$pass>) -> Result<()> {
            let pass = self.table.get_mut(&handle)?;
            pass.native()?;
            drop(pass.native.take());
            Ok(())
        }

        fn label(&mut self, handle: Resource<$pass>) -> Result<String> {
            Ok(self.table.get(&handle)?.label.clone())
        }

        fn set_label(&mut self, handle: Resource<$pass>, label: String) -> Result<()> {
            self.table.get_mut(&handle)?.label = label;
            Ok(())
        }

        fn push_debug_group(&mut self, handle: Resource<$pass>, label: String) -> Result<()> {
            self.table
                .get_mut(&handle)?
                .native()?
                .push_debug_group(&label);
            Ok(())
        }

        fn pop_debug_group(&mut self, handle: Resource<$pass>) -> Result<()> {
            self.table.get_mut(&handle)?.native()?.pop_debug_group();
            Ok(())
        }

        fn insert_debug_marker(&mut self, handle: Resource<$pass>, label: String) -> Result<()> {
            self.table
                .get_mut(&handle)?
                .native()?
                .insert_debug_marker(&label);
            Ok(())
        }

        fn set_bind_group(
            &mut self,
            handle: Resource<$pass>,
            index: u32,
            group: Option<Resource<crate::BindGroup>>,
            offsets: Option<Vec<u32>>,
            start: Option<u64>,
            count: Option<u32>,
        ) -> Result<std::result::Result<(), SetBindGroupError>> {
            let Some(offsets) = checked_slice(
                offsets.as_deref().unwrap_or(&[]),
                start,
                count.map(u64::from),
            ) else {
                return Ok(Err(binding_error()));
            };
            with_pass(self.table, handle, |table, device, pass| {
                let group = group.map(|g| table.get(&g)?.native(device)).transpose()?;
                pass.set_bind_group(index, group, offsets);
                Ok(Ok(()))
            })
        }

        fn set_immediates(
            &mut self,
            handle: Resource<$pass>,
            offset: u32,
            data: Vec<u8>,
            start: Option<u64>,
            count: Option<u64>,
        ) -> Result<()> {
            let data = checked_slice(&data, start, count)
                .ok_or_else(|| format_err!("invalid immediates data range"))?;
            let pass = self.table.get_mut(&handle)?;
            ensure!(
                u64::from(offset) + data.len() as u64
                    <= u64::from(pass.device.limits().max_immediate_size),
                "immediate data exceeds the logical GPU device limit"
            );
            pass.native()?.set_immediates(offset, data);
            Ok(())
        }

        fn drop(&mut self, handle: Resource<$pass>) -> Result<()> {
            self.table.delete(handle)?;
            Ok(())
        }
    };
}

impl HostGpuComputePassEncoder for Context<'_> {
    common_pass_methods!(ComputePass);

    fn set_pipeline(
        &mut self,
        handle: Resource<ComputePass>,
        pipeline: Resource<crate::ComputePipeline>,
    ) -> Result<()> {
        with_pass(self.table, handle, |table, device, pass| {
            pass.set_pipeline(table.get(&pipeline)?.native(device)?);
            Ok(())
        })
    }

    fn dispatch_workgroups(
        &mut self,
        handle: Resource<ComputePass>,
        x: u32,
        y: Option<u32>,
        z: Option<u32>,
    ) -> Result<()> {
        let pass = self.table.get_mut(&handle)?;
        let y = y.unwrap_or(1);
        let z = z.unwrap_or(1);
        ensure!(
            x.max(y).max(z) <= pass.device.limits().max_compute_workgroups_per_dimension,
            "dispatch exceeds the logical GPU device limit"
        );
        pass.native()?.dispatch_workgroups(x, y, z);
        Ok(())
    }

    fn dispatch_workgroups_indirect(
        &mut self,
        handle: Resource<ComputePass>,
        buffer: Resource<Buffer>,
        offset: u64,
    ) -> Result<()> {
        with_pass(self.table, handle, |table, device, pass| {
            pass.dispatch_workgroups_indirect(table.get(&buffer)?.native(device)?, offset);
            Ok(())
        })
    }
}

impl HostGpuRenderPassEncoder for Context<'_> {
    common_pass_methods!(RenderPass);

    fn set_viewport(
        &mut self,
        handle: Resource<RenderPass>,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        min: f32,
        max: f32,
    ) -> Result<()> {
        self.table
            .get_mut(&handle)?
            .native()?
            .set_viewport(x, y, width, height, min, max);
        Ok(())
    }

    fn set_scissor_rect(
        &mut self,
        handle: Resource<RenderPass>,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) -> Result<()> {
        self.table
            .get_mut(&handle)?
            .native()?
            .set_scissor_rect(x, y, width, height);
        Ok(())
    }

    fn set_blend_constant(&mut self, handle: Resource<RenderPass>, value: GpuColor) -> Result<()> {
        self.table
            .get_mut(&handle)?
            .native()?
            .set_blend_constant(color(value));
        Ok(())
    }

    fn set_stencil_reference(
        &mut self,
        handle: Resource<RenderPass>,
        reference: u32,
    ) -> Result<()> {
        self.table
            .get_mut(&handle)?
            .native()?
            .set_stencil_reference(reference);
        Ok(())
    }

    fn begin_occlusion_query(&mut self, handle: Resource<RenderPass>, index: u32) -> Result<()> {
        self.table
            .get_mut(&handle)?
            .native()?
            .begin_occlusion_query(index);
        Ok(())
    }

    fn end_occlusion_query(&mut self, handle: Resource<RenderPass>) -> Result<()> {
        self.table.get_mut(&handle)?.native()?.end_occlusion_query();
        Ok(())
    }

    fn execute_bundles(
        &mut self,
        handle: Resource<RenderPass>,
        bundles: Vec<Resource<crate::RenderBundle>>,
    ) -> Result<()> {
        with_pass(self.table, handle, |table, device, pass| {
            let bundles = bundles
                .iter()
                .map(|bundle| table.get(bundle)?.native(device))
                .collect::<Result<Vec<_>>>()?;
            pass.execute_bundles(bundles);
            Ok(())
        })
    }

    fn set_pipeline(
        &mut self,
        handle: Resource<RenderPass>,
        pipeline: Resource<crate::RenderPipeline>,
    ) -> Result<()> {
        with_pass(self.table, handle, |table, device, pass| {
            pass.set_pipeline(table.get(&pipeline)?.native(device)?);
            Ok(())
        })
    }

    fn set_index_buffer(
        &mut self,
        handle: Resource<RenderPass>,
        buffer: Resource<Buffer>,
        format: GpuIndexFormat,
        offset: Option<u64>,
        size: Option<u64>,
    ) -> Result<()> {
        with_pass(self.table, handle, |table, device, pass| {
            let buffer = table.get(&buffer)?.native(device)?;
            pass.set_index_buffer(
                buffer.slice(buffer_range(buffer, offset, size)?),
                index_format(format),
            );
            Ok(())
        })
    }

    fn set_vertex_buffer(
        &mut self,
        handle: Resource<RenderPass>,
        slot: u32,
        buffer: Option<Resource<Buffer>>,
        offset: Option<u64>,
        size: Option<u64>,
    ) -> Result<()> {
        with_pass(self.table, handle, |table, device, pass| {
            ensure!(
                slot < device.limits().max_vertex_buffers,
                "vertex buffer slot exceeds logical GPU device limits"
            );
            let slice = buffer
                .map(|b| -> Result<_> {
                    let buffer = table.get(&b)?.native(device)?;
                    Ok(buffer.slice(buffer_range(buffer, offset, size)?))
                })
                .transpose()?;
            pass.set_vertex_buffer(slot, slice);
            Ok(())
        })
    }

    fn draw(
        &mut self,
        handle: Resource<RenderPass>,
        vertices: u32,
        instances: Option<u32>,
        first_vertex: Option<u32>,
        first_instance: Option<u32>,
    ) -> Result<()> {
        self.table.get_mut(&handle)?.native()?.draw(
            counted_range(first_vertex.unwrap_or_default(), vertices)?,
            counted_range(first_instance.unwrap_or_default(), instances.unwrap_or(1))?,
        );
        Ok(())
    }

    fn draw_indexed(
        &mut self,
        handle: Resource<RenderPass>,
        indices: u32,
        instances: Option<u32>,
        first_index: Option<u32>,
        base_vertex: Option<i32>,
        first_instance: Option<u32>,
    ) -> Result<()> {
        self.table.get_mut(&handle)?.native()?.draw_indexed(
            counted_range(first_index.unwrap_or_default(), indices)?,
            base_vertex.unwrap_or_default(),
            counted_range(first_instance.unwrap_or_default(), instances.unwrap_or(1))?,
        );
        Ok(())
    }

    fn draw_indirect(
        &mut self,
        handle: Resource<RenderPass>,
        buffer: Resource<Buffer>,
        offset: u64,
    ) -> Result<()> {
        with_pass(self.table, handle, |table, device, pass| {
            pass.draw_indirect(table.get(&buffer)?.native(device)?, offset);
            Ok(())
        })
    }

    fn draw_indexed_indirect(
        &mut self,
        handle: Resource<RenderPass>,
        buffer: Resource<Buffer>,
        offset: u64,
    ) -> Result<()> {
        with_pass(self.table, handle, |table, device, pass| {
            pass.draw_indexed_indirect(table.get(&buffer)?.native(device)?, offset);
            Ok(())
        })
    }
}

pub(crate) fn index_format(format: GpuIndexFormat) -> wgpu::IndexFormat {
    match format {
        GpuIndexFormat::Uint16 => wgpu::IndexFormat::Uint16,
        GpuIndexFormat::Uint32 => wgpu::IndexFormat::Uint32,
    }
}

pub(crate) fn buffer_range(
    buffer: &wgpu::Buffer,
    offset: Option<u64>,
    size: Option<u64>,
) -> Result<Range<u64>> {
    let start = offset.unwrap_or_default();
    let end = match size {
        Some(size) => start
            .checked_add(size)
            .ok_or_else(|| format_err!("buffer range overflows"))?,
        None => buffer.size(),
    };
    ensure!(
        start < end && end <= buffer.size(),
        "buffer slice is empty or out of bounds"
    );
    Ok(start..end)
}
