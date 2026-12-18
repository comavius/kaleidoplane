use std::{
    ffi::OsStr,
    fs, io,
    path::Path,
    time::{Duration, Instant},
};

use kaleido_core::{
    data::Data,
    data_spec::{DataSpec, GpuDataSpec, gpu_texture_2d::GpuTexture2DDataSpec},
    graph::{Edge, Graph, InputPort, NodeId, OutputPort},
    operator::{EvaluationResult, InputRequirement, Operator, PortSpecs},
    renderer::{RenderResult, RenderSession},
};
use kaleido_operator_wasm::WasmPlugin;
use kaleido_renderer::{GraphSession, Renderer, operator_examples::ConstantF32};
use wasmparser::Parser;
use wit_component::ComponentEncoder;

pub(crate) struct TexturePlugin {
    plugin: WasmPlugin,
    name: String,
    size: [u32; 2],
    with_time: bool,
    reuse_instance: bool,
}

impl TexturePlugin {
    pub(crate) fn load(
        path: &Path,
        size: &OsStr,
        with_time: bool,
        reuse_instance: bool,
    ) -> RenderResult<Self> {
        let size = parse_size(size)
            .ok_or("texture size must be <width>x<height> with positive integers")?;
        eprintln!("Preparing Wasm plugin {}…", path.display());
        let started = Instant::now();
        let bytes = fs::read(path).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("could not read {}: {error}", path.display()),
            )
        })?;
        let component = if Parser::is_core_wasm(&bytes) {
            ComponentEncoder::default()
                .module(&bytes)
                .and_then(|encoder| encoder.adapter("wasi_snapshot_preview1", wasi_preview1_component_adapter_provider::WASI_SNAPSHOT_PREVIEW1_REACTOR_ADAPTER))
                .and_then(|encoder| encoder.validate(true).encode())
                .map_err(|error| format!("could not componentize {}: {error:#}", path.display()))?
        } else if Parser::is_component(&bytes) {
            bytes
        } else {
            return Err(format!(
                "{} is not a WebAssembly module or component",
                path.display()
            )
            .into());
        };
        let name = path
            .file_stem()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        eprintln!("Compiling {name} with Wasmtime…");
        let plugin = WasmPlugin::compile(component)?;
        eprintln!(
            "Wasm plugin {name} ready in {:.1}s",
            started.elapsed().as_secs_f64()
        );
        Ok(Self {
            plugin,
            name,
            size,
            with_time,
            reuse_instance,
        })
    }

    pub(crate) fn open(
        &self,
        device: wgpu::Device,
        queue: wgpu::Queue,
    ) -> RenderResult<Box<dyn RenderSession>> {
        let renderer = Renderer::from_device(device, queue);
        Ok(Box::new(self.session(renderer)?))
    }

    pub(crate) fn render_once(&self) -> RenderResult<()> {
        let renderer = futures::executor::block_on(Renderer::new())?;
        let device = renderer.device().clone();
        let mut session = self.session(renderer)?;
        let frame = session.next_frame()?;
        device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_secs(10)),
        })?;
        if !frame.errors.is_empty() {
            return Err(frame.errors.join("\n").into());
        }
        let output = frame
            .textures
            .first()
            .ok_or("Wasm did not produce a texture")?;
        println!(
            "{}: output {} is a {} × {} {:?} texture",
            self.name,
            output.port.index,
            output.texture.width(),
            output.texture.height(),
            output.texture.format(),
        );
        Ok(())
    }

    fn session(&self, renderer: Renderer) -> RenderResult<GraphSession> {
        let [width, height] = self.size;
        let time_spec = ConstantF32(0.0).port_specs().outputs[0];
        let inputs = if self.with_time {
            vec![(time_spec, InputRequirement::Required)]
        } else {
            vec![]
        };
        let operator = self.plugin.attach(
            renderer.device(),
            renderer.queue(),
            &self.name,
            PortSpecs {
                inputs,
                outputs: vec![DataSpec::Gpu(GpuDataSpec::Texture2D(
                    GpuTexture2DDataSpec {
                        width: width as usize,
                        height: height as usize,
                        element_size: 4,
                    },
                ))],
            },
            Duration::from_secs(2),
        )?;
        let operator = if self.reuse_instance {
            operator.reuse_instance()
        } else {
            operator
        };
        let mut graph = Graph::default();
        let node = NodeId(0);
        graph.nodes.insert(node, Box::new(operator));
        if self.with_time {
            let clock = NodeId(1);
            graph
                .nodes
                .insert(clock, Box::new(ElapsedTime(Instant::now())));
            graph.edges.push(Edge {
                source: OutputPort {
                    node: clock,
                    index: 0,
                },
                destination: InputPort { node, index: 0 },
            });
        }
        Ok(GraphSession::new(renderer, graph))
    }
}

