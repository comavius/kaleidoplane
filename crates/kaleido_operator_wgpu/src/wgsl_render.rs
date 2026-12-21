//! Draws a WGSL fragment shader into an offscreen texture.

use kaleido_core::{
    data::{Data, gpu_texture_2d::GpuTexture2DData},
    data_spec::{DataSpec, GpuDataSpec, gpu_texture_2d::GpuTexture2DDataSpec},
    operator::{EvaluationResult, Module, Operator, OutputRequirement, PortSpecs, RootModule},
};

const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("output size {size:?} must have both dimensions in 1..={max_dimension}")]
    InvalidSize { size: [u32; 2], max_dimension: u32 },
    #[error("could not create the WGSL render pipeline: {0}")]
    Wgpu(#[from] wgpu::Error),
}

/// Renders a fullscreen triangle to an RGBA8 texture on each evaluation.
///
/// The graph node has no inputs and one 2D texture output. The supplied WGSL must
/// have a single fragment entry point that writes a color to `@location(0)`.
/// It can read normalized top-left-origin UVs at `@location(0)` as a
/// `vec2<f32>`, and can use `@builtin(position)` for pixel coordinates.
/// The pipeline has no resource bindings. Discarded pixels remain transparent.
pub struct WgslRender {
    size: [u32; 2],
    pipeline: wgpu::RenderPipeline,
}

impl WgslRender {
    /// Compiles the shader using the device that will evaluate the graph.
    pub fn new(device: &wgpu::Device, size: [u32; 2], fragment: &str) -> Result<Self, Error> {
        let max_dimension = device.limits().max_texture_dimension_2d;
        if size
            .iter()
            .any(|&value| value == 0 || value > max_dimension)
        {
            return Err(Error::InvalidSize {
                size,
                max_dimension,
            });
        }

        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let fragment = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("WGSL render fragment"),
            source: wgpu::ShaderSource::Wgsl(fragment.into()),
        });
        if let Some(error) = futures::executor::block_on(validation.pop()) {
            return Err(error.into());
        }

        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let vertex = device.create_shader_module(wgpu::include_wgsl!("fullscreen_triangle.wgsl"));
        let layout = device.create_pipeline_layout(&Default::default());
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("WGSL render"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &vertex,
                entry_point: Some("fullscreen_triangle"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &fragment,
                entry_point: None,
                compilation_options: Default::default(),
                targets: &[Some(OUTPUT_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let errors = [validation.pop(), internal.pop()];
        if let Some(error) = errors.into_iter().find_map(futures::executor::block_on) {
            return Err(error.into());
        }

        Ok(Self { size, pipeline })
    }
}

impl Operator for WgslRender {
    const MODULE: Module = Module {
        root: RootModule::Std,
        path: &["wgpu"],
    };

    fn display_name(&self) -> &str {
        "WGSL render"
    }

    fn port_specs(&self) -> PortSpecs {
        let [width, height] = self.size;
        PortSpecs {
            inputs: vec![],
            outputs: vec![(
                DataSpec::Gpu(GpuDataSpec::Texture2D(GpuTexture2DDataSpec {
                    width: width as usize,
                    height: height as usize,
                    element_size: 4,
                })),
                OutputRequirement::Required,
            )],
        }
    }

    fn evaluate(&self, device: &wgpu::Device, _: Vec<Option<Data>>) -> EvaluationResult {
        let [width, height] = self.size;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("WGSL render output"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OUTPUT_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("WGSL render"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.draw(0..3, 0..1);
        drop(pass);

        let output = Data::GpuTexture2D(GpuTexture2DData {
            width: width as usize,
            height: height as usize,
            element_size: 4,
            resource: texture,
        });
        Ok((vec![Some(output)], vec![encoder.finish()]))
    }
}
