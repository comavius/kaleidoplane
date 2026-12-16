//! Vulkan external memory and semaphore transport over Linux file descriptors.

use std::{
    ffi::CStr,
    os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd},
    sync::Arc,
};

use super::vulkan::{Adapter, AdapterId, Device, Error, FORMAT, Image, USAGE, vk};
use vk::{ExternalMemoryFeatureFlags, PipelineStageFlags};

const MEMORY_HANDLE: vk::ExternalMemoryHandleTypeFlags =
    vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD;
const SEMAPHORE_HANDLE: vk::ExternalSemaphoreHandleTypeFlags =
    vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD;
const REQUIRED_EXTENSIONS: [&CStr; 2] = [
    ash::khr::external_memory_fd::NAME,
    ash::khr::external_semaphore_fd::NAME,
];

pub fn extensions_enabled(enabled: &[&CStr]) -> bool {
    REQUIRED_EXTENSIONS
        .iter()
        .all(|extension| enabled.contains(extension))
}

pub fn required_extensions(
    adapter: &Adapter<'_>,
    mut enabled: Vec<&'static CStr>,
) -> Result<Vec<&'static CStr>, Error> {
    let advertised = unsafe {
        adapter
            .instance
            .enumerate_device_extension_properties(adapter.physical)
    }?;
    for name in REQUIRED_EXTENSIONS {
        if !advertised
            .iter()
            .any(|extension| extension.extension_name_as_c_str().ok() == Some(name))
        {
            return Err(Error::Unsupported(
                "Vulkan external memory and semaphore FDs are required",
            ));
        }
        if !enabled.contains(&name) {
            enabled.push(name);
        }
    }

    let semaphore =
        vk::PhysicalDeviceExternalSemaphoreInfo::default().handle_type(SEMAPHORE_HANDLE);
    let mut sem_props = vk::ExternalSemaphoreProperties::default();
    unsafe {
        adapter
            .instance
            .get_physical_device_external_semaphore_properties(
                adapter.physical,
                &semaphore,
                &mut sem_props,
            )
    };
    let features = vk::ExternalSemaphoreFeatureFlags::IMPORTABLE
        | vk::ExternalSemaphoreFeatureFlags::EXPORTABLE;
    if !sem_props.external_semaphore_features.contains(features) {
        return Err(Error::Unsupported(
            "Vulkan SYNC_FD import and export are required",
        ));
    }

    let mut external =
        vk::PhysicalDeviceExternalImageFormatInfo::default().handle_type(MEMORY_HANDLE);
    let info = vk::PhysicalDeviceImageFormatInfo2::default()
        .format(FORMAT)
        .ty(vk::ImageType::TYPE_2D)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(USAGE)
        .push_next(&mut external);
    let mut image = vk::ExternalImageFormatProperties::default();
    let mut props = vk::ImageFormatProperties2::default().push_next(&mut image);
    unsafe {
        adapter
            .instance
            .get_physical_device_image_format_properties2(adapter.physical, &info, &mut props)
    }?;
    if !image
        .external_memory_properties
        .external_memory_features
        .contains(ExternalMemoryFeatureFlags::IMPORTABLE | ExternalMemoryFeatureFlags::EXPORTABLE)
    {
        return Err(Error::Unsupported(
            "Vulkan external RGBA8 images are unavailable",
        ));
    }
    Ok(enabled)
}

pub struct SharedImage {
    fd: OwnedFd,
    allocation_size: u64,
    memory_type: u32,
    size: [u32; 2],
    adapter: AdapterId,
}

impl SharedImage {
    pub fn size(&self) -> [u32; 2] {
        self.size
    }
}

pub fn export_image(
    device: &Device<'_>,
    size: [u32; 2],
) -> Result<(Arc<Image>, SharedImage), Error> {
    let mut image = device.create_external_image(size, MEMORY_HANDLE)?;
    let requirements = unsafe { device.raw.get_image_memory_requirements(image.raw) };
    let properties = unsafe {
        device
            .adapter
            .instance
            .get_physical_device_memory_properties(device.adapter.physical)
    };
    let memory_type = (0..properties.memory_type_count)
        .find(|index| requirements.memory_type_bits & (1 << index) != 0)
        .ok_or(Error::Unsupported("no compatible Vulkan memory type"))?;
    let mut external = vk::ExportMemoryAllocateInfo::default().handle_types(MEMORY_HANDLE);
    let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image.raw);
    let allocation = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size)
        .memory_type_index(memory_type)
        .push_next(&mut external)
        .push_next(&mut dedicated);
    unsafe { allocate_image(&mut image, &allocation, None) }?;

    let loader = ash::khr::external_memory_fd::Device::new(device.adapter.instance, device.raw);
    let info = vk::MemoryGetFdInfoKHR::default()
        .memory(image.memory)
        .handle_type(MEMORY_HANDLE);
    // SAFETY: the exported FD is newly owned by this caller.
    let fd = unsafe { OwnedFd::from_raw_fd(loader.get_memory_fd(&info)?) };
    Ok((
        Arc::new(image),
        SharedImage {
            fd,
            allocation_size: requirements.size,
            memory_type,
            size,
            adapter: device.adapter.id(),
        },
    ))
}