struct ElapsedTime(Instant);

impl Operator for ElapsedTime {
    fn display_name(&self) -> &str {
        "Elapsed time (s)"
    }

    fn port_specs(&self) -> PortSpecs {
        ConstantF32(0.0).port_specs()
    }

    fn evaluate(&self, device: &wgpu::Device, inputs: Vec<Option<Data>>) -> EvaluationResult {
        ConstantF32(self.0.elapsed().as_secs_f32()).evaluate(device, inputs)
    }
}

fn parse_size(size: &OsStr) -> Option<[u32; 2]> {
    let (width, height) = size.to_str()?.split_once('x')?;
    let size = [width.parse().ok()?, height.parse().ok()?];
    size.iter().all(|&dimension| dimension > 0).then_some(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a built Bevy Wasm example and a wgpu adapter"]
    fn bevy_camera_texture_contains_animated_triangles() {
        let path = std::env::var_os("KALEIDO_BEVY_PLUGIN").expect("set KALEIDO_BEVY_PLUGIN");
        let mut plugin =
            TexturePlugin::load(Path::new(&path), OsStr::new("480x320"), true, true).unwrap();
        let renderer = futures::executor::block_on(Renderer::new()).unwrap();
        let device = renderer.device().clone();
        let queue = renderer.queue().clone();
        let mut session = plugin.session(renderer).unwrap();
        let sample = |session: &mut GraphSession| {
            let started = Instant::now();
            let frame = session.next_frame().unwrap();
            let recorded = started.elapsed();
            let texture = &frame.textures[0].texture;
            let stride = (texture.width() * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(stride * texture.height()),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(stride),
                        rows_per_image: None,
                    },
                },
                texture.size(),
            );
            queue.submit([encoder.finish()]);
            let slice = buffer.slice(..);
            let (send, receive) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |result| {
                send.send(result).unwrap()
            });
            device
                .poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: Some(Duration::from_secs(10)),
                })
                .unwrap();
            receive.recv().unwrap().unwrap();
            let pixels = slice.get_mapped_range().unwrap();
            let background = &pixels[..4];
            assert!(
                background[2] > background[0] && background[3] == 255,
                "{background:?}"
            );
            let lit: Vec<_> = pixels
                .chunks_exact(stride as usize)
                .enumerate()
                .flat_map(|(row, bytes)| {
                    bytes[..texture.width() as usize * 4]
                        .chunks_exact(4)
                        .enumerate()
                        .filter_map(move |(col, rgba)| {
                            (rgba.iter().take(3).any(|channel| *channel > 100))
                                .then_some((row, col))
                        })
                })
                .collect();
            assert!(
                lit.len() > 1000,
                "expected visible triangles, found {} pixels",
                lit.len()
            );
            (lit, recorded)
        };
        let (first, initial) = sample(&mut session);
        std::thread::sleep(Duration::from_millis(150));
        let (second, _) = sample(&mut session);
        assert_ne!(second, first);
        let mut reused: Vec<_> = (0..5).map(|_| sample(&mut session).1).collect();
        reused.sort_unstable();
        plugin.reuse_instance = false;
        let mut fresh_session = plugin
            .session(Renderer::from_device(device.clone(), queue.clone()))
            .unwrap();
        let mut fresh: Vec<_> = (0..5).map(|_| sample(&mut fresh_session).1).collect();
        fresh.sort_unstable();
        eprintln!(
            "Bevy graph recording: initial {:?}, reused median {:?}, fresh median {:?}",
            initial, reused[2], fresh[2]
        );
    }
}
