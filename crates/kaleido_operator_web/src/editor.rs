mod input;

use std::sync::Arc;

use iced::{
    Element, Fill, Theme,
    widget::{button, center, column, container, responsive, row, stack, text, text_input},
};
use kaleido_studio::detail::{DetailContext, DetailEditor, DetailRenderer};
use url::Url;

use crate::browser::{Action, Browser, LatestFrame, PageStatus};

pub(crate) struct WebEditor {
    browser: &'static Browser,
    page: Arc<LatestFrame>,
    size: [u32; 2],
    status: PageStatus,
    address: String,
    editing_address: bool,
    error: Option<String>,
}

#[derive(Clone)]
pub(crate) enum Message {
    AddressChanged(String),
    Navigate,
    Browser(Action),
}

impl WebEditor {
    pub(crate) fn new(browser: &'static Browser, page: Arc<LatestFrame>, size: [u32; 2]) -> Self {
        let status = page.status();
        Self {
            browser,
            page,
            size,
            address: status.url.to_string(),
            status,
            editing_address: false,
            error: None,
        }
    }
}

impl Drop for WebEditor {
    fn drop(&mut self) {
        let _ = self
            .browser
            .control(self.page.clone(), Action::Focus(false));
    }
}

impl DetailEditor for WebEditor {
    type Message = Message;

    fn view(&self, context: DetailContext) -> Element<'_, Message, Theme, DetailRenderer> {
        let toolbar = row![
            button("Back").on_press_maybe(
                self.status
                    .can_go_back
                    .then_some(Message::Browser(Action::Back))
            ),
            button("Forward").on_press_maybe(
                self.status
                    .can_go_forward
                    .then_some(Message::Browser(Action::Forward))
            ),
            button("Reload").on_press(Message::Browser(Action::Reload)),
            text_input("URL", &self.address)
                .on_input(Message::AddressChanged)
                .on_submit(Message::Navigate)
                .width(Fill),
            button("Go").on_press(Message::Navigate),
        ]
        .spacing(6)
        .align_y(iced::Center);

        let size = self.size;
        let ime = self.status.ime;
        let cursor = self.status.cursor;
        let page = responsive(move |available| {
            let [width, height] = size.map(|dimension| dimension as f32);
            let scale = (available.width / width).min(available.height / height);
            let (width, height) = (width * scale, height * scale);
            let input = Element::new(input::Surface { size, ime, cursor });
            center(
                stack![context.texture(0, width, height), input]
                    .width(width)
                    .height(height),
            )
            .into()
        });

        let mut chrome = column![toolbar].padding(8).spacing(6);
        if let Some(error) = &self.error {
            chrome = chrome.push(text(error).size(13));
        }
        column![
            chrome,
            container(page)
                .width(Fill)
                .height(Fill)
                .style(container::dark)
        ]
        .into()
    }

    fn update(&mut self, message: &Message) {
        let action = match message {
            Message::AddressChanged(address) => {
                self.address.clone_from(address);
                self.editing_address = true;
                self.error = None;
                return;
            }
            Message::Navigate => match Url::parse(self.address.trim()) {
                Ok(url) => {
                    self.editing_address = false;
                    self.error = None;
                    Action::Navigate(url)
                }
                Err(error) => {
                    self.error = Some(format!("Invalid URL: {error}"));
                    return;
                }
            },
            Message::Browser(action) => {
                if matches!(action, Action::Back | Action::Forward | Action::Reload) {
                    self.editing_address = false;
                    self.address = self.status.url.to_string();
                    self.error = None;
                }
                action.clone()
            }
        };
        if let Err(error) = self.browser.control(self.page.clone(), action) {
            self.error = Some(error.to_string());
        }
    }

    fn refresh(&mut self) {
        let status = self.page.status();
        if !self.editing_address && self.status.url != status.url {
            self.address = status.url.to_string();
        }
        self.status = status;
    }
}
