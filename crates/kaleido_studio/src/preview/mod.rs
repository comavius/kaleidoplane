mod compositor;
mod graph;
mod linux;
mod producer;
mod viewer;
mod vulkan;
mod window_renderer;
mod worker;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use iced::widget::{button, center, column, container, row, shader, stack, text};
use iced::{Element, Fill, Point, Task, Theme, Vector};
use iced_nodegraph::{FocusOptions, FocusTarget, focus};
use kaleido_core::{
    graph::OutputPort,
    renderer::{OutputValue, RenderSessionFactory},
};

use self::{
    graph::{GRAPH_ID, GraphIds, NodeKey, Scene},
    viewer::Viewer,
    window_renderer::WindowRenderer,
};

type Shared = Arc<Mutex<Snapshot>>;

#[derive(Debug, Default)]
struct Snapshot {
    scene: Option<Scene>,
    values: HashMap<OutputPort, OutputValue>,
    node_errors: Vec<String>,
    error: Option<String>,
}

struct State {
    shared: Shared,
    open: RenderSessionFactory,
    frame_interval: Duration,
    positions: HashMap<NodeKey, Point>,
    fitted: bool,
}

#[derive(Debug, Clone)]
enum Message {
    Frame,
    Fit,
    Move(Vector, Vec<NodeKey>),
}

pub(super) fn run(open: RenderSessionFactory, frame_interval: Duration) -> iced::Result {
    iced::application(
        move || State {
            shared: Shared::default(),
            open: open.clone(),
            frame_interval,
            positions: HashMap::new(),
            fitted: false,
        },
        update,
        view,
    )
    .title("Kaleido Studio")
    .window_size((1380.0, 760.0))
    .subscription(|_| iced::window::frames().map(|_| Message::Frame))
    .run()
}

fn update(state: &mut State, message: Message) -> Task<Message> {
    match message {
        Message::Fit => fit_graph(),
        Message::Frame => {
            if !state.fitted && state.shared.lock().expect("graph snapshot").scene.is_some() {
                state.fitted = true;
                return fit_graph();
            }
            Task::none()
        }
        Message::Move(delta, nodes) => {
            if let Some(scene) = &state.shared.lock().expect("graph snapshot").scene {
                for key in nodes {
                    if let Some(initial) = scene.position(key) {
                        *state.positions.entry(key).or_insert(initial) += delta;
                    }
                }
            }
            Task::none()
        }
    }
}

fn fit_graph() -> Task<Message> {
    focus(
        GRAPH_ID,
        FocusTarget::<GraphIds>::All,
        FocusOptions {
            animation: None,
            ..Default::default()
        },
    )
}

fn view(state: &State) -> Element<'_, Message, Theme, WindowRenderer> {
    let snapshot = state.shared.lock().expect("graph snapshot");
    let body = match &snapshot.scene {
        Some(scene) => graph::view(state, scene, &snapshot.values),
        None => {
            let status = snapshot
                .error
                .clone()
                .unwrap_or_else(|| "Evaluating graph…".to_owned());
            center(text(status)).into()
        }
    };
    // Keep receiving frames when all texture nodes are outside the graph viewport.
    let driver = shader::Shader::new(Viewer::driver(
        state.shared.clone(),
        state.open.clone(),
        state.frame_interval,
    ))
    .width(1)
    .height(1);
    let tools = row![
        text("Kaleido Studio").size(20),
        iced::widget::Space::new().width(Fill),
        button("Fit graph").on_press(Message::Fit),
    ]
    .align_y(iced::Center)
    .spacing(12);
    let mut content = column![
        container(tools).padding([8, 14]),
        stack![body, driver].height(Fill)
    ];
    if !snapshot.node_errors.is_empty() {
        content = content.push(container(text(snapshot.node_errors.join("\n"))).padding([6, 14]));
    }
    if snapshot.scene.is_some()
        && let Some(error) = &snapshot.error
    {
        content = content.push(container(text(error.clone())).padding([6, 14]));
    }
    content.into()
}
