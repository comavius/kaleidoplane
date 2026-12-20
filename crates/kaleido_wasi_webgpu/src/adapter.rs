use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use wasmtime::Result;
use wasmtime::component::{Accessor, Resource};

use crate::{
    Context, ContextView, Features, HasContext, Limits, LogicalDevice, capabilities, webgpu::*,
};

pub struct Gpu;
pub struct Adapter;
pub struct AdapterInfo(pub(crate) wgpu::AdapterInfo);
pub struct LanguageFeatures(wgpu::WgslLanguageFeatures);
pub struct RequiredLimits(BTreeMap<String, Option<u64>>);
pub struct PipelineConstants(pub(crate) BTreeMap<String, f64>);

#[derive(Clone)]
pub struct GuestDevice {
    pub(crate) device: LogicalDevice,
    pub(crate) label: String,
    pub(crate) queue_label: String,
    pub(crate) events: Arc<crate::host_device::Events>,
}

impl HostGpu for Context<'_> {
    fn get_preferred_canvas_format(&mut self, handle: Resource<Gpu>) -> Result<GpuTextureFormat> {
        self.table.get(&handle)?;
        Ok(if cfg!(target_os = "android") {
            GpuTextureFormat::Rgba8unorm
        } else {
            GpuTextureFormat::Bgra8unorm
        })
    }

    fn wgsl_language_features(
        &mut self,
        handle: Resource<Gpu>,
    ) -> Result<Resource<LanguageFeatures>> {
        self.table.get(&handle)?;
        static FEATURES: OnceLock<wgpu::WgslLanguageFeatures> = OnceLock::new();
        let features = FEATURES.get_or_init(|| {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends: wgpu::Backends::empty(),
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            });
            instance.wgsl_language_features()
        });
        Ok(self.table.push(LanguageFeatures(features.clone()))?)
    }

    fn drop(&mut self, handle: Resource<Gpu>) -> Result<()> {
        self.table.delete(handle)?;
        Ok(())
    }
}

impl<T: ContextView> HostGpuWithStore<T> for HasContext {
    async fn request_adapter(
        accessor: &Accessor<T, Self>,
        handle: Resource<Gpu>,
        options: Option<GpuRequestAdapterOptions>,
    ) -> Result<Option<Resource<Adapter>>> {
        accessor.with(|mut access| {
            let context = access.get();
            context.table.get(&handle)?;
            if options.is_some_and(|o| {
                o.force_fallback_adapter.unwrap_or_default()
                    && context.device.adapter_info().device_type != wgpu::DeviceType::Cpu
            }) {
                return Ok(None);
            }
            Ok(Some(context.table.push(Adapter)?))
        })
    }
}

impl HostGpuAdapter for Context<'_> {
    fn features(&mut self, adapter: Resource<Adapter>) -> Result<Resource<Features>> {
        self.table.get(&adapter)?;
        Ok(self.table.push(Features(self.device.features()))?)
    }

    fn limits(&mut self, adapter: Resource<Adapter>) -> Result<Resource<Limits>> {
        self.table.get(&adapter)?;
        Ok(self.table.push(Limits(self.device.limits()))?)
    }

    fn info(&mut self, adapter: Resource<Adapter>) -> Result<Resource<AdapterInfo>> {
        self.table.get(&adapter)?;
        Ok(self.table.push(AdapterInfo(self.device.adapter_info()))?)
    }

    fn drop(&mut self, adapter: Resource<Adapter>) -> Result<()> {
        self.table.delete(adapter)?;
        Ok(())
    }
}

impl<T: ContextView> HostGpuAdapterWithStore<T> for HasContext {
    async fn request_device(
        accessor: &Accessor<T, Self>,
        adapter: Resource<Adapter>,
        descriptor: Option<GpuDeviceDescriptor>,
    ) -> Result<std::result::Result<Resource<GuestDevice>, RequestDeviceError>> {
        accessor.with(|mut access| {
            let context = access.get();
            context.table.get(&adapter)?;
            let adapter_limits = context.device.limits();
            let mut limits = wgpu::Limits::defaults().or_worse_values_from(&adapter_limits);
            let descriptor = descriptor.unwrap_or(GpuDeviceDescriptor {
                required_features: None,
                required_limits: None,
                default_queue: None,
                label: None,
            });
            if let Some(requested_limits) = descriptor.required_limits {
                for (name, value) in &context.table.get(&requested_limits)?.0 {
                    if let Some(value) = value
                        && let Err(error) = capabilities::parse_limit(&mut limits, name, *value)
                    {
                        return Ok(Err(error));
                    }
                }
            }
            let mut features = wgpu::Features::empty();
            for feature in descriptor.required_features.unwrap_or_default() {
                let Some(flag) = capabilities::feature_flag(feature) else {
                    return Ok(Err(RequestDeviceError {
                        kind: RequestDeviceErrorKind::TypeError,
                        message: format!("GPU feature {feature:?} is unavailable"),
                    }));
                };
                features |= flag;
            }
            let device = match LogicalDevice::request(
                context.device.features(),
                &adapter_limits,
                features,
                &limits,
            ) {
                Ok(device) => device,
                Err(error) => return Ok(Err(error)),
            };
            let events = Arc::default();
            context.monitor.register(&events);
            Ok(Ok(context.table.push(GuestDevice {
                device,
                label: descriptor.label.unwrap_or_default(),
                queue_label: descriptor
                    .default_queue
                    .and_then(|queue| queue.label)
                    .unwrap_or_default(),
                events,
            })?))
        })
    }
}

