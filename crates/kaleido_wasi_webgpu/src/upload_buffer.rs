use std::ops::Range;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use wasmtime::{Result, ensure, format_err};
use wgpu::{Buffer, BufferDescriptor, BufferUsages, CommandBuffer, Device, util::DeviceExt};

/// A WebGPU MAP_WRITE buffer backed by CPU bytes and a separate GPU buffer.
///
/// The host records the command returned by `unmap` after older uses of the
/// GPU buffer and before later uses. The command owns its staging allocation,
/// so a new mapping can reuse the CPU bytes without changing older uploads.
pub struct UploadBuffer {
    device: Device,
    buffer: Buffer,
    usage: BufferUsages,
    contents: Vec<u8>,
    mapped: Option<Range<usize>>,
    mapping: Arc<AtomicBool>,
}

impl UploadBuffer {
    pub fn new(device: &Device, descriptor: &BufferDescriptor<'_>) -> Result<Self> {
        let allowed = BufferUsages::MAP_WRITE | BufferUsages::COPY_SRC;
        ensure!(
            descriptor.mapped_at_creation || descriptor.usage.contains(BufferUsages::MAP_WRITE),
            "an upload buffer must have a write mapping"
        );
        ensure!(
            !descriptor.usage.contains(BufferUsages::MAP_WRITE)
                || allowed.contains(descriptor.usage),
            "MAP_WRITE may only be combined with COPY_SRC"
        );
        ensure!(
            !descriptor.mapped_at_creation
                || descriptor.size.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT),
            "mapped buffer size must be aligned to COPY_BUFFER_ALIGNMENT"
        );
        ensure!(
            descriptor.size <= device.limits().max_buffer_size,
            "upload buffer exceeds the GPU buffer size limit"
        );
        let size = usize::try_from(descriptor.size)
            .map_err(|_| format_err!("upload buffer exceeds the host address space"))?;
        let mut contents = Vec::new();
        contents
            .try_reserve_exact(size)
            .map_err(wasmtime::Error::from)?;
        contents.resize(size, 0);
        let buffer = device.create_buffer(&BufferDescriptor {
            usage: descriptor.usage.difference(BufferUsages::MAP_WRITE) | BufferUsages::COPY_DST,
            mapped_at_creation: false,
            ..*descriptor
        });
        Ok(Self {
            device: device.clone(),
            buffer,
            usage: descriptor.usage,
            contents,
            mapped: descriptor.mapped_at_creation.then_some(0..size),
            mapping: Arc::new(AtomicBool::new(descriptor.mapped_at_creation)),
        })
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub fn is_mapped(&self) -> bool {
        self.mapped.is_some()
    }

    pub fn map_write(&mut self, offset: u64, size: Option<u64>) -> Result<()> {
        ensure!(
            self.usage.contains(BufferUsages::MAP_WRITE),
            "buffer has no MAP_WRITE usage"
        );
        ensure!(self.mapped.is_none(), "buffer is already mapped");
        self.mapped = Some(checked_range(self.buffer.size(), offset, size)?);
        self.mapping.store(true, Ordering::Relaxed);
        Ok(())
    }

    pub fn mapped_bytes(&self, offset: u64, size: Option<u64>) -> Result<&[u8]> {
        Ok(&self.contents[self.mapped_range(offset, size)?])
    }

    pub fn mapped_bytes_mut(&mut self, offset: u64, size: Option<u64>) -> Result<&mut [u8]> {
        let range = self.mapped_range(offset, size)?;
        Ok(&mut self.contents[range])
    }

    pub(crate) fn cancel_mapping(&mut self) {
        self.mapped = None;
        self.mapping.store(false, Ordering::Relaxed);
    }

    pub(crate) fn mapping(&self) -> Arc<AtomicBool> {
        self.mapping.clone()
    }

    pub(crate) fn mapped_size(&self) -> u64 {
        self.mapped.as_ref().map_or(0, |range| range.len() as u64)
    }

