use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use crate::webgpu::{RequestDeviceError, RequestDeviceErrorKind};

/// The capabilities and lifetime of one guest device using the renderer's GPU.
#[derive(Clone, Debug)]
pub struct LogicalDevice(Arc<DeviceState>);

#[derive(Debug)]
struct DeviceState {
    features: wgpu::Features,
    limits: wgpu::Limits,
    destroyed: AtomicBool,
}

impl LogicalDevice {
    pub fn request(
        adapter_features: wgpu::Features,
        adapter_limits: &wgpu::Limits,
        required_features: wgpu::Features,
        required_limits: &wgpu::Limits,
    ) -> Result<Self, RequestDeviceError> {
        if !adapter_features.contains(required_features) {
            return Err(RequestDeviceError {
                kind: RequestDeviceErrorKind::TypeError,
                message: "requested GPU features are unavailable".into(),
            });
        }
        if !required_limits.check_limits(adapter_limits) {
            return Err(RequestDeviceError {
                kind: RequestDeviceErrorKind::OperationError,
                message: "requested GPU limits exceed the shared device capabilities".into(),
            });
        }
        let defaults = wgpu::Limits::defaults().or_worse_values_from(adapter_limits);
        Ok(Self(Arc::new(DeviceState {
            features: required_features,
            limits: defaults.or_better_values_from(required_limits),
            destroyed: AtomicBool::new(false),
        })))
    }

    pub fn features(&self) -> wgpu::Features {
        self.0.features
    }

    pub fn limits(&self) -> &wgpu::Limits {
        &self.0.limits
    }

    pub fn destroy(&self) {
        self.0.destroyed.store(true, Ordering::Relaxed);
    }

    pub fn is_destroyed(&self) -> bool {
        self.0.destroyed.load(Ordering::Relaxed)
    }
}

impl PartialEq for LogicalDevice {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for LogicalDevice {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_devices_keep_separate_features_limits_and_lifetimes() {
        let features = wgpu::Features::TIMESTAMP_QUERY;
        let base = wgpu::Limits::defaults();
        let larger = wgpu::Limits {
            max_buffer_size: base.max_buffer_size * 2,
            ..base.clone()
        };
        let first =
            LogicalDevice::request(features, &larger, wgpu::Features::empty(), &base).unwrap();
        let second = LogicalDevice::request(features, &larger, features, &larger).unwrap();

        assert_ne!(first, second);
        assert!(!first.features().contains(features));
        assert!(second.features().contains(features));
        assert_eq!(first.limits().max_buffer_size, base.max_buffer_size);
        assert_eq!(second.limits().max_buffer_size, larger.max_buffer_size);
        first.destroy();
        assert!(first.is_destroyed());
        assert!(!second.is_destroyed());
    }
}
