use wasmtime::component::Resource;
use wasmtime::{Result, format_err};

use crate::{Context, GuestDevice, Texture, webgpu::*};

pub struct Canvas {
    width: u32,
    height: u32,
    configuration: Option<Configuration>,
}

struct Configuration {
    device: GuestDevice,
    format: GpuTextureFormat,
    usage: Option<GpuTextureUsage>,
    view_formats: Option<Vec<GpuTextureFormat>>,
    color_space: Option<PredefinedColorSpace>,
    tone_mapping: Option<GpuCanvasToneMapping>,
    alpha_mode: Option<GpuCanvasAlphaMode>,
    texture: Option<wgpu::Texture>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            configuration: None,
        }
    }

    pub fn advance_frame(&mut self) {
        if let Some(configuration) = &mut self.configuration {
            configuration.texture = None;
        }
    }
}

impl HostGpuCanvasContext for Context<'_> {
    fn configure(&mut self, canvas: Resource<Canvas>, desc: GpuCanvasConfiguration) -> Result<()> {
        let device = self.table.get(&desc.device)?.clone();
        self.table.get_mut(&canvas)?.configuration = Some(Configuration {
            device,
            format: desc.format,
            usage: desc.usage,
            view_formats: desc.view_formats,
            color_space: desc.color_space,
            tone_mapping: desc.tone_mapping,
            alpha_mode: desc.alpha_mode,
            texture: None,
        });
        Ok(())
    }

    fn unconfigure(&mut self, canvas: Resource<Canvas>) -> Result<()> {
        self.table.get_mut(&canvas)?.configuration = None;
        Ok(())
    }

    fn get_configuration(
        &mut self,
        canvas: Resource<Canvas>,
    ) -> Result<Option<GpuCanvasConfigurationOwned>> {
        let Some(config) = &self.table.get(&canvas)?.configuration else {
            return Ok(None);
        };
        let Configuration {
            device,
            format,
            usage,
            view_formats,
            color_space,
            tone_mapping,
            alpha_mode,
            texture: _,
        } = config;
        let (device, format, usage, view_formats, color_space, tone_mapping, alpha_mode) = (
            device.clone(),
            *format,
            *usage,
            view_formats.clone(),
            *color_space,
            tone_mapping.clone(),
            *alpha_mode,
        );
        Ok(Some(GpuCanvasConfigurationOwned {
            device: self.table.push(device)?,
            format,
            usage,
            view_formats,
            color_space,
            tone_mapping,
            alpha_mode,
        }))
    }

    fn get_current_texture(&mut self, canvas: Resource<Canvas>) -> Result<Resource<Texture>> {
        let Canvas {
            width,
            height,
            configuration,
        } = self.table.get_mut(&canvas)?;
        let config = configuration
            .as_mut()
            .ok_or_else(|| format_err!("canvas is not configured"))?;
        let device = config.device.device.clone();
        let texture = match &config.texture {
            Some(texture) => texture.clone(),
            None => {
                let texture = Texture::new(
                    self.device,
                    device.clone(),
                    GpuTextureDescriptor {
                        size: GpuExtent3D {
                            width: *width,
                            height: Some(*height),
                            depth_or_array_layers: Some(1),
                        },
                        mip_level_count: None,
                        sample_count: None,
                        dimension: Some(GpuTextureDimension::D2),
                        format: config.format,
                        usage: config.usage.unwrap_or(GpuTextureUsage::RENDER_ATTACHMENT),
                        view_formats: config.view_formats.clone(),
                        texture_binding_view_dimension: None,
                        label: None,
                    },
                )?;
                let texture = texture.native(&device)?.clone();
                config.texture = Some(texture.clone());
                texture
            }
        };
        Ok(self
            .table
            .push(Texture::for_device(device, texture, true))?)
    }

    fn drop(&mut self, canvas: Resource<Canvas>) -> Result<()> {
        self.table.delete(canvas)?;
        Ok(())
    }
}
