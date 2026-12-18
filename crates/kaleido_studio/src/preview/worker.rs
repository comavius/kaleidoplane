use std::{
    collections::HashMap,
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

type TextureReleases = HashMap<OutputPort, SyncToken>;

pub(super) struct PreviewFrame {
    pub graph: Option<GraphDescription>,
    pub errors: Vec<String>,
    pub values: HashMap<OutputPort, OutputValue>,
    pub textures: HashMap<OutputPort, PublishedTexture>,
}

pub(super) struct PublishedTexture {
    pub image: Option<SharedImage>,
    pub ready: SyncToken,
}

pub(super) struct Worker {
    released: Option<mpsc::Sender<TextureReleases>>,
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

    pub(super) fn release(&self, released: TextureReleases) -> Result<(), String> {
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
    acknowledgements: mpsc::Receiver<TextureReleases>,
) -> RenderResult<()> {
    let (device, queue) = futures::executor::block_on(producer::open_device(adapter))?;
    let mut session = open(device.clone(), queue.clone())?;
    let mut writers: HashMap<OutputPort, ([u32; 2], PreviewWriter)> = HashMap::new();
    let mut released = TextureReleases::new();
    loop {
        let frame = session.next_frame()?;
        let mut preview = PreviewFrame {
            graph: frame.graph,
            errors: frame.errors,
            values: frame.values,
            textures: HashMap::new(),
        };

        for output in frame.textures {
            let port = output.port;
            let texture = output.texture;
            let size = [texture.width(), texture.height()];
            if adapter.is_none() || !can_share(&texture) {
                if let Some(OutputValue::Texture { width, height }) = preview.values.get(&port) {
                    let text = format!("{width} × {height}\nPreview unavailable");
                    preview.values.insert(port, OutputValue::Text(text));
                }
                continue;
            }

            let mut image = None;
            let mut release = released.remove(&port);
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
                .insert(port, PublishedTexture { image, ready });
        }
        writers.retain(|port, _| preview.textures.contains_key(port));

        if published.send(Ok(preview)).is_err() {
            break;
        }
        match acknowledgements.recv() {
            Ok(fences) => released = fences,
            Err(_) => break,
        }
    }
    Ok(())
}

fn can_share(texture: &wgpu::Texture) -> bool {
    texture.dimension() == wgpu::TextureDimension::D2
        && texture.format() == wgpu::TextureFormat::Rgba8Unorm
        && texture.sample_count() == 1
        && texture.depth_or_array_layers() == 1
        && texture.usage().contains(wgpu::TextureUsages::COPY_SRC)
}