pub fn import_image(device: &Device<'_>, shared: SharedImage) -> Result<Arc<Image>, Error> {
    if device.adapter.id() != shared.adapter {
        return Err(Error::WrongAdapter);
    }
    let mut image = device.create_external_image(shared.size, MEMORY_HANDLE)?;
    let requirements = unsafe { device.raw.get_image_memory_requirements(image.raw) };
    if requirements.size != shared.allocation_size
        || requirements.memory_type_bits & (1 << shared.memory_type) == 0
    {
        return Err(Error::Unsupported(
            "external image allocation is incompatible",
        ));
    }

    let mut external = vk::ImportMemoryFdInfoKHR::default()
        .handle_type(MEMORY_HANDLE)
        .fd(shared.fd.as_raw_fd());
    let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image.raw);
    let allocation = vk::MemoryAllocateInfo::default()
        .allocation_size(shared.allocation_size)
        .memory_type_index(shared.memory_type)
        .push_next(&mut external)
        .push_next(&mut dedicated);
    // SAFETY: the image parameters, allocation and device identifiers match the export.
    unsafe { allocate_image(&mut image, &allocation, Some(shared.fd)) }?;
    Ok(Arc::new(image))
}

pub fn signal(device: &Device<'_>) -> Result<Semaphore, Error> {
    let mut export = vk::ExportSemaphoreCreateInfo::default().handle_types(SEMAPHORE_HANDLE);
    Semaphore::new(
        device,
        &vk::SemaphoreCreateInfo::default().push_next(&mut export),
    )
}

/// # Safety
/// The caller must serialize submits to the raw queue and retain the semaphore until completion.
pub unsafe fn enqueue_wait(device: &Device<'_>, sync: SyncToken) -> Result<Semaphore, Error> {
    let SyncToken(fd) = sync;
    let semaphore = Semaphore::new(device, &vk::SemaphoreCreateInfo::default())?;
    let info = vk::ImportSemaphoreFdInfoKHR::default()
        .semaphore(semaphore.raw)
        .handle_type(SEMAPHORE_HANDLE)
        .flags(vk::SemaphoreImportFlags::TEMPORARY)
        .fd(fd.as_ref().map_or(-1, AsRawFd::as_raw_fd));
    unsafe { semaphore.loader.import_semaphore_fd(&info) }?;
    if let Some(fd) = fd {
        let _ = fd.into_raw_fd();
    }
    let wait = [semaphore.raw];
    let stages = [PipelineStageFlags::ALL_COMMANDS];
    let submit = vk::SubmitInfo::default()
        .wait_semaphores(&wait)
        .wait_dst_stage_mask(&stages);
    unsafe {
        device
            .raw
            .queue_submit(device.queue, &[submit], vk::Fence::null())
    }?;
    Ok(semaphore)
}

unsafe fn allocate_image(
    image: &mut Image,
    allocation: &vk::MemoryAllocateInfo<'_>,
    fd: Option<OwnedFd>,
) -> Result<(), Error> {
    image.memory = unsafe { image.device.allocate_memory(allocation, None) }?;
    if let Some(fd) = fd {
        let _ = fd.into_raw_fd();
    }
    unsafe { image.device.bind_image_memory(image.raw, image.memory, 0) }?;
    Ok(())
}

/// A binary SYNC_FD payload. A missing FD carries the Vulkan already-signaled sentinel.
pub struct SyncToken(Option<OwnedFd>);

pub struct Semaphore {
    device: ash::Device,
    loader: ash::khr::external_semaphore_fd::Device,
    pub raw: vk::Semaphore,
}

impl Semaphore {
    fn new(device: &Device<'_>, info: &vk::SemaphoreCreateInfo<'_>) -> Result<Self, Error> {
        let raw = unsafe { device.raw.create_semaphore(info, None) }?;
        Ok(Self {
            device: device.raw.clone(),
            loader: ash::khr::external_semaphore_fd::Device::new(
                device.adapter.instance,
                device.raw,
            ),
            raw,
        })
    }

    /// # Safety
    /// Export after the signal operation was submitted and before it is waited.
    pub unsafe fn export(&self) -> Result<SyncToken, Error> {
        let info = vk::SemaphoreGetFdInfoKHR::default()
            .semaphore(self.raw)
            .handle_type(SEMAPHORE_HANDLE);
        let fd = unsafe { self.loader.get_semaphore_fd(&info) }?;
        Ok(SyncToken(
            (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) }),
        ))
    }
}

impl Drop for Semaphore {
    fn drop(&mut self) {
        // SAFETY: the owner defers destruction until submissions are complete.
        unsafe { self.device.destroy_semaphore(self.raw, None) };
    }
}
