//! Renders web pages to graph textures using an offscreen Servo WebView.

#![cfg(target_os = "linux")]

mod browser;
mod editor;

use std::sync::Arc;

use kaleido_core::{
    data::{Data, gpu_texture_2d::GpuTexture2DData},
    data_spec::{DataSpec, GpuDataSpec, gpu_texture_2d::GpuTexture2DDataSpec},
    operator::{DetailedView, EvaluationResult, Operator, PortSpecs},
    renderer::RenderResult,
};
use url::Url;

use browser::{Browser, LatestFrame};

/// A web page with a fixed output size and an optional initial URL.
///
/// Servo runs on a shared browser thread. Each evaluation records an upload of
/// the latest completed RGBA frame into a texture owned by the graph.
pub struct WebOperator {
    size: [u32; 2],
    browser: &'static Browser,
    frame: Arc<LatestFrame>,
}

impl WebOperator {
    /// Opens the initial URL, or `about:blank` when omitted.
    ///
    /// Use the same device to evaluate this operator.
    pub fn new(
        device: &wgpu::Device,
        size: [u32; 2],
        initial_url: Option<&str>,
    ) -> RenderResult<Self> {
        let limits = device.limits();
        let max_side = limits.max_texture_dimension_2d;
        if size.iter().any(|&side| side == 0 || side > max_side) {
            return Err(format!("Web texture dimensions must be between 1 and {max_side}").into());
        }
        if u64::from(aligned_row_bytes(size[0])) * u64::from(size[1]) > limits.max_buffer_size {
            return Err("Web texture upload exceeds the device's maximum buffer size".into());
        }
        let url = Url::parse(initial_url.unwrap_or("about:blank"))?;
        let browser = Browser::shared()?;
        let frame = browser.open(size, url)?;
        Ok(Self {
            size,
            browser,
            frame,
        })
    }
}

impl Drop for WebOperator {
    fn drop(&mut self) {
        self.browser.close(self.frame.clone());
    }
}

impl Operator for WebOperator {
    fn display_name(&self) -> &str {
        "Web"
    }

    fn port_specs(&self) -> PortSpecs {
        let [width, height] = self.size;
        PortSpecs {
            inputs: vec![],
            outputs: vec![DataSpec::Gpu(GpuDataSpec::Texture2D(
                GpuTexture2DDataSpec {
                    width: width as usize,
                    height: height as usize,
                    element_size: 4,
                },
            ))],
        }
    }

    fn detailed_view_factory(&self) -> Option<DetailedView> {
        let (browser, frame, size) = (self.browser, self.frame.clone(), self.size);
        Some(DetailedView::new(
            kaleido_studio::detail::DetailedView::new([0], move || {
                editor::WebEditor::new(browser, frame.clone(), size)
            }),
        ))
    }

    fn evaluate(&self, device: &wgpu::Device, _: Vec<Option<Data>>) -> EvaluationResult {
        let pixels = self.browser.frame(&self.frame)?;
        let [width, height] = self.size;
        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Web output"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });

        let mut commands = Vec::new();
        if let Some(pixels) = pixels {
            let row_bytes = width * 4;
            let stride = aligned_row_bytes(width);
            let size = u64::from(stride) * u64::from(height);
            let staging = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Web output staging"),
                size,
                usage: wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: true,
            });
            {
                let mut mapped = staging.slice(..).get_mapped_range_mut()?;
                for (row, source) in pixels.as_raw().chunks_exact(row_bytes as usize).enumerate() {
                    let offset = row * stride as usize;
                    mapped
                        .slice(offset..offset + source.len())
                        .copy_from_slice(source);
                }
            }
            staging.unmap();
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Upload Web output"),
            });
            encoder.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &staging,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(stride),
                        rows_per_image: None,
                    },
                },
                texture.as_image_copy(),
                extent,
            );
            commands.push(encoder.finish());
        }
        let data = Data::GpuTexture2D(GpuTexture2DData {
            resource: texture,
            width: width as usize,
            height: height as usize,
            element_size: 4,
        });
        Ok((vec![data], commands))
    }
}

fn aligned_row_bytes(width: u32) -> u32 {
    (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}
