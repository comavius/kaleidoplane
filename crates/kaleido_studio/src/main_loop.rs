use std::time::{Duration, Instant};

use bevy::{
    app::{AppExit, PluginsState},
    prelude::*,
};
use kaleido_renderer::{RenderFailure, RenderResult, RendererFrame, demo_app};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{WindowAttributes, WindowId},
};

use crate::ui::{PreviewSprite, StudioUi};

const DEMO_RENDERERS: usize = 2;
const RENDERER_INTERVAL: Duration = Duration::from_millis(400);

/// Installs Studio's window runner and schedules its UI and demo renderer apps.
pub struct KaleidoStudioPlugin;

impl Plugin for KaleidoStudioPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (update_renderers, update_ui).chain())
            .set_runner(|app| match run_window_loop(app) {
                Ok(exit) => exit,
                Err(error) => {
                    eprintln!("Kaleido Studio: {error}");
                    AppExit::error()
                }
            });
    }
}

#[derive(Resource)]
struct Cadence {
    interval: Duration,
    next: Option<Instant>,
}

impl Cadence {
    fn new(interval: Duration, now: Instant) -> Self {
        Self {
            interval,
            next: Some(now),
        }
    }

    fn reserve_next(mut cadence: ResMut<Self>) {
        cadence.advance(Instant::now());
    }

    fn advance(&mut self, now: Instant) {
        // Skip missed ticks so a late update cannot trigger a burst of work.
        self.next = self
            .next
            .and_then(|last| last.checked_add(self.interval))
            .filter(|&next| next > now)
            .or_else(|| now.checked_add(self.interval));
    }
}

struct ChildApps {
    renderers: Vec<RendererApp>,
    ui: StudioUi,
    next_ui: Option<Instant>,
}

struct RendererApp {
    app: App,
    preview: Entity,
    next: Option<Instant>,
}

impl ChildApps {
    fn next(&self) -> Option<Instant> {
        self.next_ui
            .into_iter()
            .chain(self.renderers.iter().filter_map(|renderer| renderer.next))
            .min()
    }
}

fn update_renderers(mut apps: NonSendMut<ChildApps>) {
    let ChildApps { renderers, ui, .. } = &mut *apps;
    advance_renderers(renderers, ui.app.world_mut(), Instant::now());
}

fn advance_renderers(renderers: &mut [RendererApp], ui: &mut World, now: Instant) {
    for renderer in renderers {
        if renderer.next.is_none_or(|next| now < next) {
            continue;
        }

        renderer.app.update();
        let world = renderer.app.world_mut();
        renderer.next = world.resource::<Cadence>().next;
        let mut preview = ui
            .get_mut::<PreviewSprite>(renderer.preview)
            .expect("renderer preview");
        if let Some(RenderFailure(error)) = world.remove_resource::<RenderFailure>() {
            renderer.next = None;
            preview.receive(RendererFrame {
                graph: None,
                errors: vec![error.to_string()],
                values: Default::default(),
                textures: Vec::new(),
            });
        } else if let Some(frame) = world.remove_resource::<RendererFrame>() {
            preview.receive(frame);
        }
    }
}

fn update_ui(mut apps: NonSendMut<ChildApps>) {
    if apps.next_ui.is_none_or(|next| Instant::now() < next) {
        return;
    }

    apps.ui.app.update();
    apps.next_ui = apps.ui.app.world().resource::<Cadence>().next;
}

struct WindowRunner {
    app: App,
    exit: AppExit,
    error: Option<Box<dyn std::error::Error + Send + Sync>>,
}

fn run_window_loop(mut app: App) -> RenderResult<AppExit> {
    if app.plugins_state() != PluginsState::Cleaned {
        while app.plugins_state() == PluginsState::Adding {
            bevy::tasks::tick_global_task_pools_on_main_thread();
        }
        app.finish();
        app.cleanup();
    }

    let mut runner = WindowRunner {
        app,
        exit: AppExit::Success,
        error: None,
    };
    EventLoop::new()?.run_app(&mut runner)?;
    runner.error.map_or(Ok(runner.exit), Err)
}

