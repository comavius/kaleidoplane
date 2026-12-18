//! Record guest GPU work for a renderer that owns the submission boundary.

use std::sync::Arc;
use wasmtime::{ensure, format_err, Result};
use wgpu_core::{global::Global, id};
use wgpu_types as wgt;

use crate::{types::ErrorHandler, wasi::webgpu::webgpu::GpuBufferMapState, Buffer, Owned, Texture};

const MAX_GPU_BYTES: u64 = 256 * 1024 * 1024;
const MAX_COMMAND_BUFFERS: usize = 4096;

pub struct Frame {
    pub(crate) instance: Arc<Global>,
    pub(crate) device_id: id::DeviceId,
    pub(crate) queue_id: id::QueueId,
    device: wgpu::Device,
    _queue: wgpu::Queue,
    allocations: u64,
    guest_allocations: u64,
    uploads: Vec<wgpu::CommandBuffer>,
    commands: Vec<wgpu::CommandBuffer>,
}

impl Frame {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Self> {
        let (instance, device_id, queue_id) = device
            .core_identity(queue)
            .ok_or_else(|| format_err!("WASI WebGPU requires a native wgpu-core device"))?;
        Ok(Self {
            instance,
            device_id,
            queue_id,
            device: device.clone(),
            _queue: queue.clone(),
            allocations: 0,
            guest_allocations: 0,
            uploads: Vec::new(),
            commands: Vec::new(),
        })
    }

    pub fn instance(&self) -> &Arc<Global> {
        &self.instance
    }

    pub fn take_commands(&mut self) -> Vec<wgpu::CommandBuffer> {
        self.commands.append(&mut self.uploads);
        self.allocations = 0;
        std::mem::take(&mut self.commands)
    }

    /// Leave room for another frame before retiring a reused store.
    pub fn should_recycle(&self) -> bool {
        self.guest_allocations >= MAX_GPU_BYTES * 3 / 4
    }

    pub(crate) fn charge_guest_allocation(&mut self, bytes: u64) -> Result<()> {
        // A guest can retain allocations indirectly through bind groups and pipelines.
        ensure!(
            bytes <= MAX_GPU_BYTES - self.guest_allocations,
            "WASI WebGPU instance allocation budget exceeded"
        );
        self.charge(bytes)?;
        self.guest_allocations += bytes;
        Ok(())
    }

    fn charge(&mut self, bytes: u64) -> Result<()> {
        ensure!(
            bytes <= MAX_GPU_BYTES - self.allocations,
            "WASI WebGPU allocation budget exceeded"
        );
        self.allocations += bytes;
        Ok(())
    }

    pub(crate) fn submit(&mut self, commands: Vec<Owned<id::CommandBufferId>>) -> Result<()> {
        ensure!(
            self.commands.len() + self.uploads.len() + commands.len() <= MAX_COMMAND_BUFFERS,
            "too many WASI WebGPU command buffers"
        );
        self.commands.append(&mut self.uploads);
        for command in commands {
            let id = *command;
            ensure!(
                command.mark_submitted(),
                "WASI WebGPU command buffer already submitted"
            );
            // This frame and the resource table share the command ID's owner.
            self.commands.push(unsafe {
                self.device
                    .retain_core_command_buffer(id, Arc::new(command))
            });
        }
        Ok(())
    }

    pub(crate) fn mapped_staging(&mut self, size: u64) -> Result<Owned<id::BufferId>> {
        self.charge(size)?;
        let (staging, error) = self.instance.device_create_buffer(
            self.device_id,
            &wgt::BufferDescriptor {
                label: Some("WASI WebGPU upload".into()),
                size,
                usage: wgt::BufferUsages::MAP_WRITE | wgt::BufferUsages::COPY_SRC,
                mapped_at_creation: true,
            },
            None,
        );
        let staging = Owned::new(&self.instance, staging);
        if let Some(error) = error {
            return Err(format_err!("{error}"));
        }
        Ok(staging)
    }

    fn upload(
        &mut self,
        size: u64,
        fill: impl FnOnce(&mut [u8]),
        copy: impl FnOnce(&Global, id::CommandEncoderId, id::BufferId) -> Result<()>,
    ) -> Result<()> {
        let allocation = size.next_multiple_of(wgt::COPY_BUFFER_ALIGNMENT);
        let staging = self.mapped_staging(allocation)?;
        let (ptr, len) = self
            .instance
            .buffer_get_mapped_range(*staging, 0, Some(allocation))
            .map_err(|err| format_err!("{err}"))?;
        // This private staging buffer is mapped exclusively for the duration of fill.
        fill(unsafe { std::slice::from_raw_parts_mut(ptr.as_ptr(), len as usize) });
        self.encode_upload(staging, copy)
    }