impl HostGpuAdapterInfo for Context<'_> {
    fn vendor(&mut self, info: Resource<AdapterInfo>) -> Result<String> {
        Ok(format!("{:x}", self.table.get(&info)?.0.vendor))
    }

    fn architecture(&mut self, info: Resource<AdapterInfo>) -> Result<String> {
        self.table.get(&info)?;
        Ok(String::new())
    }

    fn device(&mut self, info: Resource<AdapterInfo>) -> Result<String> {
        Ok(format!("{:x}", self.table.get(&info)?.0.device))
    }

    fn description(&mut self, info: Resource<AdapterInfo>) -> Result<String> {
        Ok(self.table.get(&info)?.0.name.clone())
    }

    fn subgroup_min_size(&mut self, info: Resource<AdapterInfo>) -> Result<u32> {
        Ok(self.table.get(&info)?.0.subgroup_min_size)
    }

    fn subgroup_max_size(&mut self, info: Resource<AdapterInfo>) -> Result<u32> {
        Ok(self.table.get(&info)?.0.subgroup_max_size)
    }

    fn is_fallback_adapter(&mut self, info: Resource<AdapterInfo>) -> Result<bool> {
        Ok(self.table.get(&info)?.0.device_type == wgpu::DeviceType::Cpu)
    }

    fn drop(&mut self, info: Resource<AdapterInfo>) -> Result<()> {
        self.table.delete(info)?;
        Ok(())
    }
}

impl HostWgslLanguageFeatures for Context<'_> {
    fn has(&mut self, features: Resource<LanguageFeatures>, name: String) -> Result<bool> {
        use wgpu::WgslLanguageFeatures as F;
        let available = &self.table.get(&features)?.0;
        let flag = match name.as_str() {
            "readonly_and_readwrite_storage_textures" => F::ReadOnlyAndReadWriteStorageTextures,
            "packed_4x8_integer_dot_product" => F::Packed4x8IntegerDotProduct,
            "unrestricted_pointer_parameters" => F::UnrestrictedPointerParameters,
            "pointer_composite_access" => F::PointerCompositeAccess,
            _ => return Ok(false),
        };
        Ok(available.contains(flag))
    }

    fn drop(&mut self, features: Resource<LanguageFeatures>) -> Result<()> {
        self.table.delete(features)?;
        Ok(())
    }
}

macro_rules! ordered_record {
    ($trait:ident, $record:ident, $value:ty) => {
        impl $trait for Context<'_> {
            fn new(&mut self) -> Result<Resource<$record>> {
                Ok(self.table.push($record(BTreeMap::new()))?)
            }

            fn add(&mut self, handle: Resource<$record>, key: String, value: $value) -> Result<()> {
                self.table.get_mut(&handle)?.0.insert(key, value);
                Ok(())
            }

            fn get(&mut self, handle: Resource<$record>, key: String) -> Result<Option<$value>> {
                Ok(self.table.get(&handle)?.0.get(&key).copied())
            }

            fn has(&mut self, handle: Resource<$record>, key: String) -> Result<bool> {
                Ok(self.table.get(&handle)?.0.contains_key(&key))
            }

            fn remove(&mut self, handle: Resource<$record>, key: String) -> Result<()> {
                self.table.get_mut(&handle)?.0.remove(&key);
                Ok(())
            }

            fn keys(&mut self, handle: Resource<$record>) -> Result<Vec<String>> {
                Ok(self.table.get(&handle)?.0.keys().cloned().collect())
            }

            fn values(&mut self, handle: Resource<$record>) -> Result<Vec<$value>> {
                Ok(self.table.get(&handle)?.0.values().copied().collect())
            }

            fn entries(&mut self, handle: Resource<$record>) -> Result<Vec<(String, $value)>> {
                Ok(self
                    .table
                    .get(&handle)?
                    .0
                    .iter()
                    .map(|(k, v)| (k.clone(), *v))
                    .collect())
            }

            fn drop(&mut self, handle: Resource<$record>) -> Result<()> {
                self.table.delete(handle)?;
                Ok(())
            }
        }
    };
}

ordered_record!(HostRecordOptionGpuSize64, RequiredLimits, Option<u64>);
ordered_record!(HostRecordGpuPipelineConstantValue, PipelineConstants, f64);
