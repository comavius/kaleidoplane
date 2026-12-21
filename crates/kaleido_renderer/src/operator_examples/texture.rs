use kaleido_core::{
    data::{Data, gpu_texture_2d::GpuTexture2DData},
    data_spec::{DataSpec, GpuDataSpec, gpu_texture_2d::GpuTexture2DDataSpec},
    operator::{
        EvaluationResult, InputRequirement, Module, Operator, OutputRequirement, PortSpecs,
        RootModule,
    },
};

use super::scalar::CPU_F32;

/// Clears an offscreen RGBA8 texture to a constant color.
pub struct SolidColor {
    texture: wgpu::Texture,
    color: wgpu::Color,
}

impl SolidColor {
    pub fn new(device: &wgpu::Device, size: [u32; 2], rgba: [u8; 4]) -> Self {
        let texture = create_texture(device, size, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let [r, g, b, a] = rgba.map(|component| f64::from(component) / 255.0);
        Self {
            texture,
            color: wgpu::Color { r, g, b, a },
        }
    }
}

const EXAMPLE_MODULE: Module = Module {
    root: RootModule::Std,
    path: &["examples", "texture"],
};

impl Operator for SolidColor {
    const MODULE: Module = EXAMPLE_MODULE;

    fn display_name(&self) -> &str {
        "Solid color"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![],
            outputs: vec![(
                rgba8_spec([self.texture.width(), self.texture.height()]),
                OutputRequirement::Required,
            )],
        }
    }

    fn evaluate(&self, device: &wgpu::Device, _: Vec<Option<Data>>) -> EvaluationResult {
        let mut encoder = device.create_command_encoder(&Default::default());
        clear_texture(&mut encoder, &self.texture, self.color);
        Ok((
            vec![Some(texture_data(self.texture.clone()))],
            vec![encoder.finish()],
        ))
    }
}

/// Fills an RGBA8 texture with the intensity of CPU scalar input 0.
///
/// Intensities saturate to the range 0 to 1. NaN produces black.
pub struct GrayscaleTexture {
    device: wgpu::Device,
    size: [u32; 2],
}

impl GrayscaleTexture {
    pub fn new(device: &wgpu::Device, size: [u32; 2]) -> Self {
        Self {
            device: device.clone(),
            size,
        }
    }
}

impl Operator for GrayscaleTexture {
    const MODULE: Module = EXAMPLE_MODULE;

    fn display_name(&self) -> &str {
        "Grayscale texture"
    }

    fn port_specs(&self) -> PortSpecs {
        PortSpecs {
            inputs: vec![(CPU_F32, InputRequirement::Required)],
            outputs: vec![(rgba8_spec(self.size), OutputRequirement::Required)],
        }
    }

    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        let mut encoder = device.create_command_encoder(&Default::default());
        let [Some(Data::CpuF32(value))] = inputs.as_slice() else {
            panic!("GrayscaleTexture requires a CPU scalar");
        };
        let intensity = if value.0.is_nan() {
            0.0
        } else {
            f64::from(value.0.clamp(0.0, 1.0))
        };
        let texture = create_texture(
            &self.device,
            self.size,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let color = wgpu::Color {
            r: intensity,
            g: intensity,
            b: intensity,
            a: 1.0,
        };
        clear_texture(&mut encoder, &texture, color);
        Ok((vec![Some(texture_data(texture))], vec![encoder.finish()]))
    }
}

/// Encodes a copy from mip level 0 of an RGBA8 texture to a new GPU texture.
///
/// Input 0 must be single-sampled, match the configured dimensions and have `COPY_SRC` usage.
pub struct CopyTexture2D {
    device: wgpu::Device,
    size: [u32; 2],
}

impl CopyTexture2D {
    pub fn new(device: &wgpu::Device, size: [u32; 2]) -> Self {
        Self {
            device: device.clone(),
            size,
        }
    }
}

impl Operator for CopyTexture2D {
    const MODULE: Module = EXAMPLE_MODULE;

    fn display_name(&self) -> &str {
        "Copy texture"
    }

    fn port_specs(&self) -> PortSpecs {
        let spec = rgba8_spec(self.size);
        PortSpecs {
            inputs: vec![(spec, InputRequirement::Required)],
            outputs: vec![(spec, OutputRequirement::Required)],
        }
    }

    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        let mut encoder = device.create_command_encoder(&Default::default());
        let [Some(Data::GpuTexture2D(source))] = inputs.as_slice() else {
            panic!("CopyTexture2D requires an RGBA8 texture");
        };
        let texture = create_texture(&self.device, self.size, wgpu::TextureUsages::COPY_DST);
        let source = &source.resource;
        assert_eq!(
            source.size(),
            texture.size(),
            "unexpected source texture size"
        );
        assert_eq!(
            source.format(),
            texture.format(),
            "unexpected source texture format"
        );
        encoder.copy_texture_to_texture(
            source.as_image_copy(),
            texture.as_image_copy(),
            texture.size(),
        );
        Ok((vec![Some(texture_data(texture))], vec![encoder.finish()]))
    }
}

fn rgba8_spec([width, height]: [u32; 2]) -> DataSpec {
    DataSpec::Gpu(GpuDataSpec::Texture2D(GpuTexture2DDataSpec {
        width: width as usize,
        height: height as usize,
        element_size: 4,
    }))
}

fn create_texture(
    device: &wgpu::Device,
    [width, height]: [u32; 2],
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("operator RGBA8 output"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: usage | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn texture_data(texture: wgpu::Texture) -> Data {
    Data::GpuTexture2D(GpuTexture2DData {
        width: texture.width() as usize,
        height: texture.height() as usize,
        element_size: 4,
        resource: texture,
    })
}

fn clear_texture(encoder: &mut wgpu::CommandEncoder, texture: &wgpu::Texture, color: wgpu::Color) {
    let view = texture.create_view(&Default::default());
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(color),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
}
