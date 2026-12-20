use wasmtime::component::{Accessor, HasData, Resource, ResourceTable};
use wasmtime::{Result, ensure, format_err};
use wgpu::util::DeviceExt;

use crate::{Frame, LogicalDevice, UploadBuffer, webgpu::*};

pub struct Context<'a> {
    pub device: &'a wgpu::Device,
    pub monitor: &'a crate::DeviceMonitor,
    pub frame: &'a mut Frame,
    pub table: &'a mut ResourceTable,
}

pub trait ContextView: Send {
    fn webgpu_context(&mut self) -> Context<'_>;
}

pub struct HasContext;

impl HasData for HasContext {
    type Data<'a> = Context<'a>;
}

pub struct Buffer {
    device: Option<LogicalDevice>,
    label: String,
    usage: GpuBufferUsage,
    storage: BufferStorage,
    borrowed: bool,
    destroyed: bool,
}

enum BufferStorage {
    Gpu(wgpu::Buffer),
    Upload(UploadBuffer),
}

impl Buffer {
    pub fn new(
        device: &wgpu::Device,
        logical_device: LogicalDevice,
        descriptor: GpuBufferDescriptor,
    ) -> Result<Self> {
        ensure!(!logical_device.is_destroyed(), "device is destroyed");
        ensure!(
            descriptor.size <= logical_device.limits().max_buffer_size,
            "buffer exceeds logical GPU device limit"
        );
        let label = descriptor.label.unwrap_or_default();
        let native = wgpu::BufferDescriptor {
            label: Some(&label),
            size: descriptor.size,
            usage: native_usage(descriptor.usage),
            mapped_at_creation: descriptor.mapped_at_creation.unwrap_or_default(),
        };
        let storage =
            if native.mapped_at_creation || native.usage.contains(wgpu::BufferUsages::MAP_WRITE) {
                BufferStorage::Upload(UploadBuffer::new(device, &native)?)
            } else {
                BufferStorage::Gpu(device.create_buffer(&native))
            };
        Ok(Self {
            device: Some(logical_device),
            label,
            usage: descriptor.usage,
            storage,
            borrowed: false,
            destroyed: false,
        })
    }

    pub fn borrowed(buffer: wgpu::Buffer) -> Self {
        Self {
            device: None,
            label: String::new(),
            usage: guest_usage(buffer.usage()),
            storage: BufferStorage::Gpu(buffer),
            borrowed: true,
            destroyed: false,
        }
    }

    pub fn native(&self, logical_device: &LogicalDevice) -> Result<&wgpu::Buffer> {
        ensure!(
            self.device
                .as_ref()
                .is_none_or(|owner| owner == logical_device),
            "buffer belongs to another device"
        );
        ensure!(!logical_device.is_destroyed(), "buffer device is destroyed");
        ensure!(!self.destroyed, "buffer is destroyed");
        Ok(self.raw())
    }

    pub fn export(&self) -> Result<wgpu::Buffer> {
        ensure!(
            !self.destroyed && !self.mapped(),
            "output buffer is destroyed or still mapped"
        );
        Ok(self.raw().clone())
    }

    pub(crate) fn copy_destination(&self, logical_device: &LogicalDevice) -> Result<&wgpu::Buffer> {
        ensure!(
            self.usage.contains(GpuBufferUsage::COPY_DST),
            "buffer needs COPY_DST usage"
        );
        self.native(logical_device)
    }

    pub(crate) fn upload_mapping(&self) -> Option<std::sync::Arc<std::sync::atomic::AtomicBool>> {
        match &self.storage {
            BufferStorage::Upload(upload) => Some(upload.mapping()),
            BufferStorage::Gpu(_) => None,
        }
    }

    fn raw(&self) -> &wgpu::Buffer {
        match &self.storage {
            BufferStorage::Gpu(buffer) => buffer,
            BufferStorage::Upload(upload) => upload.buffer(),
        }
    }

    fn mapped(&self) -> bool {
        matches!(&self.storage, BufferStorage::Upload(upload) if upload.is_mapped())
    }
}

pub struct Queue {
    device: LogicalDevice,
    label: String,
}

impl Queue {
    pub fn new(device: LogicalDevice, label: String) -> Self {
        Self { device, label }
    }
}

