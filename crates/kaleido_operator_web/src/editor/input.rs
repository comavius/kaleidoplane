use iced_core::{
    Clipboard, Event, Layout, Length, Point, Rectangle, Shell, Size, Theme, Widget, clipboard,
    input_method,
    keyboard::{self, key::Physical},
    layout, mouse, renderer,
    widget::{self, Tree},
    window,
};
use kaleido_studio::detail::DetailRenderer;
use servo::{
    Code, CompositionEvent, CompositionState, ImeEvent, InputEvent, Key, KeyState, KeyboardEvent,
    Location, Modifiers, MouseButton, MouseButtonAction, MouseButtonEvent, MouseLeftViewportEvent,
    MouseMoveEvent, WebViewPoint, WheelDelta, WheelEvent, WheelMode,
};

use super::{Action, Message};
use crate::browser::ImeField;

pub(super) struct Surface {
    pub size: [u32; 2],
    pub ime: Option<ImeField>,
    pub cursor: servo::Cursor,
}

#[derive(Default)]
struct State {
    focused: bool,
    hovered: bool,
    composing: bool,
    last_point: Option<WebViewPoint>,
    pressed_buttons: Vec<MouseButton>,
    pressed_keys: Vec<(Physical, KeyboardEvent)>,
    modifiers: Modifiers,
}

impl Widget<Message, Theme, DetailRenderer> for Surface {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _: &mut Tree,
        _: &DetailRenderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, Length::Fill, Length::Fill)
    }

    fn draw(
        &self,
        _: &Tree,
        _: &mut DetailRenderer,
        _: &Theme,
        _: &renderer::Style,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
    }

    fn tag(&self) -> widget::tree::Tag {
        widget::tree::Tag::of::<State>()
    }

    fn state(&self) -> widget::tree::State {
        widget::tree::State::new(State::default())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &DetailRenderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        if bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let within = |point: Point| to_page(point, bounds, self.size);
        let point = cursor.position_over(bounds).map(within);
        match event {
            Event::Window(window::Event::Unfocused | window::Event::CloseRequested) => {
                state.release_input(shell);
            }
            Event::Window(window::Event::Focused) if state.focused => {
                shell.publish(Message::Browser(Action::Focus(true)));
            }
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                let Some(point) = point else {
                    state.release_input(shell);
                    state.focused = false;
                    return;
                };
                if !state.focused {
                    state.focused = true;
                    shell.publish(Message::Browser(Action::Focus(true)));
                }
                let button = mouse_button(*button);
                if !state.pressed_buttons.contains(&button) {
                    state.pressed_buttons.push(button);
                }
                state.last_point = Some(point);
                send(
                    shell,
                    InputEvent::MouseButton(MouseButtonEvent::new(
                        MouseButtonAction::Down,
                        button,
                        point,
                    )),
                );
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonReleased(button)) => {
                let button = mouse_button(*button);
                if let Some(index) = state
                    .pressed_buttons
                    .iter()
                    .position(|&pressed| pressed == button)
                {
                    state.pressed_buttons.swap_remove(index);
                    if let Some(point) = cursor.position().map(within).or(state.last_point) {
                        send(
                            shell,
                            InputEvent::MouseButton(MouseButtonEvent::new(
                                MouseButtonAction::Up,
                                button,
                                point,
                            )),
                        );
                        shell.capture_event();
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let hovered = bounds.contains(*position);
                if hovered || !state.pressed_buttons.is_empty() {
                    let point = within(*position);
                    state.last_point = Some(point);
                    send(shell, InputEvent::MouseMove(MouseMoveEvent::new(point)));
                } else if state.hovered {
                    send(
                        shell,
                        InputEvent::MouseLeftViewport(MouseLeftViewportEvent::default()),
                    );
                }
                state.hovered = hovered;
            }
            Event::Mouse(mouse::Event::CursorLeft) if state.hovered => {
                state.hovered = false;
                send(
                    shell,
                    InputEvent::MouseLeftViewport(MouseLeftViewportEvent::default()),
                );
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if let Some(point) = point {
                    let (x, y, mode) = match *delta {
                        mouse::ScrollDelta::Lines { x, y } => (x, y, WheelMode::DeltaLine),
                        mouse::ScrollDelta::Pixels { x, y } => (
                            x * self.size[0] as f32 / bounds.width,
                            y * self.size[1] as f32 / bounds.height,
                            WheelMode::DeltaPixel,
                        ),
                    };
                    let delta = WheelDelta {
                        x: x.into(),
                        y: y.into(),
                        z: 0.0,
                        mode,
                    };
                    send(
                        shell,
                        InputEvent::Wheel(WheelEvent::new(delta, point, state.modifiers)),
                    );
                    shell.capture_event();
                }
            }
            Event::Keyboard(event) => state.keyboard(event, clipboard, shell),
            Event::InputMethod(event) if state.focused => state.composition(event, shell),
            _ => {}
        }

        if state.focused
            && let Some(field) = self.ime
        {
            let rect = field.bounds;
            let scale_x = bounds.width / self.size[0] as f32;
            let scale_y = bounds.height / self.size[1] as f32;
            shell.request_input_method(&input_method::InputMethod::<String>::Enabled {
                cursor: Rectangle {
                    x: bounds.x + rect.min.x as f32 * scale_x,
                    y: bounds.y + rect.min.y as f32 * scale_y,
                    width: rect.width() as f32 * scale_x,
                    height: rect.height() as f32 * scale_y,
                },
                purpose: if field.secure {
                    input_method::Purpose::Secure
                } else {
                    input_method::Purpose::Normal
                },
                preedit: None,
            });
        }
    }

    fn mouse_interaction(
        &self,
        _: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &DetailRenderer,
    ) -> mouse::Interaction {
        if !cursor.is_over(layout.bounds()) {
            return mouse::Interaction::None;
        }
        match self.cursor {
            servo::Cursor::None => mouse::Interaction::Hidden,
            servo::Cursor::Pointer => mouse::Interaction::Pointer,
            servo::Cursor::Text | servo::Cursor::VerticalText => mouse::Interaction::Text,
            servo::Cursor::Crosshair => mouse::Interaction::Crosshair,
            servo::Cursor::Grab => mouse::Interaction::Grab,
            servo::Cursor::Grabbing => mouse::Interaction::Grabbing,
            servo::Cursor::Move => mouse::Interaction::Move,
            servo::Cursor::Wait => mouse::Interaction::Wait,
            _ => mouse::Interaction::Idle,
        }
    }
}

