#![cfg(target_os = "wasi")]

use bevy::{
    camera::{ClearColorConfig, RenderTarget},
    prelude::*,
    render::{
        RenderApp, RenderPlugin,
        render_asset::RenderAssets,
        renderer::{RenderAdapter, RenderAdapterInfo, RenderDevice, RenderInstance, RenderQueue},
        settings::RenderCreation,
        texture::GpuImage,
    },
    window::ExitCondition,
};
use kaleido_plugin_wasm::{Operator, data, export_operator};

const WIDTH: u32 = 480;
const HEIGHT: u32 = 320;

struct FloatingTriangles;

struct Scene {
    app: App,
    target: Handle<Image>,
    triangles: [Entity; 3],
}

thread_local! {
    static SCENE: std::cell::RefCell<Option<Scene>> = const { std::cell::RefCell::new(None) };
}

impl Operator for FloatingTriangles {
    async fn evaluate() -> Result<(), String> {
        let time = match data::input_value(0) {
            Some(data::Value::Float(seconds)) => seconds,
            _ => return Err("expected elapsed seconds at input port 0".into()),
        };
        let (mut scene, updates) = match SCENE.take() {
            Some(scene) => (scene, 1),
            // Give Bevy several updates to prepare GPU assets and pipelines at startup.
            None => (Scene::new().await?, 6),
        };
        scene.animate(time);
        for _ in 0..updates {
            scene.app.update();
            wasdk::yield_async().await;
        }
        scene.output()?;
        SCENE.set(Some(scene));
        Ok(())
    }
}

impl Scene {
    async fn new() -> Result<Self, String> {
        let instance = wasdk_wgpu::instance();
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await
            .map_err(|error| error.to_string())?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_limits: wgpu::Limits::default().or_worse_values_from(&adapter.limits()),
                ..default()
            })
            .await
            .map_err(|error| error.to_string())?;

        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: None,
                    exit_condition: ExitCondition::DontExit,
                    ..default()
                })
                .set(RenderPlugin {
                    render_creation: RenderCreation::manual(
                        RenderDevice::new(device),
                        RenderQueue::new(queue),
                        RenderAdapterInfo::new(adapter.get_info()),
                        RenderAdapter::new(adapter),
                        RenderInstance::new(instance),
                    ),
                    synchronous_pipeline_compilation: true,
                    ..default()
                }),
        );
        app.finish();
        app.cleanup();
        let mut image =
            Image::new_target_texture(WIDTH, HEIGHT, wgpu::TextureFormat::Rgba8Unorm, None);
        image.data = None;
        image.texture_descriptor.usage |= wgpu::TextureUsages::COPY_SRC;
        let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        app.world_mut().spawn((
            Camera2d,
            Camera {
                clear_color: ClearColorConfig::Custom(Color::linear_rgb(0.035, 0.05, 0.10)),
                ..default()
            },
            RenderTarget::Image(target.clone().into()),
        ));
        let triangles = spawn_triangles(app.world_mut());

        Ok(Self {
            app,
            target,
            triangles,
        })
    }

    fn animate(&mut self, time: f32) {
        let world = self.app.world_mut();
        for (index, entity) in self.triangles.into_iter().enumerate() {
            let phase = time * 1.6 + index as f32 * 2.0;
            let x = (index as f32 - 1.0) * 112.0 + 10.0 * phase.cos();
            let y = 42.0 * phase.sin();
            let mut transform = world
                .get_mut::<Transform>(entity)
                .expect("triangle transform");
            *transform = Transform::from_xyz(x, y, 0.0)
                .with_rotation(Quat::from_rotation_z(0.35 * phase.sin()));
        }
    }

    fn output(&self) -> Result<(), String> {
        let image = self
            .app
            .sub_app(RenderApp)
            .world()
            .resource::<RenderAssets<GpuImage>>()
            .get(&self.target)
            .ok_or("Bevy did not prepare the camera texture")?;
        let texture = image
            .texture
            .as_custom::<wasdk_wgpu::WasdkTexture>()
            .ok_or("expected a WASI WebGPU texture")?;
        data::output_texture(0, texture.gpu_texture());
        Ok(())
    }
}

fn spawn_triangles(world: &mut World) -> [Entity; 3] {
    let mesh = world.resource_mut::<Assets<Mesh>>().add(Triangle2d::new(
        Vec2::new(0.0, 36.0),
        Vec2::new(-32.0, -22.0),
        Vec2::new(32.0, -22.0),
    ));
    [
        Color::srgb(1.0, 0.36, 0.18),
        Color::srgb(0.22, 0.89, 0.74),
        Color::srgb(0.66, 0.51, 1.0),
    ]
    .map(|color| {
        let material = world.resource_mut::<Assets<ColorMaterial>>().add(color);
        world
            .spawn((Mesh2d(mesh.clone()), MeshMaterial2d(material)))
            .id()
    })
}

export_operator!(FloatingTriangles);
