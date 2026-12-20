use wasmtime::Result;
use wasmtime::component::{Accessor, Resource};

use crate::{Context, ContextView, HasContext, LogicalDevice, webgpu::*};

pub struct Shader {
    device: LogicalDevice,
    module: Option<wgpu::ShaderModule>,
    validation_error: Option<String>,
    label: String,
}

pub struct CompilationInfo(wgpu::CompilationInfo);
pub struct CompilationMessage(wgpu::CompilationMessage);

impl Shader {
    pub fn new(
        device: &wgpu::Device,
        logical: LogicalDevice,
        descriptor: GpuShaderModuleDescriptor,
    ) -> Self {
        let label = descriptor.label.unwrap_or_default();
        let validation_error = naga::front::wgsl::parse_str(&descriptor.code)
            .ok()
            .and_then(|module| {
                let capabilities = wgpu_naga_bridge::features_to_naga_capabilities(
                    logical.features(),
                    wgpu::DownlevelFlags::all(),
                );
                naga::valid::Validator::new(naga::valid::ValidationFlags::all(), capabilities)
                    .validate(&module)
                    .err()
                    .map(|error| error.emit_to_string(&descriptor.code))
            });
        let module = validation_error.is_none().then(|| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(&label),
                source: wgpu::ShaderSource::Wgsl(descriptor.code.into()),
            })
        });
        Self {
            device: logical,
            module,
            validation_error,
            label,
        }
    }

    pub(crate) fn native(&self, device: &LogicalDevice) -> Result<&wgpu::ShaderModule> {
        wasmtime::ensure!(
            &self.device == device && !device.is_destroyed(),
            "invalid device for shader module"
        );
        self.module
            .as_ref()
            .ok_or_else(|| wasmtime::format_err!("shader is invalid for this logical GPU device"))
    }

    pub(crate) fn validation_error(&self) -> Option<&str> {
        self.validation_error.as_deref()
    }
}

impl HostGpuShaderModule for Context<'_> {
    fn label(&mut self, shader: Resource<Shader>) -> Result<String> {
        Ok(self.table.get(&shader)?.label.clone())
    }

    fn set_label(&mut self, shader: Resource<Shader>, label: String) -> Result<()> {
        self.table.get_mut(&shader)?.label = label;
        Ok(())
    }

    fn drop(&mut self, shader: Resource<Shader>) -> Result<()> {
        self.table.delete(shader)?;
        Ok(())
    }
}

impl<T: ContextView> HostGpuShaderModuleWithStore<T> for HasContext {
    async fn get_compilation_info(
        accessor: &Accessor<T, Self>,
        shader: Resource<Shader>,
    ) -> Result<Resource<CompilationInfo>> {
        let (module, error) = accessor.with(|mut access| -> Result<_> {
            let context = access.get();
            let shader = context.table.get(&shader)?;
            Ok((shader.module.clone(), shader.validation_error.clone()))
        })?;
        let info = if let Some(module) = module {
            module.get_compilation_info().await
        } else {
            wgpu::CompilationInfo {
                messages: vec![wgpu::CompilationMessage {
                    message: error.expect("virtual shader validation error"),
                    message_type: wgpu::CompilationMessageType::Error,
                    location: None,
                }],
            }
        };
        Ok(accessor.with(|mut access| access.get().table.push(CompilationInfo(info)))?)
    }
}

impl HostGpuCompilationInfo for Context<'_> {
    fn messages(
        &mut self,
        info: Resource<CompilationInfo>,
    ) -> Result<Vec<Resource<CompilationMessage>>> {
        let messages = self.table.get(&info)?.0.messages.clone();
        messages
            .into_iter()
            .map(|message| Ok(self.table.push(CompilationMessage(message))?))
            .collect()
    }

    fn drop(&mut self, info: Resource<CompilationInfo>) -> Result<()> {
        self.table.delete(info)?;
        Ok(())
    }
}

impl HostGpuCompilationMessage for Context<'_> {
    fn message(&mut self, handle: Resource<CompilationMessage>) -> Result<String> {
        Ok(self.table.get(&handle)?.0.message.clone())
    }

    fn type_(&mut self, handle: Resource<CompilationMessage>) -> Result<GpuCompilationMessageType> {
        Ok(match self.table.get(&handle)?.0.message_type {
            wgpu::CompilationMessageType::Error => GpuCompilationMessageType::Error,
            wgpu::CompilationMessageType::Warning => GpuCompilationMessageType::Warning,
            wgpu::CompilationMessageType::Info => GpuCompilationMessageType::Info,
        })
    }

    fn line_num(&mut self, handle: Resource<CompilationMessage>) -> Result<u64> {
        Ok(self
            .table
            .get(&handle)?
            .0
            .location
            .map_or(0, |location| u64::from(location.line_number)))
    }

    fn line_pos(&mut self, handle: Resource<CompilationMessage>) -> Result<u64> {
        Ok(self
            .table
            .get(&handle)?
            .0
            .location
            .map_or(0, |location| u64::from(location.line_position)))
    }

    fn offset(&mut self, handle: Resource<CompilationMessage>) -> Result<u64> {
        Ok(self
            .table
            .get(&handle)?
            .0
            .location
            .map_or(0, |location| u64::from(location.offset)))
    }

    fn length(&mut self, handle: Resource<CompilationMessage>) -> Result<u64> {
        Ok(self
            .table
            .get(&handle)?
            .0
            .location
            .map_or(0, |location| u64::from(location.length)))
    }

    fn drop(&mut self, handle: Resource<CompilationMessage>) -> Result<()> {
        self.table.delete(handle)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shaders_cannot_use_a_feature_the_logical_device_did_not_enable() {
        let (device, _queue) = wgpu::Device::noop(&Default::default());
        let logical = LogicalDevice::request(
            device.features() | wgpu::Features::SHADER_F16,
            &device.limits(),
            wgpu::Features::empty(),
            &device.limits(),
        )
        .expect("valid logical device");
        let shader = Shader::new(
            &device,
            logical,
            GpuShaderModuleDescriptor {
                code: "enable f16; @compute @workgroup_size(1) fn main() { var x: f16 = 1.0h; }"
                    .into(),
                compilation_hints: None,
                label: None,
            },
        );
        assert!(shader.validation_error().is_some());
    }
}
