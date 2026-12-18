use std::time::{Duration, Instant};
use std::{collections::HashMap, fmt, sync::Arc};

use iced::{Event, Rectangle, mouse, wgpu, widget::shader, window};
use kaleido_core::graph::OutputPort;
use kaleido_core::renderer::RenderSessionFactory;
use wgpu::hal::{api::Vulkan, vulkan as hal};

use super::{
    Shared,
    graph::Scene,
    linux::{self, SharedImage, SyncToken},
    vulkan::{self, Adapter, Error, Image},
    worker::{Acknowledgement, PreviewFrame, PublishedTexture, Worker},
};

#[derive(Clone)]
pub(super) struct Viewer {
    shared: Shared,
    port: Option<OutputPort>,
    driver: Option<(RenderSessionFactory, Duration)>,
    redraw_at: Option<Instant>,
}

impl fmt::Debug for Viewer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Viewer")
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl Viewer {
    pub(super) fn driver(
        shared: Shared,
        open: RenderSessionFactory,
        frame_interval: Duration,
    ) -> Self {
        Self {
            shared,
            port: None,
            driver: Some((open, frame_interval)),
            redraw_at: None,
        }
    }

    pub(super) fn data(shared: Shared, port: OutputPort) -> Self {
        Self {
            shared,
            port: Some(port),
            driver: None,
            redraw_at: None,
        }
    }
}

impl<Message> shader::Program<Message> for Viewer {
    type State = Option<Instant>;
    type Primitive = Self;

    fn update(
        &self,
        redraw_at: &mut Self::State,
        event: &Event,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Option<shader::Action<Message>> {
        let (_, interval) = self.driver.as_ref()?;
        let Event::Window(window::Event::RedrawRequested(at)) = event else {
            return None;
        };
        *redraw_at = Some(*at);
        if self.shared.lock().expect("graph snapshot").error.is_some() {
            return None;
        }
        Some(shader::Action::request_redraw_at(*at + *interval))
    }

    fn draw(&self, redraw_at: &Self::State, _: mouse::Cursor, _: Rectangle) -> Self {
        Self {
            redraw_at: *redraw_at,
            ..self.clone()
        }
    }
}

pub(super) struct Pipeline {
    render_pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    worker: Option<Worker>,
    previews: HashMap<OutputPort, PreviewTexture>,
    next_frame: Instant,
    // The raw imported image must be dropped before its Vulkan device.
    device: wgpu::Device,
}

impl shader::Pipeline for Pipeline {
    fn new(device: &wgpu::Device, _: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("preview.wgsl"));
        let render_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Kaleido preview"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[("output_is_srgb", if format.is_srgb() { 1.0 } else { 0.0 })],
                    ..Default::default()
                },
                targets: &[Some(format.into())],
            }),
            multiview: None,
            cache: None,
        });
        let layout = render_pipeline.get_bind_group_layout(0);
        Self {
            device: device.clone(),
            render_pipeline,
            layout,
            worker: None,
            previews: HashMap::new(),
            next_frame: Instant::now(),
        }
    }
}

fn start_worker(device: &wgpu::Device, open: RenderSessionFactory) -> Result<Worker, String> {
    // SAFETY: the HAL guard is kept alive during the adapter identity query.
    let adapter = unsafe { device.as_hal::<Vulkan>() }.and_then(|hal| {
        if !linux::extensions_enabled(hal.enabled_device_extensions()) {
            return None;
        }
        let adapter = unsafe {
            Adapter::new(
                hal.shared_instance().raw_instance(),
                hal.raw_physical_device(),
            )
        };
        Some(adapter.id())
    });
    Worker::start(adapter, open).map_err(|error| error.to_string())
}

impl shader::Primitive for Viewer {
    type Pipeline = Pipeline;

    fn prepare(
        &self,
        pipeline: &mut Pipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &Rectangle,
        _: &shader::Viewport,
    ) {
        let Some((open, frame_interval)) = &self.driver else {
            return;
        };
        let redraw_at = self.redraw_at.unwrap_or_else(Instant::now);
        if redraw_at < pipeline.next_frame {
            return;
        }
        if pipeline.worker.is_none() {
            if self.shared.lock().expect("graph snapshot").error.is_some() {
                return;
            }
            match start_worker(device, open.clone()) {
                Ok(worker) => pipeline.worker = Some(worker),
                Err(error) => {
                    self.shared.lock().expect("graph snapshot").error = Some(error);
                    return;
                }
            }
        }
        match pipeline.update(device, queue, &self.shared) {
            Ok(Some(frame)) => {
                pipeline.next_frame = redraw_at + *frame_interval;
                let mut shared = self.shared.lock().expect("graph snapshot");
                if let Some(graph) = frame.graph {
                    shared.scene = Some(Scene::from_description(graph));
                }
                shared.node_errors.extend(frame.errors);
                shared.values = frame.values;
                shared.displayable = frame.displayable;
            }
            Ok(None) => {}
            Err(error) => {
                eprintln!("Kaleido Studio: {error}");
                self.shared.lock().expect("graph snapshot").error = Some(error);
                pipeline.worker = None;
            }
        }
    }