impl HostGpuBuffer for Context<'_> {
    fn size(&mut self, buffer: Resource<Buffer>) -> Result<u64> {
        Ok(self.table.get(&buffer)?.raw().size())
    }

    fn usage(&mut self, buffer: Resource<Buffer>) -> Result<GpuBufferUsage> {
        Ok(self.table.get(&buffer)?.usage)
    }

    fn map_state(&mut self, buffer: Resource<Buffer>) -> Result<GpuBufferMapState> {
        Ok(if self.table.get(&buffer)?.mapped() {
            GpuBufferMapState::Mapped
        } else {
            GpuBufferMapState::Unmapped
        })
    }

    fn get_mapped_range_get_with_copy(
        &mut self,
        buffer: Resource<Buffer>,
        offset: Option<u64>,
        size: Option<u64>,
    ) -> Result<Result<Vec<u8>, GetMappedRangeError>> {
        let buffer = self.table.get(&buffer)?;
        let result = match &buffer.storage {
            BufferStorage::Upload(upload) => upload
                .mapped_bytes(offset.unwrap_or_default(), size)
                .map(<[u8]>::to_vec),
            BufferStorage::Gpu(_) => Err(format_err!("buffer is not mapped")),
        };
        Ok(result.map_err(mapped_range_error))
    }

    fn get_mapped_range_set_with_copy(
        &mut self,
        buffer: Resource<Buffer>,
        data: Vec<u8>,
        offset: Option<u64>,
        size: Option<u64>,
    ) -> Result<Result<(), GetMappedRangeError>> {
        let buffer = self.table.get_mut(&buffer)?;
        let result = match &mut buffer.storage {
            BufferStorage::Upload(upload) => {
                upload.mapped_bytes_mut(offset.unwrap_or_default(), size)
            }
            _ => Err(format_err!("buffer is not mapped")),
        };
        let range = match result {
            Ok(range) => range,
            Err(error) => return Ok(Err(mapped_range_error(error))),
        };
        let Some(target) = range.get_mut(..data.len()) else {
            return Ok(Err(GetMappedRangeError {
                kind: GetMappedRangeErrorKind::RangeError,
                message: "data does not fit within the mapped range".into(),
            }));
        };
        target.copy_from_slice(&data);
        Ok(Ok(()))
    }

    fn unmap(&mut self, buffer: Resource<Buffer>) -> Result<Result<(), UnmapError>> {
        let buffer = self.table.get_mut(&buffer)?;
        if let BufferStorage::Upload(upload) = &mut buffer.storage {
            self.frame.charge_upload(upload.mapped_size())?;
            if let Some(command) = upload.unmap() {
                self.frame.upload(command)?;
            }
        }
        Ok(Ok(()))
    }

    fn destroy(&mut self, buffer: Resource<Buffer>) -> Result<()> {
        let buffer = self.table.get_mut(&buffer)?;
        ensure!(!buffer.borrowed, "buffer is shared with the renderer");
        buffer.destroyed = true;
        if let BufferStorage::Upload(upload) = &mut buffer.storage {
            upload.cancel_mapping();
        }
        Ok(())
    }

    fn label(&mut self, buffer: Resource<Buffer>) -> Result<String> {
        Ok(self.table.get(&buffer)?.label.clone())
    }

    fn set_label(&mut self, buffer: Resource<Buffer>, label: String) -> Result<()> {
        self.table.get_mut(&buffer)?.label = label;
        Ok(())
    }

    fn drop(&mut self, buffer: Resource<Buffer>) -> Result<()> {
        self.table.delete(buffer)?;
        Ok(())
    }
}

impl<T: ContextView> HostGpuBufferWithStore<T> for HasContext {
    async fn map_async(
        accessor: &Accessor<T, Self>,
        buffer: Resource<Buffer>,
        mode: GpuMapMode,
        offset: Option<u64>,
        size: Option<u64>,
    ) -> Result<Result<(), MapAsyncError>> {
        accessor.with(|mut access| {
            let buffer = access.get().table.get_mut(&buffer)?;
            if mode.contains(GpuMapMode::READ) {
                return Ok(Err(MapAsyncError {
                    kind: MapAsyncErrorKind::OperationError,
                    message: "GPU readback is unavailable to Wasm plugins".into(),
                }));
            }
            let result = match &mut buffer.storage {
                BufferStorage::Upload(upload)
                    if mode == GpuMapMode::WRITE
                        && !buffer.destroyed
                        && !buffer
                            .device
                            .as_ref()
                            .is_some_and(LogicalDevice::is_destroyed) =>
                {
                    upload.map_write(offset.unwrap_or_default(), size)
                }
                _ => Err(format_err!("buffer cannot be mapped for this access")),
            };
            Ok(result.map_err(|error| MapAsyncError {
                kind: MapAsyncErrorKind::OperationError,
                message: error.to_string(),
            }))
        })
    }
}

