use std::convert::Infallible;

use iced::Element;
use iced::widget::{center, text};

/// Runs the studio on the main thread until its window closes.
pub fn run() -> iced::Result {
    iced::application(|| (), |_: &mut (), _: Infallible| (), view)
        .title("Kaleido Studio")
        .run()
}

fn view(_: &()) -> Element<'_, Infallible> {
    center(text("Kaleido Studio")).into()
}
