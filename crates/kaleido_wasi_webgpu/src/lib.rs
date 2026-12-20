//! Host bindings for the WASI WebGPU interface used by Kaleidoplane plugins.

mod bindings {
    wasmtime::component::bindgen!({
        path: "../kaleido_plugin_wasm/wit/deps/wasi-webgpu-0.3.0-rc.2/package.wit",
        world: "imports",
        imports: {
            "wasi:webgpu/webgpu.[method]gpu-device.lost": store | trappable,
            "wasi:webgpu/webgpu.[method]gpu-device.on-uncaptured-error": store | trappable,
            default: trappable,
        },
        require_store_data_send: true,
        with: {
            "wasi:webgpu/webgpu.gpu": crate::Gpu,
            "wasi:webgpu/webgpu.gpu-canvas-context": crate::Canvas,
            "wasi:webgpu/webgpu.gpu-adapter": crate::Adapter,
            "wasi:webgpu/webgpu.gpu-adapter-info": crate::AdapterInfo,
            "wasi:webgpu/webgpu.gpu-device": crate::GuestDevice,
            "wasi:webgpu/webgpu.gpu-device-lost-info": crate::DeviceLoss,
            "wasi:webgpu/webgpu.gpu-error": crate::GpuError,
            "wasi:webgpu/webgpu.gpu-uncaptured-error-event": crate::UncapturedError,
            "wasi:webgpu/webgpu.gpu-supported-features": crate::Features,
            "wasi:webgpu/webgpu.gpu-supported-limits": crate::Limits,
            "wasi:webgpu/webgpu.wgsl-language-features": crate::LanguageFeatures,
            "wasi:webgpu/webgpu.record-option-gpu-size64": crate::RequiredLimits,
            "wasi:webgpu/webgpu.record-gpu-pipeline-constant-value": crate::PipelineConstants,
            "wasi:webgpu/webgpu.gpu-buffer": crate::Buffer,
            "wasi:webgpu/webgpu.gpu-command-buffer": crate::Command,
            "wasi:webgpu/webgpu.gpu-command-encoder": crate::Encoder,
            "wasi:webgpu/webgpu.gpu-compute-pass-encoder": crate::ComputePass,
            "wasi:webgpu/webgpu.gpu-render-pass-encoder": crate::RenderPass,
            "wasi:webgpu/webgpu.gpu-queue": crate::Queue,
            "wasi:webgpu/webgpu.gpu-texture": crate::Texture,
            "wasi:webgpu/webgpu.gpu-texture-view": crate::TextureView,
            "wasi:webgpu/webgpu.gpu-bind-group": crate::BindGroup,
            "wasi:webgpu/webgpu.gpu-bind-group-layout": crate::BindGroupLayout,
            "wasi:webgpu/webgpu.gpu-compute-pipeline": crate::ComputePipeline,
            "wasi:webgpu/webgpu.gpu-pipeline-layout": crate::PipelineLayout,
            "wasi:webgpu/webgpu.gpu-query-set": crate::QuerySet,
            "wasi:webgpu/webgpu.gpu-render-pipeline": crate::RenderPipeline,
            "wasi:webgpu/webgpu.gpu-render-bundle": crate::RenderBundle,
            "wasi:webgpu/webgpu.gpu-render-bundle-encoder": crate::BundleEncoder,
            "wasi:webgpu/webgpu.gpu-sampler": crate::Sampler,
            "wasi:webgpu/webgpu.gpu-shader-module": crate::Shader,
            "wasi:webgpu/webgpu.gpu-compilation-info": crate::CompilationInfo,
            "wasi:webgpu/webgpu.gpu-compilation-message": crate::CompilationMessage,
        },
    });
}

pub use bindings::wasi::webgpu::webgpu;

mod adapter;
mod bundle;
mod canvas;
pub use bundle::BundleEncoder;
pub use canvas::Canvas;
mod capabilities;
mod convert;
mod descriptors;
mod device;
mod encoder;
mod frame;
mod host_device;
mod pipeline;
mod resources;
mod shader;
mod texture;
mod texture_format;
mod texture_upload;
mod upload_buffer;
pub use adapter::{
    Adapter, AdapterInfo, Gpu, GuestDevice, LanguageFeatures, PipelineConstants, RequiredLimits,
};
pub use capabilities::{Features, Limits};
pub use device::LogicalDevice;
pub use encoder::{ComputePass, Encoder, RenderPass};
pub use frame::{Command, Frame};
pub use host_device::{DeviceLoss, DeviceMonitor, GpuError, UncapturedError};
pub use pipeline::{
    BindGroup, BindGroupLayout, ComputePipeline, PipelineLayout, QuerySet, RenderBundle,
    RenderPipeline, Sampler,
};
pub use resources::{Buffer, Context, ContextView, HasContext, Queue};
pub use shader::{CompilationInfo, CompilationMessage, Shader};
pub use texture::{Texture, TextureView};
pub use upload_buffer::UploadBuffer;

impl webgpu::Host for Context<'_> {
    fn get_gpu(&mut self) -> wasmtime::Result<wasmtime::component::Resource<Gpu>> {
        Ok(self.table.push(Gpu)?)
    }
}

pub fn add_to_linker<T: ContextView + 'static>(
    linker: &mut wasmtime::component::Linker<T>,
) -> wasmtime::Result<()> {
    webgpu::add_to_linker::<_, HasContext>(linker, T::webgpu_context)
}
