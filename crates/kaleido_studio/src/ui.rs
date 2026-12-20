use std::collections::HashMap;

use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        pipelined_rendering::PipelinedRenderingPlugin,
        render_asset::{RenderAssets, prepare_assets},
        renderer::{RenderDevice, RenderQueue},
        texture::GpuImage,
    },
    window::{PresentMode, PrimaryWindow, RawHandleWrapper, RawHandleWrapperHolder, WindowWrapper},
};
use kaleido_renderer::{RenderResult, RendererFrame};
use winit::{
    dpi::PhysicalSize,
    window::{Window as NativeWindow, WindowId},
};

pub(super) struct StudioUi {
    pub app: App,
    window: WindowWrapper<NativeWindow>,
    window_entity: Entity,
}

#[derive(Component)]
pub(super) struct PreviewSprite {
    index: usize,
    pub(super) pending: Option<RendererFrame>,
}

impl PreviewSprite {
    pub fn new(index: usize) -> Self {
        Self {
            index,
            pending: None,
        }
    }

    pub fn receive(&mut self, mut frame: RendererFrame) {
        if let Some(mut previous) = self.pending.take() {
            frame.graph = frame.graph.or(previous.graph);
            previous.errors.append(&mut frame.errors);
            frame.errors = previous.errors;
        }
        self.pending = Some(frame);
    }
}

#[derive(Component, Default)]
struct PreviewSource(Option<(wgpu::Texture, Handle<Image>)>);

#[derive(Resource, Default)]
struct PreviewCopies(HashMap<Entity, (wgpu::Texture, Handle<Image>)>);

impl StudioUi {
    pub fn new(window: NativeWindow) -> RenderResult<Self> {
        let window = WindowWrapper::new(window);
        let handle = RawHandleWrapper::new(&window)?;
        let size = window.inner_size();
        let mut app = App::new();
        let mut bevy_window = Window {
            title: "Kaleido Studio".into(),
            present_mode: PresentMode::AutoNoVsync,
            ..default()
        };
        bevy_window
            .resolution
            .set_scale_factor(window.scale_factor() as f32);
        bevy_window
            .resolution
            .set_physical_resolution(size.width, size.height);

        // Bevy needs the window handle before its render plugin selects a wgpu adapter.
        let window_entity = app
            .world_mut()
            .spawn((
                bevy_window,
                PrimaryWindow,
                RawHandleWrapperHolder(bevy::platform::sync::Arc::new(
                    bevy::platform::sync::Mutex::new(Some(handle.clone())),
                )),
                handle,
            ))
            .id();
        let mut plugins = DefaultPlugins.set(WindowPlugin {
            primary_window: None,
            ..default()
        });
        // Keep the preview copy and its presentation on the same render update.
        if plugins.contains::<PipelinedRenderingPlugin>() {
            plugins = plugins.disable::<PipelinedRenderingPlugin>();
        }
        app.add_plugins(plugins)
            .insert_resource(ClearColor(Color::srgb(0.07, 0.08, 0.10)))
            .add_systems(Update, (show_frames, layout_previews));
        app.sub_app_mut(RenderApp)
            .init_resource::<PreviewCopies>()
            .add_systems(ExtractSchedule, extract_preview_copies)
            .add_systems(
                Render,
                copy_previews
                    .in_set(RenderSystems::PrepareAssets)
                    .after(prepare_assets::<GpuImage>),
            );
        app.finish();
        app.cleanup();
        app.world_mut().spawn(Camera2d);

        Ok(Self {
            app,
            window,
            window_entity,
        })
    }

    pub fn add_preview(&mut self, index: usize) -> Entity {
        self.app
            .world_mut()
            .spawn((
                PreviewSprite::new(index),
                PreviewSource::default(),
                Sprite::default(),
                Visibility::Hidden,
            ))
            .id()
    }

    pub fn device_and_queue(&self) -> (wgpu::Device, wgpu::Queue) {
        let world = self.app.world();
        (
            world.resource::<RenderDevice>().wgpu_device().clone(),
            (**world.resource::<RenderQueue>()).clone(),
        )
    }

    pub fn window_id(&self) -> WindowId {
        self.window.id()
    }

    pub fn sync_size(&mut self) {
        self.resize(self.window.inner_size());
    }

    pub fn resize(&mut self, size: PhysicalSize<u32>) {
        let mut entity = self.app.world_mut().entity_mut(self.window_entity);
        let mut window = entity.get_mut::<Window>().expect("Studio window");
        window
            .resolution
            .set_scale_factor(self.window.scale_factor() as f32);
        window
            .resolution
            .set_physical_resolution(size.width, size.height);
    }
}