    fn encode_upload(
        &mut self,
        staging: Owned<id::BufferId>,
        copy: impl FnOnce(&Global, id::CommandEncoderId, id::BufferId) -> Result<()>,
    ) -> Result<()> {
        ensure!(
            self.uploads.len() + self.commands.len() < MAX_COMMAND_BUFFERS,
            "too many WASI WebGPU command buffers"
        );
        let global = &self.instance;
        global
            .buffer_unmap(*staging)
            .map_err(|err| format_err!("{err}"))?;
        let (encoder, error) =
            global.device_create_command_encoder(self.device_id, &Default::default(), None);
        let encoder = Owned::new(global, encoder);
        if let Some(error) = error {
            return Err(format_err!("{error}"));
        }
        copy(global, *encoder, *staging)?;
        let (command, error) = global.command_encoder_finish(*encoder, &Default::default(), None);
        let command = Owned::new(global, command);
        if let Some((_, error)) = error {
            return Err(format_err!("{error}"));
        }
        // The finished command retains the staging allocation.
        self.uploads.push(unsafe {
            self.device
                .retain_core_command_buffer(*command, Arc::new(command))
        });
        Ok(())
    }

    pub(crate) fn initialize_buffer(
        &mut self,
        staging: Owned<id::BufferId>,
        destination: id::BufferId,
        size: u64,
    ) -> Result<()> {
        if size == 0 {
            return Ok(());
        }
        self.encode_upload(staging, |global, encoder, staging| {
            global
                .command_encoder_copy_buffer_to_buffer(
                    encoder,
                    staging,
                    0,
                    destination,
                    0,
                    Some(size),
                )
                .map_err(|err| format_err!("{err}"))
        })
    }

    pub(crate) fn write_buffer(
        &mut self,
        buffer: id::BufferId,
        offset: u64,
        data: &[u8],
    ) -> Result<()> {
        let Some(size) = wgt::BufferSize::new(data.len() as u64) else {
            return Ok(());
        };
        self.instance
            .queue_validate_write_buffer(self.queue_id, buffer, offset, size)
            .map_err(|err| format_err!("{err}"))?;
        self.upload(
            size.get(),
            |mapped| mapped.copy_from_slice(data),
            |global, encoder, staging| {
                global
                    .command_encoder_copy_buffer_to_buffer(
                        encoder,
                        staging,
                        0,
                        buffer,
                        offset,
                        Some(data.len() as u64),
                    )
                    .map_err(|err| format_err!("{err}"))
            },
        )
    }