impl State {
    fn release_input(&mut self, shell: &mut Shell<'_, Message>) {
        if !self.focused {
            return;
        }
        if let Some(point) = self.last_point {
            for button in self.pressed_buttons.drain(..) {
                send(
                    shell,
                    InputEvent::MouseButton(MouseButtonEvent::new(
                        MouseButtonAction::Up,
                        button,
                        point,
                    )),
                );
            }
        }
        for (_, mut key) in self.pressed_keys.drain(..) {
            key.event.state = KeyState::Up;
            key.event.repeat = false;
            send(shell, InputEvent::Keyboard(key));
        }
        if std::mem::take(&mut self.composing) {
            send(
                shell,
                InputEvent::Ime(ImeEvent::Composition(CompositionEvent {
                    state: CompositionState::End,
                    data: String::new(),
                })),
            );
        }
        shell.publish(Message::Browser(Action::Focus(false)));
    }

    fn keyboard(
        &mut self,
        event: &keyboard::Event,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        match event {
            keyboard::Event::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers_to_servo(*modifiers)
            }
            keyboard::Event::KeyPressed {
                modified_key,
                physical_key,
                modifiers,
                location,
                repeat,
                ..
            } if self.focused => {
                self.modifiers = modifiers_to_servo(*modifiers);
                if modifiers.control()
                    && matches!(modified_key.as_ref(), keyboard::Key::Character("v" | "V"))
                    && let Some(text) = clipboard.read(clipboard::Kind::Standard)
                {
                    send(shell, InputEvent::Ime(ImeEvent::Commit(text)));
                    shell.capture_event();
                    return;
                }
                let event = KeyboardEvent::new_without_event(
                    KeyState::Down,
                    logical_key(modified_key),
                    physical_code(*physical_key),
                    key_location(*location),
                    self.modifiers,
                    *repeat,
                    self.composing,
                );
                if !self.pressed_keys.iter().any(|(key, _)| key == physical_key) {
                    self.pressed_keys.push((*physical_key, event.clone()));
                }
                send(shell, InputEvent::Keyboard(event));
                shell.capture_event();
            }
            keyboard::Event::KeyReleased {
                physical_key,
                modifiers,
                ..
            } if self.focused => {
                if let Some(index) = self
                    .pressed_keys
                    .iter()
                    .position(|(key, _)| key == physical_key)
                {
                    let (_, mut event) = self.pressed_keys.swap_remove(index);
                    event.event.state = KeyState::Up;
                    event.event.modifiers = modifiers_to_servo(*modifiers);
                    event.event.repeat = false;
                    send(shell, InputEvent::Keyboard(event));
                    shell.capture_event();
                }
            }
            _ => {}
        }
    }

    fn composition(&mut self, event: &input_method::Event, shell: &mut Shell<'_, Message>) {
        let mut composition = |state, data| {
            send(
                shell,
                InputEvent::Ime(ImeEvent::Composition(CompositionEvent { state, data })),
            );
        };
        match event {
            input_method::Event::Preedit(text, _) if self.composing || !text.is_empty() => {
                if !self.composing {
                    self.composing = true;
                    composition(CompositionState::Start, String::new());
                }
                composition(CompositionState::Update, text.clone());
            }
            input_method::Event::Commit(text) if self.composing => {
                self.composing = false;
                composition(CompositionState::End, text.clone());
            }
            input_method::Event::Commit(text) => {
                send(shell, InputEvent::Ime(ImeEvent::Commit(text.clone())))
            }
            input_method::Event::Closed if self.composing => {
                self.composing = false;
                composition(CompositionState::End, String::new());
            }
            _ => return,
        }
        shell.capture_event();
    }
}