impl HostGpuQueue for Context<'_> {
    fn submit(
        &mut self,
        queue: Resource<Queue>,
        buffers: Vec<Resource<crate::Command>>,
    ) -> Result<()> {
        let device = self.table.get(&queue)?.device.clone();
        self.frame.submit(&device, &buffers, self.table)
    }

    fn write_buffer_with_copy(
        &mut self,
        queue: Resource<Queue>,
        buffer: Resource<Buffer>,
        offset: u64,
        data: Vec<u8>,
        data_offset: Option<u64>,
        size: Option<u64>,
    ) -> Result<Result<(), WriteBufferError>> {
        let device = &self.table.get(&queue)?.device;
        let buffer = self.table.get(&buffer)?;
        let result = (|| {
            ensure!(
                !buffer.mapped() && buffer.usage.contains(GpuBufferUsage::COPY_DST),
                "invalid queue write destination"
            );
            let target = buffer.native(device)?;
            let start = data_offset.unwrap_or_default();
            let bytes = data.len() as u64;
            ensure!(start <= bytes, "queue write starts outside source data");
            let length = size.unwrap_or(bytes - start);
            let alignment = wgpu::COPY_BUFFER_ALIGNMENT;
            ensure!(
                length <= bytes - start && length.is_multiple_of(alignment),
                "invalid queue write size"
            );
            ensure!(
                offset.is_multiple_of(alignment)
                    && offset <= target.size()
                    && length <= target.size() - offset,
                "invalid queue write offset or end"
            );
            if length > 0 {
                self.frame.charge_upload(length)?;
                let staging = self
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: None,
                        contents: &data[start as usize..(start + length) as usize],
                        usage: wgpu::BufferUsages::COPY_SRC,
                    });
                let mut encoder = self.device.create_command_encoder(&Default::default());
                encoder.copy_buffer_to_buffer(&staging, 0, target, offset, Some(length));
                self.frame.upload(encoder.finish())?;
            }
            Ok::<(), wasmtime::Error>(())
        })();
        Ok(result.map_err(|error| WriteBufferError {
            kind: WriteBufferErrorKind::OperationError,
            message: error.to_string(),
        }))
    }

    fn write_texture_with_copy(
        &mut self,
        queue: Resource<Queue>,
        destination: GpuTexelCopyTextureInfo,
        data: Vec<u8>,
        layout: GpuTexelCopyBufferLayout,
        size: GpuExtent3D,
    ) -> Result<()> {
        let device = &self.table.get(&queue)?.device;
        let texture = self.table.get(&destination.texture)?.native(device)?;
        let command = crate::texture_upload::record(
            self.device,
            self.frame,
            texture,
            destination,
            &data,
            layout,
            size,
        )?;
        if let Some(command) = command {
            self.frame.upload(command)?;
        }
        Ok(())
    }

    fn label(&mut self, queue: Resource<Queue>) -> Result<String> {
        Ok(self.table.get(&queue)?.label.clone())
    }

    fn set_label(&mut self, queue: Resource<Queue>, label: String) -> Result<()> {
        self.table.get_mut(&queue)?.label = label;
        Ok(())
    }

    fn drop(&mut self, queue: Resource<Queue>) -> Result<()> {
        self.table.delete(queue)?;
        Ok(())
    }
}

impl<T: ContextView> HostGpuQueueWithStore<T> for HasContext {
    async fn on_submitted_work_done(
        accessor: &Accessor<T, Self>,
        queue: Resource<Queue>,
    ) -> Result<()> {
        accessor.with(|mut access| {
            access.get().table.get(&queue)?;
            Ok(())
        })
    }
}

fn mapped_range_error(error: wasmtime::Error) -> GetMappedRangeError {
    GetMappedRangeError {
        kind: GetMappedRangeErrorKind::OperationError,
        message: error.to_string(),
    }
}

