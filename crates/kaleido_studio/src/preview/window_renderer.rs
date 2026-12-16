//! Delegate Iced widget drawing while selecting Studio's compositor.

use iced_graphics::{
    compositor,
    core::{self, image, renderer, text},
};

use super::compositor::Compositor;

pub(super) struct WindowRenderer(pub iced_wgpu::Renderer);

impl compositor::Default for WindowRenderer {
    type Compositor = Compositor;
}

impl renderer::Renderer for WindowRenderer {
    fn start_layer(&mut self, bounds: core::Rectangle) {
        self.0.start_layer(bounds);
    }
    fn end_layer(&mut self) {
        self.0.end_layer();
    }
    fn start_transformation(&mut self, value: core::Transformation) {
        self.0.start_transformation(value);
    }
    fn end_transformation(&mut self) {
        self.0.end_transformation();
    }
    fn fill_quad(&mut self, quad: renderer::Quad, background: impl Into<core::Background>) {
        self.0.fill_quad(quad, background);
    }
    fn reset(&mut self, bounds: core::Rectangle) {
        self.0.reset(bounds);
    }
    fn allocate_image(
        &mut self,
        handle: &image::Handle,
        callback: impl FnOnce(Result<image::Allocation, image::Error>) + Send + 'static,
    ) {
        self.0.allocate_image(handle, callback);
    }
}

impl text::Renderer for WindowRenderer {
    type Font = core::Font;
    type Paragraph = <iced_wgpu::Renderer as text::Renderer>::Paragraph;
    type Editor = <iced_wgpu::Renderer as text::Renderer>::Editor;

    const ICON_FONT: core::Font = iced_wgpu::Renderer::ICON_FONT;
    const CHECKMARK_ICON: char = iced_wgpu::Renderer::CHECKMARK_ICON;
    const ARROW_DOWN_ICON: char = iced_wgpu::Renderer::ARROW_DOWN_ICON;
    const ICED_LOGO: char = iced_wgpu::Renderer::ICED_LOGO;
    const SCROLL_UP_ICON: char = iced_wgpu::Renderer::SCROLL_UP_ICON;
    const SCROLL_DOWN_ICON: char = iced_wgpu::Renderer::SCROLL_DOWN_ICON;
    const SCROLL_LEFT_ICON: char = iced_wgpu::Renderer::SCROLL_LEFT_ICON;
    const SCROLL_RIGHT_ICON: char = iced_wgpu::Renderer::SCROLL_RIGHT_ICON;

    fn default_font(&self) -> Self::Font {
        self.0.default_font()
    }
    fn default_size(&self) -> core::Pixels {
        self.0.default_size()
    }

    fn fill_paragraph(
        &mut self,
        paragraph: &Self::Paragraph,
        position: core::Point,
        color: core::Color,
        clip: core::Rectangle,
    ) {
        self.0.fill_paragraph(paragraph, position, color, clip);
    }

    fn fill_editor(
        &mut self,
        editor: &Self::Editor,
        position: core::Point,
        color: core::Color,
        clip: core::Rectangle,
    ) {
        self.0.fill_editor(editor, position, color, clip);
    }

    fn fill_text(
        &mut self,
        value: core::Text,
        position: core::Point,
        color: core::Color,
        clip: core::Rectangle,
    ) {
        self.0.fill_text(value, position, color, clip);
    }
}

impl renderer::Headless for WindowRenderer {
    async fn new(font: core::Font, size: core::Pixels, backend: Option<&str>) -> Option<Self> {
        <iced_wgpu::Renderer as renderer::Headless>::new(font, size, backend)
            .await
            .map(Self)
    }

    fn name(&self) -> String {
        self.0.name()
    }

    fn screenshot(
        &mut self,
        size: core::Size<u32>,
        scale: f32,
        background: core::Color,
    ) -> Vec<u8> {
        renderer::Headless::screenshot(&mut self.0, size, scale, background)
    }
}

impl iced_wgpu::primitive::Renderer for WindowRenderer {
    fn draw_primitive(&mut self, bounds: core::Rectangle, primitive: impl iced_wgpu::Primitive) {
        self.0.draw_primitive(bounds, primitive);
    }
}
