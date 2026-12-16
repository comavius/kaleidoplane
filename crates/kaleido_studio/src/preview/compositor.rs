//! The Iced compositor negotiates the viewer's Vulkan device independently of the renderer.

use iced::wgpu;
use iced_graphics::{self as graphics, Shell, Viewport, compositor, core};
use wgpu::hal::api::Vulkan;

use super::{
    linux,
    vulkan::{Adapter, Error, vk},
    window_renderer::WindowRenderer,
};

pub(super) enum Compositor {
    Vulkan(Box<VulkanCompositor>),
    Stock(Box<iced_wgpu::window::Compositor>),
}

pub(super) struct VulkanCompositor {
    instance: wgpu::Instance,
    device: wgpu::Device,
    engine: iced_wgpu::Engine,
    adapter: wgpu::AdapterInfo,
    format: wgpu::TextureFormat,
    alpha_mode: wgpu::CompositeAlphaMode,
    settings: iced_wgpu::Settings,
}

impl VulkanCompositor {
    async fn new(
        window: impl compositor::Window,
        shell: Shell,
        settings: iced_wgpu::Settings,
    ) -> Result<Self, Error> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        });
        let surface = instance
            .create_surface(window)
            .map_err(|error| Error::Wgpu(error.to_string()))?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .map_err(|error| Error::Wgpu(error.to_string()))?;
        let capabilities = surface.get_capabilities(&adapter);
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(|format| format.is_srgb() == graphics::color::GAMMA_CORRECTION)
            .or_else(|| capabilities.formats.first().copied())
            .ok_or(Error::Unsupported("no supported Vulkan window format"))?;
        let alpha_mode = capabilities
            .alpha_modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Auto);
        let limits = wgpu::Limits {
            max_bind_groups: 2,
            max_non_sampler_bindings: 2048,
            ..wgpu::Limits::default()
        };
        let descriptor = wgpu::DeviceDescriptor {
            required_limits: limits,
            ..Default::default()
        };
        let device = {
            // SAFETY: open the default surface-compatible Vulkan queue with the selected HAL adapter.
            let hal = unsafe { adapter.as_hal::<Vulkan>() }.ok_or(Error::WrongAdapter)?;
            let native = unsafe {
                Adapter::new(
                    hal.shared_instance().raw_instance(),
                    hal.raw_physical_device(),
                )
            };
            let extensions = linux::required_extensions(
                &native,
                hal.required_device_extensions(descriptor.required_features),
            )?;
            let mut features =
                hal.physical_device_features(&extensions, descriptor.required_features);
            let queue = [vk::DeviceQueueCreateInfo::default()
                .queue_family_index(0)
                .queue_priorities(&[1.0])];
            let names: Vec<_> = extensions
                .iter()
                .map(|extension| extension.as_ptr())
                .collect();
            let info = features.add_to_device_create(
                vk::DeviceCreateInfo::default()
                    .queue_create_infos(&queue)
                    .enabled_extension_names(&names),
            );
            let raw = unsafe { native.create_device(&info) }?;
            unsafe {
                hal.device_from_raw(
                    raw,
                    None,
                    &extensions,
                    descriptor.required_features,
                    &descriptor.memory_hints,
                    0,
                    0,
                )
            }
            .map_err(|error| Error::Wgpu(error.to_string()))?
        };
        // SAFETY: the device was opened from this adapter and descriptor.
        let (device, queue) = unsafe { adapter.create_device_from_hal(device, &descriptor) }
            .map_err(|error| Error::Wgpu(error.to_string()))?;
        let engine = iced_wgpu::Engine::new(
            &adapter,
            device.clone(),
            queue,
            format,
            settings.antialiasing,
            shell,
        );
        Ok(Self {
            instance,
            device,
            engine,
            adapter: adapter.get_info(),
            format,
            alpha_mode,
            settings,
        })
    }

    fn configure(&self, surface: &wgpu::Surface<'static>, width: u32, height: u32) {
        surface.configure(
            &self.device,
            &wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: self.format,
                present_mode: self.settings.present_mode,
                width,
                height,
                alpha_mode: self.alpha_mode,
                view_formats: vec![],
                desired_maximum_frame_latency: 1,
            },
        );
    }
}

impl compositor::Compositor for Compositor {
    type Renderer = WindowRenderer;
    type Surface = wgpu::Surface<'static>;

    async fn with_backend(
        settings: graphics::Settings,
        display: impl compositor::Display + Clone,
        window: impl compositor::Window + Clone,
        shell: Shell,
        backend: Option<&str>,
    ) -> Result<Self, graphics::Error> {
        if backend.is_none_or(|backend| backend == "wgpu")
            && wgpu::Backends::from_env()
                .is_none_or(|backends| backends.contains(wgpu::Backends::VULKAN))
        {
            let mut configuration = iced_wgpu::Settings::from(settings.clone());
            if let Some(mode) = iced_wgpu::settings::present_mode_from_env() {
                configuration.present_mode = mode;
            }
            match VulkanCompositor::new(window.clone(), shell.clone(), configuration).await {
                Ok(compositor) => return Ok(Self::Vulkan(Box::new(compositor))),
                Err(error) => eprintln!("Kaleido Studio: external preview unavailable: {error}"),
            }
        }
        iced_wgpu::window::Compositor::with_backend(settings, display, window, shell, backend)
            .await
            .map(|compositor| Self::Stock(Box::new(compositor)))
    }

    fn create_renderer(&self) -> WindowRenderer {
        WindowRenderer(match self {
            Self::Vulkan(compositor) => iced_wgpu::Renderer::new(
                compositor.engine.clone(),
                compositor.settings.default_font,
                compositor.settings.default_text_size,
            ),
            Self::Stock(compositor) => compositor.create_renderer(),
        })
    }

    fn create_surface<W: compositor::Window + Clone>(
        &mut self,
        window: W,
        width: u32,
        height: u32,
    ) -> Self::Surface {
        match self {
            Self::Vulkan(compositor) => {
                let surface = compositor
                    .instance
                    .create_surface(window)
                    .expect("create Iced Vulkan surface");
                if width > 0 && height > 0 {
                    compositor.configure(&surface, width, height);
                }
                surface
            }
            Self::Stock(compositor) => compositor.create_surface(window, width, height),
        }
    }

    fn configure_surface(&mut self, surface: &mut Self::Surface, width: u32, height: u32) {
        match self {
            Self::Vulkan(compositor) => compositor.configure(surface, width, height),
            Self::Stock(compositor) => compositor.configure_surface(surface, width, height),
        }
    }

    fn information(&self) -> compositor::Information {
        match self {
            Self::Vulkan(compositor) => compositor::Information {
                adapter: compositor.adapter.name.clone(),
                backend: format!("{:?}", compositor.adapter.backend),
            },
            Self::Stock(compositor) => compositor.information(),
        }
    }

    fn present(
        &mut self,
        renderer: &mut WindowRenderer,
        surface: &mut Self::Surface,
        viewport: &Viewport,
        background_color: core::Color,
        on_pre_present: impl FnOnce(),
    ) -> Result<(), compositor::SurfaceError> {
        iced_wgpu::window::compositor::present(
            &mut renderer.0,
            surface,
            viewport,
            background_color,
            on_pre_present,
        )
    }

    fn screenshot(
        &mut self,
        renderer: &mut WindowRenderer,
        viewport: &Viewport,
        background_color: core::Color,
    ) -> Vec<u8> {
        renderer.0.screenshot(viewport, background_color)
    }
}