    pub(crate) fn write_texture(
        &mut self,
        format: wgt::TextureFormat,
        destination: wgt::TexelCopyTextureInfo<id::TextureId>,
        data: &[u8],
        layout: wgt::TexelCopyBufferLayout,
        size: wgt::Extent3d,
    ) -> Result<()> {
        if size.width == 0 || size.height == 0 || size.depth_or_array_layers == 0 {
            return Ok(());
        }
        let (block_w, block_h) = format.block_dimensions();
        let block_bytes = format
            .block_copy_size(Some(destination.aspect))
            .ok_or_else(|| format_err!("unsupported texture upload aspect"))?;
        ensure!(
            size.width.is_multiple_of(block_w) && size.height.is_multiple_of(block_h),
            "texture upload extent is not block-aligned"
        );
        let row = u64::from(size.width / block_w) * u64::from(block_bytes);
        let rows = u64::from(size.height / block_h);
        let layers = u64::from(size.depth_or_array_layers);
        let src_row = layout.bytes_per_row.map_or(row, u64::from);
        let src_rows = layout.rows_per_image.map_or(rows, u64::from);
        ensure!(
            src_row >= row
                && src_rows >= rows
                && (layout.bytes_per_row.is_some() || (rows == 1 && layers == 1))
                && (layout.rows_per_image.is_some() || layers == 1),
            "invalid texture upload layout"
        );
        let arithmetic = || format_err!("texture upload size overflow");
        let src_image = src_row.checked_mul(src_rows).ok_or_else(arithmetic)?;
        let end = (layers - 1)
            .checked_mul(src_image)
            .and_then(|end| end.checked_add((rows - 1) * src_row))
            .and_then(|end| end.checked_add(row))
            .and_then(|end| end.checked_add(layout.offset))
            .ok_or_else(arithmetic)?;
        ensure!(
            end <= data.len() as u64,
            "texture upload exceeds source data"
        );
        let dst_row = row.next_multiple_of(u64::from(wgt::COPY_BYTES_PER_ROW_ALIGNMENT));
        let dst_stride = u32::try_from(dst_row).map_err(|_| arithmetic())?;
        let size_bytes = (dst_row * rows)
            .checked_mul(layers)
            .ok_or_else(arithmetic)?;
        self.upload(
            size_bytes,
            |mapped| {
                for layer in 0..layers {
                    for y in 0..rows {
                        let src = (layout.offset + layer * src_image + y * src_row) as usize;
                        let dst = ((layer * rows + y) * dst_row) as usize;
                        mapped[dst..dst + row as usize]
                            .copy_from_slice(&data[src..src + row as usize]);
                    }
                }
            },
            |global, encoder, staging| {
                global
                    .command_encoder_copy_buffer_to_texture(
                        encoder,
                        &wgt::TexelCopyBufferInfo {
                            buffer: staging,
                            layout: wgt::TexelCopyBufferLayout {
                                offset: 0,
                                bytes_per_row: Some(dst_stride),
                                rows_per_image: Some(rows as u32),
                            },
                        },
                        &destination,
                        &size,
                    )
                    .map_err(|err| format_err!("{err}"))
            },
        )
    }

    pub fn import_texture(&self, texture: &wgpu::Texture) -> Result<Texture> {
        let (instance, id) = texture
            .core_identity()
            .ok_or_else(|| format_err!("expected a native texture"))?;
        ensure!(
            Arc::ptr_eq(instance, &self.instance),
            "texture is from another GPU hub"
        );
        Ok(Texture::new(
            Owned::borrowed(instance, id, Some(Arc::new(texture.clone()))),
            &wgpu::TextureDescriptor {
                label: None,
                size: texture.size(),
                mip_level_count: texture.mip_level_count(),
                sample_count: texture.sample_count(),
                dimension: texture.dimension(),
                format: texture.format(),
                usage: texture.usage(),
                view_formats: &[],
            },
            Arc::new(ErrorHandler::default()),
        ))
    }

    pub fn export_texture(&self, texture: &Texture) -> wgpu::Texture {
        let id = texture.texture_id.clone();
        // All table textures were created on this frame's hub or imported from it.
        unsafe {
            self.device.retain_core_texture(
                *id,
                wgpu::TextureDescriptor {
                    label: None,
                    size: wgt::Extent3d {
                        width: texture.width,
                        height: texture.height,
                        depth_or_array_layers: texture.depth_or_array_layers,
                    },
                    mip_level_count: texture.mip_level_count,
                    sample_count: texture.sample_count,
                    dimension: texture.dimension,
                    format: texture.format,
                    usage: texture.usage,
                    view_formats: &[],
                },
                Arc::new(id),
            )
        }
    }

    pub fn import_buffer(&self, buffer: &wgpu::Buffer) -> Result<Buffer> {
        let (instance, id) = buffer
            .core_identity()
            .ok_or_else(|| format_err!("expected a native buffer"))?;
        ensure!(
            Arc::ptr_eq(instance, &self.instance),
            "buffer is from another GPU hub"
        );
        Ok(Buffer {
            buffer_id: Owned::borrowed(instance, id, Some(Arc::new(buffer.clone()))),
            staging: None,
            size: buffer.size(),
            usage: buffer.usage(),
            map_state: GpuBufferMapState::Unmapped,
            error_handler: Arc::new(ErrorHandler::default()),
        })
    }

    pub fn export_buffer(&self, buffer: &Buffer) -> Result<wgpu::Buffer> {
        ensure!(
            matches!(buffer.map_state, GpuBufferMapState::Unmapped),
            "output buffer is still mapped"
        );
        let id = buffer.buffer_id.clone();
        // The table resource keeps this unmapped buffer on the same hub.
        Ok(unsafe {
            self.device
                .retain_core_buffer(*id, buffer.size, buffer.usage, Arc::new(id))
        })
    }
}
