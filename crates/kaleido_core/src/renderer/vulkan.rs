//! Platform-independent types for handing off Vulkan images within this process.

use std::any::Any;

/// The Vulkan device and driver UUIDs from `VkPhysicalDeviceIDProperties`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterId {
    device: [u8; 16],
    driver: [u8; 16],
}

impl AdapterId {
    pub const fn new(device: [u8; 16], driver: [u8; 16]) -> Self {
        Self { device, driver }
    }
}

/// A Vulkan image descriptor that owns an export from a platform transport.
pub struct SharedImage {
    size: [u32; 2],
    adapter: AdapterId,
    payload: Box<dyn Any + Send + Sync>,
}

impl SharedImage {
    /// Wraps the transport's owned external memory payload and image metadata.
    pub fn new(size: [u32; 2], adapter: AdapterId, payload: impl Any + Send + Sync) -> Self {
        Self {
            size,
            adapter,
            payload: Box::new(payload),
        }
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    pub fn adapter(&self) -> AdapterId {
        self.adapter
    }

    /// Takes the payload if it was exported by the expected transport.
    pub fn into_payload<T: Any + Send + Sync>(self) -> Option<T> {
        self.payload.downcast::<T>().ok().map(|payload| *payload)
    }
}

/// An owned Vulkan synchronization payload for a single image handoff.
pub struct SyncToken(Box<dyn Any + Send + Sync>);

impl SyncToken {
    pub fn new(payload: impl Any + Send + Sync) -> Self {
        Self(Box::new(payload))
    }

    /// Takes the payload if it was exported by the expected transport.
    pub fn into_payload<T: Any + Send + Sync>(self) -> Option<T> {
        self.0.downcast::<T>().ok().map(|payload| *payload)
    }
}
