use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, mpsc},
    thread::{self, JoinHandle},
};

use kaleido_core::{
    graph::OutputPort,
    renderer::{GraphDescription, OutputValue, RenderResult, RenderSessionFactory},
};
use wgpu_renderer as wgpu;

use super::{
    linux::{SharedImage, SyncToken},
    producer::{self, PreviewWriter},
    vulkan::AdapterId,
};

#[derive(Default)]
pub(super) struct Acknowledgement {
    pub releases: HashMap<OutputPort, SyncToken>,
    pub open_previews: HashSet<OutputPort>,
}

pub(super) struct PreviewFrame {
    pub graph: Option<GraphDescription>,
    pub errors: Vec<String>,
    pub values: HashMap<OutputPort, OutputValue>,
    pub textures: HashMap<OutputPort, PublishedTexture>,
    pub displayable: HashSet<OutputPort>,
}

pub(super) enum PublishedTexture {
    Shared {
        image: Option<SharedImage>,
        ready: SyncToken,
    },
    Rgba8 {
        size: [u32; 2],
        bytes_per_row: u32,
        pixels: Vec<u8>,
    },
}

pub(super) struct Worker {
    released: Option<mpsc::Sender<Acknowledgement>>,
    frames: Mutex<mpsc::Receiver<Result<PreviewFrame, String>>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub(super) fn start(
        adapter: Option<AdapterId>,
        open: RenderSessionFactory,
    ) -> std::io::Result<Self> {
        let (published, frames) = mpsc::channel();
        let (released, acknowledgements) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("kaleido-renderer".into())
            .spawn(move || {
                if let Err(error) = run(adapter, open, &published, acknowledgements) {
                    let _ = published.send(Err(error.to_string()));
                }
            })?;
        Ok(Self {
            released: Some(released),
            frames: Mutex::new(frames),
            thread: Some(thread),
        })
    }

    pub(super) fn next(&self) -> Result<Option<PreviewFrame>, String> {
        match self.frames.lock().expect("preview channel").try_recv() {
            Ok(frame) => frame.map(Some),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err("Preview renderer stopped".into()),
        }
    }

    pub(super) fn release(&self, released: Acknowledgement) -> Result<(), String> {
        self.released
            .as_ref()
            .expect("preview worker running")
            .send(released)
            .map_err(|_| "Preview renderer stopped".into())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        drop(self.released.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(
    adapter: Option<AdapterId>,
    open: RenderSessionFactory,
    published: &mpsc::Sender<Result<PreviewFrame, String>>,
    acknowledgements: mpsc::Receiver<Acknowledgement>,
) -> RenderResult<()> {
    let (device, queue) = futures::executor::block_on(producer::open_device(adapter))?;
    let mut session = open(device.clone(), queue.clone())?;
    let mut writers: HashMap<OutputPort, ([u32; 2], PreviewWriter)> = HashMap::new();
    let mut acknowledged = Acknowledgement::default();
    loop {
        let frame = session.next_frame()?;
        let mut preview = PreviewFrame {
            graph: frame.graph,
            errors: frame.errors,
            values: frame.values,
            textures: HashMap::new(),
            displayable: HashSet::new(),
        };

        for output in frame.textures {
            let port = output.port;
            let texture = output.texture;
            let size = [texture.width(), texture.height()];
            let displayable = can_share(&texture);
            if displayable {
                preview.displayable.insert(port);
            }
            if adapter.is_none() && displayable && acknowledged.open_previews.contains(&port) {
                preview
                    .textures
                    .insert(port, read_pixels(&device, &queue, &texture)?);
                continue;
            }
            if adapter.is_none() || !displayable {
                if let Some(OutputValue::Texture { width, height }) = preview.values.get(&port) {
                    let text = format!("{width} × {height}\nPreview unavailable");
                    preview.values.insert(port, OutputValue::Text(text));
                }
                continue;
            }

            let mut image = None;
            let mut release = acknowledged.releases.remove(&port);
            if writers
                .get(&port)
                .is_none_or(|(previous, _)| *previous != size)
            {
                let (writer, shared) = PreviewWriter::open(&device, &queue, size)?;
                writers.insert(port, (size, writer));
                image = Some(shared);
                release = None;
            }
            let (_, writer) = writers.get_mut(&port).expect("preview writer");
            // SAFETY: both the session and the publisher submit on this worker's queue.
            // The viewer sends a release for each image it copied before requesting another frame.
            let ready = unsafe { writer.publish(&texture, release) }?;
            preview
                .textures
                .insert(port, PublishedTexture::Shared { image, ready });
        }
        writers.retain(|port, _| preview.textures.contains_key(port));

        if published.send(Ok(preview)).is_err() {
            break;
        }
        match acknowledgements.recv() {
            Ok(frame) => acknowledged = frame,
            Err(_) => break,
        }
    }
    Ok(())
}

fn read_pixels(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
) -> RenderResult<PublishedTexture> {
    let size = texture.size();
    let alignment = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let bytes_per_row = (size.width * 4).div_ceil(alignment) * alignment;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Kaleido pop-out preview readback"),
        size: u64::from(bytes_per_row) * u64::from(size.height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: None,
            },
        },
        size,
    );
    let submission = queue.submit([encoder.finish()]);
    let (send, receive) = mpsc::channel();
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = send.send(result);
    });
    device.poll(wgpu::PollType::Wait {
        submission_index: Some(submission),
        timeout: None,
    })?;
    receive.recv()??;
    let pixels = slice.get_mapped_range()?.to_vec();
    buffer.unmap();
    Ok(PublishedTexture::Rgba8 {
        size: [size.width, size.height],
        bytes_per_row,
        pixels,
    })
}

fn can_share(texture: &wgpu::Texture) -> bool {
    texture.dimension() == wgpu::TextureDimension::D2
        && texture.format() == wgpu::TextureFormat::Rgba8Unorm
        && texture.sample_count() == 1
        && texture.depth_or_array_layers() == 1
        && texture.usage().contains(wgpu::TextureUsages::COPY_SRC)
}