fn show_frames(
    mut images: ResMut<Assets<Image>>,
    mut previews: Query<(
        &mut PreviewSprite,
        &mut Sprite,
        &mut Visibility,
        &mut PreviewSource,
    )>,
) {
    for (mut preview, mut sprite, mut visibility, mut source) in &mut previews {
        let Some(frame) = preview.pending.take() else {
            continue;
        };
        for error in &frame.errors {
            eprintln!("Kaleido Studio renderer {}: {error}", preview.index + 1);
        }
        let output = frame
            .textures
            .into_iter()
            .filter(|output| can_preview(&output.texture))
            .min_by_key(|output| (output.port.node.0, output.port.index));
        let Some(output) = output else {
            *visibility = Visibility::Hidden;
            source.0 = None;
            continue;
        };
        let size = output.texture.size();
        if sprite.image == Handle::default()
            || images
                .get(&sprite.image)
                .is_none_or(|image| image.texture_descriptor.size != size)
        {
            // Sample the display-encoded preview in linear space.
            let mut image = Image::new_uninit(
                size,
                wgpu::TextureDimension::D2,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                RenderAssetUsages::default(),
            );
            image.texture_descriptor.usage |= wgpu::TextureUsages::COPY_DST;
            sprite.image = images.add(image);
        }
        let dimensions = Vec2::new(size.width as f32, size.height as f32);
        sprite.custom_size = Some(dimensions / dimensions.max_element());
        *visibility = Visibility::Visible;
        source.0 = Some((output.texture, sprite.image.clone()));
    }
}

fn layout_previews(
    window: Single<&Window, With<PrimaryWindow>>,
    mut previews: Query<(&PreviewSprite, &mut Transform)>,
) {
    let count = previews.iter().len();
    if count == 0 {
        return;
    }

    let columns = (count as f32).sqrt().ceil() as usize;
    let rows = count.div_ceil(columns);
    let spacing = (window.width() / columns as f32)
        .min(window.height() / rows as f32)
        .min(372.0);
    let scale = spacing - (spacing * 0.1).min(12.0);
    for (preview, mut transform) in &mut previews {
        let row = preview.index / columns;
        let column = preview.index % columns;
        let row_count = (count - row * columns).min(columns);
        transform.translation = Vec3::new(
            spacing * (column as f32 - (row_count - 1) as f32 / 2.0),
            spacing * ((rows - 1) as f32 / 2.0 - row as f32),
            0.0,
        );
        transform.scale = Vec3::new(scale, scale, 1.0);
    }
}

fn extract_preview_copies(
    sources: Extract<Query<(Entity, &PreviewSource), Changed<PreviewSource>>>,
    mut copies: ResMut<PreviewCopies>,
) {
    for (entity, source) in &sources {
        if let Some(copy) = &source.0 {
            copies.0.insert(entity, copy.clone());
        } else {
            copies.0.remove(&entity);
        }
    }
}

fn can_preview(texture: &wgpu::Texture) -> bool {
    texture.dimension() == wgpu::TextureDimension::D2
        && texture.format() == wgpu::TextureFormat::Rgba8Unorm
        && texture.sample_count() == 1
        && texture.depth_or_array_layers() == 1
        && texture.usage().contains(wgpu::TextureUsages::COPY_SRC)
}

fn copy_previews(
    mut copies: ResMut<PreviewCopies>,
    images: Res<RenderAssets<GpuImage>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) {
    let mut encoder = None;
    copies.0.retain(|_, (source, image)| {
        let Some(target) = images.get(&*image) else {
            return true;
        };
        let encoder = encoder.get_or_insert_with(|| {
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Kaleido preview copies"),
            })
        });
        encoder.copy_texture_to_texture(
            source.as_image_copy(),
            target.texture.as_image_copy(),
            source.size(),
        );
        false
    });
    if let Some(encoder) = encoder {
        queue.submit([encoder.finish()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaleido_renderer::GraphDescription;

    #[test]
    fn a_preview_keeps_its_unread_graph_and_errors_when_replacing_a_frame() {
        let mut preview = PreviewSprite::new(0);
        preview.receive(RendererFrame {
            graph: Some(GraphDescription {
                operators: Vec::new(),
                edges: Vec::new(),
            }),
            errors: vec!["first error".into()],
            values: Default::default(),
            textures: Vec::new(),
        });
        preview.receive(RendererFrame {
            graph: None,
            errors: vec!["second error".into()],
            values: Default::default(),
            textures: Vec::new(),
        });

        let pending = preview.pending.unwrap();
        assert!(pending.graph.is_some());
        assert_eq!(pending.errors, ["first error", "second error"]);
    }
}
