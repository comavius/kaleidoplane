//! Linux Vulkan preview transport for an independent renderer device.

use std::sync::Arc;

use wgpu::hal::{api::Vulkan, vulkan as hal};
use wgpu_renderer as wgpu;

use super::{
    linux::{SharedImage, SyncToken, enqueue_wait, export_image, required_extensions, signal},
    vulkan::{self, Adapter, AdapterId, Error, Image, vk},
};

/// Owns a dedicated exportable image. Each reuse waits for the viewer to release it.
pub(super) struct PreviewWriter {
    image: Arc<Image>,
    staging: wgpu::Texture,
    device: wgpu::Device,
    queue: wgpu::Queue,
    first: bool,
}

/// Opens a wgpu 30 device for the session, with sharing extensions when needed.
pub(super) async fn open_device(
    adapter: Option<AdapterId>,
) -> kaleido_core::renderer::RenderResult<(wgpu::Device, wgpu::Queue)> {
    if let Some(id) = adapter {
        return Ok(open_vulkan_device(id).await?);
    }

    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle().with_env());
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions::default())
        .await?;
    Ok(adapter
        .request_device(&wgpu::DeviceDescriptor::default())
        .await?)
}

async fn open_vulkan_device(id: AdapterId) -> Result<(wgpu::Device, wgpu::Queue), Error> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = instance
        .enumerate_adapters(wgpu::Backends::VULKAN)
        .await
        .into_iter()
        .find(|adapter| {
            // SAFETY: the read-only HAL guard is retained during the UUID query.
            unsafe { adapter.as_hal::<Vulkan>() }.is_some_and(|hal| {
                unsafe {
                    Adapter::new(
                        hal.shared_instance().raw_instance(),
                        hal.raw_physical_device(),
                    )
                }
                .id()
                    == id
            })
        })
        .ok_or(Error::WrongAdapter)?;
    let descriptor = wgpu::DeviceDescriptor::default();
    let device = {
        // SAFETY: use this HAL adapter's required features and extensions to open its queue.
        let hal = unsafe { adapter.as_hal::<Vulkan>() }.ok_or(Error::WrongAdapter)?;
        let native = unsafe {
            Adapter::new(
                hal.shared_instance().raw_instance(),
                hal.raw_physical_device(),
            )
        };
        let extensions = required_extensions(
            &native,
            hal.required_device_extensions(descriptor.required_features),
        )?;
        let mut features = hal.physical_device_features(&extensions, descriptor.required_features);
        let queue = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(0)
            .queue_priorities(&[1.0])];
        let names: Vec<_> = extensions.iter().map(|name| name.as_ptr()).collect();
        let info = features.add_to_device_create(
            vk::DeviceCreateInfo::default()
                .queue_create_infos(&queue)
                .enabled_extension_names(&names),
        );
        let raw = unsafe { native.create_device(&info) }?;
        unsafe {
            hal.device_from_raw(
                raw,
                None,
                &extensions,
                descriptor.required_features,
                &descriptor.required_limits,
                &descriptor.memory_hints,
                0,
                0,
            )
        }
        .map_err(|error| Error::Wgpu(error.to_string()))?
    };
    // SAFETY: the device was opened on this adapter using the same descriptor.
    unsafe { adapter.create_device_from_hal(device, &descriptor) }
        .map_err(|error| Error::Wgpu(error.to_string()))
}

impl PreviewWriter {
    pub(super) fn open(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [u32; 2],
    ) -> Result<(Self, SharedImage), Error> {
        // SAFETY: the worker opens this device with the required FD extensions.
        let hal = unsafe { device.as_hal::<Vulkan>() }.ok_or(Error::WrongAdapter)?;
        let (image, handle) = export_image(&native(&hal), size)?;
        let [width, height] = size;
        let staging = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("preview transfer image"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Ok((
            Self {
                image,
                staging,
                device: device.clone(),
                queue: queue.clone(),
                first: true,
            },
            handle,
        ))
    }

    /// # Safety
    /// After the first frame, `released` must be the viewer's release semaphore for this image.
    /// The texture must come from the writer's device, and submissions to its queue
    /// must be serialized with this call.
    pub(super) unsafe fn publish(
        &mut self,
        texture: &wgpu::Texture,
        released: Option<SyncToken>,
    ) -> Result<SyncToken, Error> {
        if texture.size() != self.staging.size()
            || texture.format() != self.staging.format()
            || texture.sample_count() != 1
            || !texture.usage().contains(wgpu::TextureUsages::COPY_SRC)
        {
            return Err(Error::Unsupported(
                "preview output must be a matching RGBA8 copy source",
            ));
        }
        if self.first == released.is_some() {
            return Err(Error::Unsupported(
                "preview ownership requires a release from the previous reader",
            ));
        }

        let mut prepare = self.device.create_command_encoder(&Default::default());
        prepare.copy_texture_to_texture(
            texture.as_image_copy(),
            self.staging.as_image_copy(),
            self.staging.size(),
        );
        prepare.transition_resources(
            std::iter::empty(),
            [wgpu::TextureTransition {
                texture: &self.staging,
                selector: None,
                state: wgpu::TextureUses::COPY_SRC,
            }]
            .into_iter(),
        );
        let mut publish = self.device.create_command_encoder(&Default::default());
        let (wait, signal) = {
            // SAFETY: the private staging texture and external image belong to this queue's device.
            let hal = unsafe { self.device.as_hal::<Vulkan>() }.ok_or(Error::WrongAdapter)?;
            let native = native(&hal);
            let source = unsafe {
                self.staging
                    .as_hal::<Vulkan>()
                    .expect("Vulkan staging texture")
                    .raw_handle()
            };
            unsafe {
                publish.as_hal_mut::<Vulkan, _, _>(|encoder| {
                    native.write_image(
                        encoder.expect("Vulkan command encoder").raw_handle(),
                        source,
                        &self.image,
                        self.first,
                    );
                });
            }
            let signal = signal(&native)?;
            let wait = released
                .map(|fd| unsafe { enqueue_wait(&native, fd) })
                .transpose()?;
            let raw_queue = unsafe { self.queue.as_hal::<Vulkan>() }.expect("Vulkan queue");
            raw_queue.add_signal_semaphore(signal.raw, None);
            (wait, signal)
        };
        self.queue.submit([prepare.finish(), publish.finish()]);
        self.first = false;
        // SAFETY: submit registered the signal. Retain native resources until submission completion,
        // even if exporting the FD fails.
        let fd = unsafe { signal.export() };
        let image = self.image.clone();
        let staging = self.staging.clone();
        self.queue
            .on_submitted_work_done(move || drop((wait, signal, image, staging)));
        fd
    }
}

impl Drop for PreviewWriter {
    fn drop(&mut self) {
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }
}

fn native(device: &hal::Device) -> vulkan::Device<'_> {
    // SAFETY: all native handles are borrowed from the live wgpu Vulkan device.
    unsafe {
        vulkan::Device::new(
            device.raw_device(),
            device.shared_instance().raw_instance(),
            device.raw_physical_device(),
            device.raw_queue(),
            device.queue_family_index(),
        )
    }
}
