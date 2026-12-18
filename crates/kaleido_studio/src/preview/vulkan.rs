//! Vulkan image copies, layout transitions, and queue-family ownership transfers.

pub use ash::vk;
use vk::{AccessFlags, ImageLayout, PipelineStageFlags};

pub(super) const FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;
pub(super) const USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::TRANSFER_SRC.as_raw() | vk::ImageUsageFlags::TRANSFER_DST.as_raw(),
);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Vulkan operation failed: {0}")]
    Vulkan(#[from] vk::Result),
    #[error("{0}")]
    Unsupported(&'static str),
    #[error("no Vulkan adapter matches the preview device")]
    WrongAdapter,
    #[error("could not initialize Vulkan through wgpu: {0}")]
    Wgpu(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct AdapterId {
    device: [u8; vk::UUID_SIZE],
    driver: [u8; vk::UUID_SIZE],
}

fn extent(size: [u32; 2]) -> vk::Extent3D {
    vk::Extent3D {
        width: size[0],
        height: size[1],
        depth: 1,
    }
}

pub struct Adapter<'a> {
    pub(super) instance: &'a ash::Instance,
    pub(super) physical: vk::PhysicalDevice,
}

impl<'a> Adapter<'a> {
    /// # Safety
    /// The physical device must belong to the given live instance.
    pub unsafe fn new(instance: &'a ash::Instance, physical: vk::PhysicalDevice) -> Self {
        Self { instance, physical }
    }

    pub fn id(&self) -> AdapterId {
        let mut id = vk::PhysicalDeviceIDProperties::default();
        let mut props = vk::PhysicalDeviceProperties2::default().push_next(&mut id);
        // SAFETY: the constructor requires matching handles.
        unsafe {
            self.instance
                .get_physical_device_properties2(self.physical, &mut props)
        };
        AdapterId {
            device: id.device_uuid,
            driver: id.driver_uuid,
        }
    }

    /// # Safety
    /// The descriptor must enable all features and extensions required by the HAL adapter.
    pub unsafe fn create_device(
        &self,
        info: &vk::DeviceCreateInfo<'_>,
    ) -> Result<ash::Device, Error> {
        Ok(unsafe { self.instance.create_device(self.physical, info, None) }?)
    }
}

/// A Vulkan image and its dedicated allocation on one device.
pub struct Image {
    pub(super) device: ash::Device,
    pub(super) raw: vk::Image,
    pub(super) memory: vk::DeviceMemory,
    size: [u32; 2],
}

impl Drop for Image {
    fn drop(&mut self) {
        // SAFETY: the queue owner keeps the image alive through the last submitted copy.
        unsafe {
            self.device.destroy_image(self.raw, None);
            self.device.free_memory(self.memory, None);
        }
    }
}

pub struct Device<'a> {
    pub(super) raw: &'a ash::Device,
    pub(super) adapter: Adapter<'a>,
    pub(super) queue: vk::Queue,
    family: u32,
}

impl<'a> Device<'a> {
    /// # Safety
    /// The handles must refer to one live device, and the queue must belong to the given family.
    /// The caller must enable the extensions used by its preview transport.
    /// Images and semaphores created through this wrapper must be dropped before the device.
    pub unsafe fn new(
        raw: &'a ash::Device,
        instance: &'a ash::Instance,
        physical: vk::PhysicalDevice,
        queue: vk::Queue,
        family: u32,
    ) -> Self {
        Self {
            raw,
            adapter: unsafe { Adapter::new(instance, physical) },
            queue,
            family,
        }
    }

    pub(super) fn create_external_image(
        &self,
        size: [u32; 2],
        handle: vk::ExternalMemoryHandleTypeFlags,
    ) -> Result<Image, Error> {
        let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(handle);
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(FORMAT)
            .extent(extent(size))
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(USAGE)
            .push_next(&mut external);
        let raw = unsafe { self.raw.create_image(&info, None) }?;
        Ok(Image {
            device: self.raw.clone(),
            raw,
            memory: vk::DeviceMemory::null(),
            size,
        })
    }

    /// # Safety
    /// Both images must belong to the recording device. The source must be in TRANSFER_SRC_OPTIMAL.
    /// On reuse, this submission must wait for the previous reader's release before acquiring.
    pub unsafe fn write_image(
        &self,
        cmd: vk::CommandBuffer,
        source: vk::Image,
        image: &Image,
        first: bool,
    ) {
        let acquire = if first {
            barrier(image.raw).old_layout(ImageLayout::UNDEFINED)
        } else {
            barrier(image.raw)
                .src_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
                .dst_queue_family_index(self.family)
        };
        unsafe {
            self.acquire(cmd, acquire.dst_access_mask(AccessFlags::TRANSFER_WRITE));
            self.copy(
                cmd,
                source,
                ImageLayout::TRANSFER_SRC_OPTIMAL,
                image.raw,
                ImageLayout::GENERAL,
                image.size,
            );
            self.release(cmd, image.raw, AccessFlags::TRANSFER_WRITE);
        }
    }

    /// # Safety
    /// Both images must belong to the recording device. The destination must be in
    /// TRANSFER_DST_OPTIMAL and the queue must wait for the producer's release.
    pub unsafe fn read_image(&self, cmd: vk::CommandBuffer, image: &Image, target: vk::Image) {
        unsafe {
            self.acquire(
                cmd,
                barrier(image.raw)
                    .src_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
                    .dst_queue_family_index(self.family)
                    .dst_access_mask(AccessFlags::TRANSFER_READ),
            );
            self.copy(
                cmd,
                image.raw,
                ImageLayout::GENERAL,
                target,
                ImageLayout::TRANSFER_DST_OPTIMAL,
                image.size,
            );
            self.release(cmd, image.raw, AccessFlags::TRANSFER_READ);
        }
    }

    unsafe fn acquire(&self, cmd: vk::CommandBuffer, barrier: vk::ImageMemoryBarrier<'_>) {
        unsafe {
            self.raw.cmd_pipeline_barrier(
                cmd,
                PipelineStageFlags::TOP_OF_PIPE,
                PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier],
            );
        }
    }

    unsafe fn release(&self, cmd: vk::CommandBuffer, image: vk::Image, access: AccessFlags) {
        let barrier = barrier(image)
            .src_access_mask(access)
            .src_queue_family_index(self.family)
            .dst_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL);
        unsafe {
            self.raw.cmd_pipeline_barrier(
                cmd,
                PipelineStageFlags::TRANSFER,
                PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier],
            );
        }
    }

    unsafe fn copy(
        &self,
        cmd: vk::CommandBuffer,
        source: vk::Image,
        source_layout: ImageLayout,
        target: vk::Image,
        target_layout: ImageLayout,
        size: [u32; 2],
    ) {
        let region = vk::ImageSubresourceLayers::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .layer_count(1);
        let copy = vk::ImageCopy::default()
            .src_subresource(region)
            .dst_subresource(region)
            .extent(extent(size));
        unsafe {
            self.raw
                .cmd_copy_image(cmd, source, source_layout, target, target_layout, &[copy])
        };
    }
}

fn barrier(image: vk::Image) -> vk::ImageMemoryBarrier<'static> {
    vk::ImageMemoryBarrier::default()
        .image(image)
        .subresource_range(
            vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .level_count(1)
                .layer_count(1),
        )
        .old_layout(ImageLayout::GENERAL)
        .new_layout(ImageLayout::GENERAL)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
}
