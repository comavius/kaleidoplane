//! Iced editors that an operator can attach to its graph node.

use std::{any::Any, fmt, sync::Arc};

use iced::{Element, Theme, widget::shader};
use kaleido_core::graph::{NodeId, OutputPort};

use super::{Shared, viewer::Viewer};

pub use super::window_renderer::WindowRenderer as DetailRenderer;

/// Constructs an editor on Studio's UI thread.
#[derive(Clone)]
pub struct DetailedView {
    pub(super) outputs: Arc<[usize]>,
    open: Arc<dyn Fn() -> Box<dyn ErasedEditor> + Send + Sync>,
}

impl DetailedView {
    /// Declares which texture outputs the editor displays while its window is open.
    pub fn new<E: DetailEditor>(
        outputs: impl IntoIterator<Item = usize>,
        open: impl Fn() -> E + Send + Sync + 'static,
    ) -> Self {
        Self {
            outputs: outputs.into_iter().collect(),
            open: Arc::new(move || Box::new(open())),
        }
    }

    pub(super) fn open(&self) -> Box<dyn ErasedEditor> {
        (self.open)()
    }
}

/// State and widgets owned by one open detail window.
pub trait DetailEditor: 'static {
    type Message: Send + Sync + 'static;

    fn view(&self, context: DetailContext) -> Element<'_, Self::Message, Theme, DetailRenderer>;
    fn update(&mut self, message: &Self::Message);

    /// Refreshes values shared by the operator with its editor.
    fn refresh(&mut self) {}
}

/// Access to the graph node's existing texture previews.
#[derive(Clone)]
pub struct DetailContext {
    pub(super) shared: Shared,
    pub(super) node: NodeId,
}

impl DetailContext {
    pub fn texture<Message: 'static>(
        &self,
        index: usize,
        width: f32,
        height: f32,
    ) -> Element<'static, Message, Theme, DetailRenderer> {
        let port = OutputPort {
            node: self.node,
            index,
        };
        shader::Shader::new(Viewer::data(self.shared.clone(), port))
            .width(width)
            .height(height)
            .into()
    }
}

#[derive(Clone)]
pub(super) struct EditorMessage(Arc<dyn Any + Send + Sync>);

impl fmt::Debug for EditorMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EditorMessage")
            .finish_non_exhaustive()
    }
}

pub(super) trait ErasedEditor {
    fn view(&self, context: DetailContext) -> Element<'_, EditorMessage, Theme, DetailRenderer>;
    fn update(&mut self, message: &EditorMessage);
    fn refresh(&mut self);
}

impl<E: DetailEditor> ErasedEditor for E {
    fn view(&self, context: DetailContext) -> Element<'_, EditorMessage, Theme, DetailRenderer> {
        DetailEditor::view(self, context).map(|message| EditorMessage(Arc::new(message)))
    }

    fn update(&mut self, message: &EditorMessage) {
        if let Some(message) = message.0.downcast_ref::<E::Message>() {
            DetailEditor::update(self, message);
        }
    }

    fn refresh(&mut self) {
        DetailEditor::refresh(self);
    }
}
