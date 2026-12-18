mod compositor;
pub mod detail;
mod graph;
mod linux;
mod producer;
mod viewer;
mod vulkan;
mod window_renderer;
mod worker;

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};

use iced::widget::{button, center, column, container, responsive, row, shader, stack, text};
use iced::{Color, Element, Fill, Point, Subscription, Task, Theme, Vector, window};
use iced_nodegraph::{FocusOptions, FocusTarget, focus};
use kaleido_core::{
    graph::{NodeId, OutputPort},
    renderer::{OutputValue, RenderSessionFactory},
};

use self::{
    detail::{DetailContext, EditorMessage, ErasedEditor},
    graph::{GRAPH_ID, GraphIds, NodeKey, Scene},
    viewer::Viewer,
    window_renderer::WindowRenderer,
};

type Shared = Arc<Mutex<Snapshot>>;

#[derive(Debug, Default)]
struct Snapshot {
    scene: Option<Scene>,
    values: HashMap<OutputPort, OutputValue>,
    displayable: HashSet<OutputPort>,
    preview_windows: HashMap<OutputPort, window::Id>,
    detail_previews: HashSet<OutputPort>,
    node_errors: Vec<String>,
    error: Option<String>,
}

struct State {
    shared: Shared,
    open: RenderSessionFactory,
    frame_interval: Duration,
    positions: HashMap<NodeKey, Point>,
    main_window: window::Id,
    detail_windows: HashMap<window::Id, OpenDetail>,
    fitted: bool,
}

struct OpenDetail {
    node: NodeId,
    title: String,
    editor: Box<dyn ErasedEditor>,
    previews: Vec<OutputPort>,
}

#[derive(Debug, Clone)]
enum Message {
    Frame,
    OpenPreview(OutputPort),
    OpenDetail(NodeId),
    Edit(window::Id, EditorMessage),
    Close(window::Id),
    Fit,
    Move(Vector, Vec<NodeKey>),
}

pub(super) fn run(open: RenderSessionFactory, frame_interval: Duration) -> iced::Result {
    iced::daemon(
        move || {
            let (main_window, task) = window::open(window::Settings {
                size: (1380.0, 760.0).into(),
                exit_on_close_request: false,
                ..Default::default()
            });
            (
                State {
                    shared: Shared::default(),
                    open: open.clone(),
                    frame_interval,
                    positions: HashMap::new(),
                    main_window,
                    detail_windows: HashMap::new(),
                    fitted: false,
                },
                task.discard(),
            )
        },
        update,
        view,
    )
    .title(|state: &State, id| {
        if id == state.main_window {
            "Kaleido Studio".to_owned()
        } else if let Some(detail) = state.detail_windows.get(&id) {
            detail.title.clone()
        } else {
            "Kaleido Texture Preview".to_owned()
        }
    })
    .subscription(|_| {
        Subscription::batch([
            window::frames().map(|_| Message::Frame),
            window::close_requests().map(Message::Close),
        ])
    })
    .run()
}

fn update(state: &mut State, message: Message) -> Task<Message> {
    match message {
        Message::Fit => fit_graph(),
        Message::Frame => {
            for detail in state.detail_windows.values_mut() {
                detail.editor.refresh();
            }
            if !state.fitted && state.shared.lock().expect("graph snapshot").scene.is_some() {
                state.fitted = true;
                return fit_graph();
            }
            Task::none()
        }
        Message::OpenPreview(port) => {
            let mut snapshot = state.shared.lock().expect("graph snapshot");
            if let Some(&id) = snapshot.preview_windows.get(&port) {
                return window::gain_focus(id);
            }
            if !snapshot.displayable.contains(&port) {
                return Task::none();
            }
            let (id, task) = window::open(window::Settings {
                size: (640.0, 480.0).into(),
                exit_on_close_request: false,
                ..Default::default()
            });
            snapshot.preview_windows.insert(port, id);
            task.discard()
        }
        Message::OpenDetail(node) => {
            if let Some((&id, _)) = state
                .detail_windows
                .iter()
                .find(|(_, window)| window.node == node)
            {
                return window::gain_focus(id);
            }
            let mut snapshot = state.shared.lock().expect("graph snapshot");
            let Some((title, factory)) =
                snapshot.scene.as_ref().and_then(|scene| scene.detail(node))
            else {
                return Task::none();
            };
            let (id, task) = window::open(window::Settings {
                size: (960.0, 640.0).into(),
                exit_on_close_request: false,
                ..Default::default()
            });
            let previews: Vec<_> = factory
                .outputs
                .iter()
                .map(|&index| OutputPort { node, index })
                .collect();
            snapshot.detail_previews.extend(previews.iter().copied());
            drop(snapshot);
            state.detail_windows.insert(
                id,
                OpenDetail {
                    node,
                    title: format!("{title} · Edit"),
                    editor: factory.open(),
                    previews,
                },
            );
            task.discard()
        }
        Message::Edit(id, message) => {
            if let Some(detail) = state.detail_windows.get_mut(&id) {
                detail.editor.update(&message);
            }
            Task::none()
        }
        Message::Close(id) => {
            if id == state.main_window {
                return iced::exit();
            }
            let mut snapshot = state.shared.lock().expect("graph snapshot");
            snapshot.preview_windows.retain(|_, window| *window != id);
            if let Some(detail) = state.detail_windows.remove(&id) {
                for port in &detail.previews {
                    snapshot.detail_previews.remove(port);
                }
                drop(snapshot);
                drop(detail);
            }
            window::close(id)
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

fn view(state: &State, id: window::Id) -> Element<'_, Message, Theme, WindowRenderer> {
    // A visible window keeps receiving frames even when Studio is hidden.
    let driver = shader::Shader::new(Viewer::driver(
        state.shared.clone(),
        state.open.clone(),
        state.frame_interval,
    ))
    .width(1)
    .height(1);
    if let Some(detail) = state.detail_windows.get(&id) {
        let context = DetailContext {
            shared: state.shared.clone(),
            node: detail.node,
        };
        return stack![
            detail
                .editor
                .view(context)
                .map(move |message| Message::Edit(id, message)),
            driver
        ]
        .width(Fill)
        .height(Fill)
        .into();
    }
    let snapshot = state.shared.lock().expect("graph snapshot");
    if id != state.main_window {
        let source = snapshot
            .preview_windows
            .iter()
            .find_map(|(&port, &window)| (window == id).then_some(port));
        let video: Element<'_, _, _, _> =
            match source.and_then(|port| Some((port, snapshot.values.get(&port)?))) {
                Some((port, OutputValue::Texture { width, height })) => {
                    let shared = state.shared.clone();
                    let (width, height) = (*width as f32, *height as f32);
                    responsive(move |size| {
                        let scale = (size.width / width).min(size.height / height);
                        center(
                            shader::Shader::new(Viewer::data(shared.clone(), port))
                                .width(width * scale)
                                .height(height * scale),
                        )
                        .into()
                    })
                    .into()
                }
                _ => iced::widget::Space::new().into(),
            };
        return container(stack![video, driver])
            .width(Fill)
            .height(Fill)
            .style(|_| container::Style::default().background(Color::BLACK))
            .into();
    }

    let body = match &snapshot.scene {
        Some(scene) => graph::view(state, scene, &snapshot.values, &snapshot.displayable),
        None => {
            let status = snapshot
                .error
                .clone()
                .unwrap_or_else(|| "Evaluating graph…".to_owned());
            center(text(status)).into()
        }
    };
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
