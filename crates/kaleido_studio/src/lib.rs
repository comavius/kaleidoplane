#[cfg(target_os = "linux")]
mod preview;

/// Runs the studio on the main thread until its window closes.
pub fn run() -> iced::Result {
    iced::application(|| (), |_: &mut (), _: std::convert::Infallible| (), view)
        .title("Kaleido Studio")
        .run()
}

fn view(_: &()) -> iced::Element<'_, std::convert::Infallible> {
    iced::widget::center(iced::widget::text("Kaleido Studio")).into()
}

/// Runs Studio with a renderer session supplied by the application.
///
/// # Safety
/// The factory and session must use the supplied device and queue for all preview textures
/// and finish submitting each frame before returning it. They must keep queue submissions
/// on Studio's worker thread and must leave device destruction to the owners of its handles.
/// Studio submits native Vulkan work to the same queue between session calls.
#[cfg(target_os = "linux")]
pub unsafe fn run_with_renderer(
    open: kaleido_core::renderer::RenderSessionFactory,
) -> iced::Result {
    preview::run(open)
}