    pub fn unmap(&mut self) -> Option<CommandBuffer> {
        let range = self.mapped.take()?;
        self.mapping.store(false, Ordering::Relaxed);
        if range.is_empty() {
            return None;
        }

        let staging = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: &self.contents[range.clone()],
                usage: BufferUsages::COPY_SRC,
            });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(
            &staging,
            0,
            &self.buffer,
            range.start as u64,
            Some(range.len() as u64),
        );
        Some(encoder.finish())
    }

    fn mapped_range(&self, offset: u64, size: Option<u64>) -> Result<Range<usize>> {
        let mapped = self
            .mapped
            .as_ref()
            .ok_or_else(|| format_err!("buffer is not mapped"))?;
        let range = checked_range(self.buffer.size(), offset, size)?;
        ensure!(
            range.start >= mapped.start && range.end <= mapped.end,
            "requested range is outside the mapping"
        );
        Ok(range)
    }
}

fn checked_range(buffer_size: u64, offset: u64, size: Option<u64>) -> Result<Range<usize>> {
    ensure!(
        offset <= buffer_size && offset.is_multiple_of(wgpu::MAP_ALIGNMENT),
        "mapping offset is invalid"
    );
    let size = size.unwrap_or(buffer_size - offset);
    ensure!(
        size <= buffer_size - offset && size.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT),
        "mapping size is invalid"
    );
    Ok(usize::try_from(offset)?..usize::try_from(offset + size)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_mapping_can_be_reused_before_upload_submission() -> Result<()> {
        let (device, queue) = Device::noop(&Default::default());
        let mut buffer = UploadBuffer::new(
            &device,
            &BufferDescriptor {
                label: None,
                size: 16,
                usage: BufferUsages::MAP_WRITE | BufferUsages::COPY_SRC,
                mapped_at_creation: true,
            },
        )?;

        buffer
            .mapped_bytes_mut(0, Some(8))?
            .copy_from_slice(&[1; 8]);
        let first_upload = buffer.unmap().expect("nonempty initial upload");

        buffer.map_write(8, Some(8))?;
        assert!(buffer.mapped_bytes_mut(0, Some(8)).is_err());
        buffer
            .mapped_bytes_mut(8, Some(8))?
            .copy_from_slice(&[2; 8]);
        let second_upload = buffer.unmap().expect("nonempty second upload");
        assert!(!buffer.is_mapped());

        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        queue.submit([first_upload, second_upload]);
        device.poll(wgpu::PollType::wait_indefinitely())?;
        let error = std::future::Future::poll(
            std::pin::pin!(scope.pop()).as_mut(),
            &mut std::task::Context::from_waker(std::task::Waker::noop()),
        );
        assert!(matches!(error, std::task::Poll::Ready(None)), "{error:?}");
        Ok(())
    }

    #[test]
    #[ignore = "requires a wgpu adapter"]
    fn remapping_preserves_previous_upload_data() -> Result<()> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = futures::executor::block_on(instance.request_adapter(&Default::default()))?;
        let (device, queue) =
            futures::executor::block_on(adapter.request_device(&Default::default()))?;
        let mut upload = UploadBuffer::new(
            &device,
            &BufferDescriptor {
                label: None,
                size: 8,
                usage: BufferUsages::MAP_WRITE | BufferUsages::COPY_SRC,
                mapped_at_creation: true,
            },
        )?;
        let result = device.create_buffer(&BufferDescriptor {
            label: None,
            size: 16,
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let copy = |from: &UploadBuffer, destination| {
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.copy_buffer_to_buffer(from.buffer(), 0, &result, destination, Some(8));
            encoder.finish()
        };
        upload.mapped_bytes_mut(0, None)?.copy_from_slice(&[1; 8]);
        let first_upload = upload.unmap().expect("initial upload");
        let first_copy = copy(&upload, 0);
        upload.map_write(0, None)?;
        upload.mapped_bytes_mut(0, None)?.copy_from_slice(&[2; 8]);
        let second_upload = upload.unmap().expect("second upload");
        let second_copy = copy(&upload, 8);
        queue.submit([first_upload, first_copy, second_upload, second_copy]);

        let (sent, mapped) = std::sync::mpsc::channel();
        let slice = result.slice(..);
        slice.map_async(wgpu::MapMode::Read, move |status| {
            let _ = sent.send(status);
        });
        device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(std::time::Duration::from_secs(10)),
        })?;
        mapped.recv_timeout(std::time::Duration::from_secs(10))??;
        let bytes = slice.get_mapped_range()?;
        assert_eq!(&bytes[..8], &[1; 8]);
        assert_eq!(&bytes[8..], &[2; 8]);
        Ok(())
    }
}