fn send(shell: &mut Shell<'_, Message>, event: InputEvent) {
    shell.publish(Message::Browser(Action::Input(event)));
}

fn to_page(point: Point, bounds: Rectangle, [width, height]: [u32; 2]) -> WebViewPoint {
    let x = ((point.x - bounds.x) / bounds.width * width as f32).clamp(0.0, width as f32 - 1.0);
    let y = ((point.y - bounds.y) / bounds.height * height as f32).clamp(0.0, height as f32 - 1.0);
    WebViewPoint::Device(euclid::Point2D::new(x, y))
}

fn mouse_button(button: mouse::Button) -> MouseButton {
    match button {
        mouse::Button::Left => MouseButton::Primary,
        mouse::Button::Middle => MouseButton::Auxiliary,
        mouse::Button::Right => MouseButton::Secondary,
        mouse::Button::Back => MouseButton::Back,
        mouse::Button::Forward => MouseButton::Forward,
        mouse::Button::Other(value) => MouseButton::Other(value),
    }
}

fn modifiers_to_servo(modifiers: keyboard::Modifiers) -> Modifiers {
    let mut result = Modifiers::empty();
    result.set(Modifiers::ALT, modifiers.alt());
    result.set(Modifiers::CONTROL, modifiers.control());
    result.set(Modifiers::SHIFT, modifiers.shift());
    result.set(Modifiers::META, modifiers.logo());
    result
}

fn key_location(location: keyboard::Location) -> Location {
    match location {
        keyboard::Location::Standard => Location::Standard,
        keyboard::Location::Left => Location::Left,
        keyboard::Location::Right => Location::Right,
        keyboard::Location::Numpad => Location::Numpad,
    }
}

// Both libraries use UI Events names for these variants, with Super as the Iced alias for Meta.
fn logical_key(key: &keyboard::Key) -> Key {
    use keyboard::key::Named;
    match key {
        keyboard::Key::Character(text) => Key::Character(text.to_string()),
        keyboard::Key::Named(Named::Super) => Key::Named(servo::NamedKey::Meta),
        keyboard::Key::Named(key) => format!("{key:?}")
            .parse::<servo::NamedKey>()
            .map(Key::Named)
            .unwrap_or(Key::Named(servo::NamedKey::Unidentified)),
        keyboard::Key::Unidentified => Key::Named(servo::NamedKey::Unidentified),
    }
}

fn physical_code(key: Physical) -> Code {
    use keyboard::key::Code as IcedCode;
    match key {
        Physical::Code(IcedCode::SuperLeft) => Code::MetaLeft,
        Physical::Code(IcedCode::SuperRight) => Code::MetaRight,
        Physical::Code(code) => format!("{code:?}").parse().unwrap_or(Code::Unidentified),
        Physical::Unidentified(_) => Code::Unidentified,
    }
}