impl WindowRunner {
    fn start(&mut self, event_loop: &ActiveEventLoop) -> RenderResult<()> {
        let window = event_loop.create_window(
            WindowAttributes::default()
                .with_title("Kaleido Studio")
                .with_inner_size(LogicalSize::new(800, 600)),
        )?;
        let mut ui = StudioUi::new(window)?;
        let now = Instant::now();
        ui.app
            .insert_resource(Cadence::new(Duration::from_secs_f64(1.0 / 60.0), now))
            .add_systems(Last, Cadence::reserve_next);
        let mut renderers = Vec::with_capacity(DEMO_RENDERERS);
        for index in 0..DEMO_RENDERERS {
            let (device, queue) = ui.device_and_queue();
            let mut app = demo_app(device, queue);
            app.insert_resource(Cadence::new(RENDERER_INTERVAL, now))
                .add_systems(Last, Cadence::reserve_next);
            app.finish();
            app.cleanup();
            let preview = ui.add_preview(index);
            renderers.push(RendererApp {
                app,
                preview,
                next: Some(now),
            });
        }

        self.app.insert_non_send(ChildApps {
            renderers,
            ui,
            next_ui: Some(now),
        });
        Ok(())
    }
}

impl ApplicationHandler for WindowRunner {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.app.world().get_non_send::<ChildApps>().is_none()
            && let Err(error) = self.start(event_loop)
        {
            self.error = Some(error);
            event_loop.exit();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(mut apps) = self.app.world_mut().get_non_send_mut::<ChildApps>() else {
            return;
        };
        if apps.ui.window_id() != id {
            return;
        }
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => event_loop.exit(),
            WindowEvent::Resized(size) => apps.ui.resize(size),
            WindowEvent::ScaleFactorChanged { .. } => apps.ui.sync_size(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if event_loop.exiting() || self.app.world().get_non_send::<ChildApps>().is_none() {
            return;
        }
        self.app.update();
        let apps = self
            .app
            .world()
            .get_non_send::<ChildApps>()
            .expect("Studio child apps");
        if let Some(exit) = self.app.should_exit().or_else(|| apps.ui.app.should_exit()) {
            self.exit = exit;
            event_loop.exit();
            return;
        }
        let deadline = apps.next();
        event_loop.set_control_flow(deadline.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_renderer(ui: &mut World, index: usize, next: Instant, period: Duration) -> RendererApp {
        let mut app = App::new();
        app.insert_resource(Cadence {
            interval: period,
            next: Some(next),
        })
        .add_systems(
            Update,
            move |mut commands: Commands, mut cadence: ResMut<Cadence>| {
                cadence.next = cadence.next.map(|next| next + period);
                if index == 1 {
                    commands.insert_resource(RenderFailure("example failure".into()));
                } else {
                    commands.insert_resource(RendererFrame {
                        graph: None,
                        errors: vec![format!("renderer {index}")],
                        values: Default::default(),
                        textures: Vec::new(),
                    });
                }
            },
        );
        let preview = ui.spawn(PreviewSprite::new(index)).id();
        RendererApp {
            app,
            preview,
            next: Some(next),
        }
    }

    #[test]
    fn updates_each_due_renderer_and_keeps_frames_separate() {
        let now = Instant::now();
        let period = Duration::from_millis(40);
        let mut ui = World::new();
        let mut renderers = [
            test_renderer(&mut ui, 0, now, period),
            test_renderer(&mut ui, 1, now, period),
            test_renderer(&mut ui, 2, now + period, period),
        ];
        advance_renderers(&mut [], &mut ui, now);
        advance_renderers(&mut renderers[..1], &mut ui, now);
        advance_renderers(&mut renderers, &mut ui, now);

        for (index, expected) in [
            (0, ["renderer 0"].as_slice()),
            (1, ["example failure"].as_slice()),
        ] {
            assert_eq!(
                ui.get::<PreviewSprite>(renderers[index].preview)
                    .unwrap()
                    .pending
                    .as_ref()
                    .unwrap()
                    .errors,
                expected,
            );
        }
        assert!(renderers[1].next.is_none());
        assert!(
            ui.get::<PreviewSprite>(renderers[2].preview)
                .unwrap()
                .pending
                .is_none()
        );

        advance_renderers(&mut renderers, &mut ui, now + period);
        assert_eq!(
            ui.get::<PreviewSprite>(renderers[2].preview)
                .unwrap()
                .pending
                .as_ref()
                .unwrap()
                .errors,
            ["renderer 2"],
        );
    }

    #[test]
    fn a_late_app_reserves_a_future_deadline() {
        let start = Instant::now();
        let interval = Duration::from_millis(16);
        let mut cadence = Cadence::new(interval, start);
        let now = start + interval * 3;
        cadence.advance(now);
        assert_eq!(cadence.next, Some(now + interval));
    }
}