    fn draw(&self, pipeline: &Pipeline, pass: &mut wgpu::RenderPass<'_>) -> bool {
        if let Some(preview) = self.port.and_then(|port| pipeline.previews.get(&port)) {
            pass.set_pipeline(&pipeline.render_pipeline);
            pass.set_bind_group(0, &preview.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        true
    }
}

impl Pipeline {
    fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shared: &Shared,
    ) -> Result<Option<PreviewFrame>, String> {
        let worker = self.worker.as_ref().expect("preview worker running");
        let Some(mut frame) = worker.next()? else {
            return Ok(None);
        };
        self.previews
            .retain(|port, _| frame.textures.contains_key(port));
        let mut released = HashMap::new();
        for (port, texture) in frame.textures.drain() {
            match texture {
                PublishedTexture::Shared { image, ready } => {
                    if let Some(image) = image {
                        let imported = PreviewTexture::import(device, queue, &self.layout, image)
                            .map_err(|error| error.to_string())?;
                        self.previews.insert(port, imported);
                    }
                    let preview = self.previews.get(&port).ok_or("missing preview image")?;
                    let release = preview
                        .copy(device, queue, ready)
                        .map_err(|error| error.to_string())?;
                    released.insert(port, release);
                }
                PublishedTexture::Rgba8 {
                    size: [width, height],
                    bytes_per_row,
                    pixels,
                } => {
                    let size = wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    };
                    let preview = self
                        .previews
                        .entry(port)
                        .or_insert_with(|| PreviewTexture::new(device, &self.layout, size, None));
                    if preview.texture.size() != size {
                        *preview = PreviewTexture::new(device, &self.layout, size, None);
                    }
                    queue.write_texture(
                        preview.texture.as_image_copy(),
                        &pixels,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(bytes_per_row),
                            rows_per_image: None,
                        },
                        size,
                    );
                }
            }
        }
        let snapshot = shared.lock().expect("graph snapshot");
        worker.release(Acknowledgement {
            releases: released,
            open_previews: snapshot
                .preview_windows
                .keys()
                .copied()
                .chain(snapshot.detail_previews.iter().copied())
                .collect(),
        })?;
        Ok(Some(frame))
    }
}

struct PreviewTexture {
    image: Option<Arc<Image>>,
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

impl PreviewTexture {
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        size: wgpu::Extent3d,
        image: Option<Arc<Image>>,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Kaleido preview display texture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Kaleido preview bindings"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        Self {
            bind_group,
            image,
            texture,
        }
    }

    fn import(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        shared: SharedImage,
    ) -> Result<Self, Error> {
        let [width, height] = shared.size();
        let image = {
            // SAFETY: the native image will be owned by this viewer device.
            let hal = unsafe { device.as_hal::<Vulkan>() }.ok_or(Error::WrongAdapter)?;
            linux::import_image(&native(&hal), shared)?
        };
        let preview = Self::new(
            device,
            layout,
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            Some(image),
        );
        let view = preview.texture.create_view(&Default::default());
        // Initialize wgpu's texture tracking before a raw copy first writes the pixels.
        let mut initialize = device.create_command_encoder(&Default::default());
        initialize.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        queue.submit([initialize.finish()]);
        Ok(preview)
    }

    fn copy(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        ready: SyncToken,
    ) -> Result<SyncToken, Error> {
        let image = self
            .image
            .as_ref()
            .ok_or(Error::Unsupported("missing shared preview image"))?;
        let texture = &self.texture;
        let mut prepare = device.create_command_encoder(&Default::default());
        prepare.transition_resources(
            std::iter::empty(),
            [wgpu::TextureTransition {
                texture,
                selector: None,
                state: wgpu::TextureUses::COPY_DST,
            }]
            .into_iter(),
        );
        let mut copy = device.create_command_encoder(&Default::default());
        let (wait, signal) = {
            let hal = unsafe { device.as_hal::<Vulkan>() }.ok_or(Error::WrongAdapter)?;
            let native = native(&hal);
            // SAFETY: both images belong to this viewer device. Its Iced compositor submits
            // only on this event-loop thread. The producer FD precedes this copy on the queue.
            let target = unsafe {
                texture
                    .as_hal::<Vulkan>()
                    .expect("Vulkan local texture")
                    .raw_handle()
            };
            unsafe {
                copy.as_hal_mut::<Vulkan, _, _>(|encoder| {
                    native.read_image(encoder.expect("Vulkan encoder").raw_handle(), image, target);
                });
            }
            let signal = linux::signal(&native)?;
            let wait = unsafe { linux::enqueue_wait(&native, ready) }?;
            let raw_queue = unsafe { queue.as_hal::<Vulkan>() }.expect("Vulkan viewer queue");
            raw_queue.add_signal_semaphore(signal.raw, None);
            (wait, signal)
        };
        // In wgpu 27 deferred transitions and native copy commands need separate command buffers.
        queue.submit([prepare.finish(), copy.finish()]);
        let released = unsafe { signal.export() };
        let image = image.clone();
        let texture = texture.clone();
        queue.on_submitted_work_done(move || drop((wait, signal, image, texture)));
        released
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }
}

fn native(device: &hal::Device) -> vulkan::Device<'_> {
    // SAFETY: all handles come from a live Iced Vulkan device initialized for FD interop.
    unsafe {
        vulkan::Device::new(
            device.raw_device(),
            device.shared_instance().raw_instance(),
            device.raw_physical_device(),
            device.raw_queue(),
            device.queue_family_index(),
        )
    }
}