macro_rules! buffer_usage {
    ($($flag:ident),* $(,)?) => {
        fn native_usage(usage: GpuBufferUsage) -> wgpu::BufferUsages {
            let mut result = wgpu::BufferUsages::empty();
            $(result.set(wgpu::BufferUsages::$flag, usage.contains(GpuBufferUsage::$flag));)*
            result
        }

        fn guest_usage(usage: wgpu::BufferUsages) -> GpuBufferUsage {
            let mut result = GpuBufferUsage::empty();
            $(if usage.contains(wgpu::BufferUsages::$flag) { result |= GpuBufferUsage::$flag; })*
            result
        }
    };
}

buffer_usage!(
    MAP_READ,
    MAP_WRITE,
    COPY_SRC,
    COPY_DST,
    INDEX,
    VERTEX,
    UNIFORM,
    STORAGE,
    INDIRECT,
    QUERY_RESOLVE
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DeviceMonitor, Encoder};

    struct TestStore {
        device: wgpu::Device,
        frame: Frame,
        table: ResourceTable,
        monitor: DeviceMonitor,
    }

    impl ContextView for TestStore {
        fn webgpu_context(&mut self) -> Context<'_> {
            Context {
                device: &self.device,
                monitor: &self.monitor,
                frame: &mut self.frame,
                table: &mut self.table,
            }
        }
    }

    #[test]
    fn virtual_completion_allows_another_write_mapping_without_gpu_readback() -> Result<()> {
        let (device, real_queue) = wgpu::Device::noop(&Default::default());
        let limits = device.limits();
        let logical =
            LogicalDevice::request(device.features(), &limits, wgpu::Features::empty(), &limits)
                .expect("device supports its own limits");
        let mut table = ResourceTable::new();
        let queue = table.push(Queue::new(logical.clone(), String::new()))?;
        let buffer = table.push(Buffer::new(
            &device,
            logical.clone(),
            GpuBufferDescriptor {
                label: None,
                size: 16,
                usage: GpuBufferUsage::MAP_WRITE | GpuBufferUsage::COPY_SRC,
                mapped_at_creation: None,
            },
        )?)?;
        let readable = table.push(Buffer::new(
            &device,
            logical.clone(),
            GpuBufferDescriptor {
                label: None,
                size: 16,
                usage: GpuBufferUsage::MAP_READ | GpuBufferUsage::COPY_DST,
                mapped_at_creation: None,
            },
        )?)?;
        let encoder = table.push(Encoder::new(&device, logical, String::new())?)?;
        let mut config = wasmtime::Config::new();
        config.wasm_component_model_async(true);
        let engine = wasmtime::Engine::new(&config)?;
        let mut store = wasmtime::Store::new(
            &engine,
            TestStore {
                device,
                frame: Frame::default(),
                table,
                monitor: DeviceMonitor::default(),
            },
        );

        futures::executor::block_on(store.run_concurrent(async |accessor| -> Result<()> {
            let context = accessor.with_getter::<HasContext>(TestStore::webgpu_context);
            context.with(|mut access| -> Result<()> {
                let mut context = access.get();
                context.copy_buffer_to_buffer(
                    Resource::new_borrow(encoder.rep()),
                    Resource::new_borrow(buffer.rep()),
                    None,
                    Resource::new_borrow(readable.rep()),
                    None,
                    Some(16),
                )?;
                let command = HostGpuCommandEncoder::finish(
                    &mut context,
                    Resource::new_borrow(encoder.rep()),
                    None,
                )?;
                context.submit(Resource::new_borrow(queue.rep()), vec![command])
            })?;
            HasContext::on_submitted_work_done(&context, Resource::new_borrow(queue.rep())).await?;
            let read = HasContext::map_async(
                &context,
                Resource::new_borrow(readable.rep()),
                GpuMapMode::READ,
                None,
                None,
            )
            .await?;
            assert!(read.is_err());
            HasContext::map_async(
                &context,
                Resource::new_borrow(buffer.rep()),
                GpuMapMode::WRITE,
                None,
                None,
            )
            .await??;
            context.with(|mut access| -> Result<()> {
                let mut context = access.get();
                context.get_mapped_range_set_with_copy(
                    Resource::new_borrow(buffer.rep()),
                    vec![7; 4],
                    None,
                    None,
                )??;
                context.unmap(Resource::new_borrow(buffer.rep()))??;
                Ok(())
            })
        }))??;

        let commands = store.data_mut().frame.take_commands();
        assert_eq!(commands.len(), 2);
        real_queue.submit(commands);
        Ok(())
    }
}
