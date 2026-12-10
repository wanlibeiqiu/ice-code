use iced::{
    Center, Color, Element, Fill, Length, Theme, color, mouse,
    widget::{Space, button, column, container, mouse_area, row},
    window::Direction,
};
use shadcn_iced::{
    Icon,
    icon::lucide,
    primitive::{Pressable, Side},
    theme::tokens,
    tooltip::tooltip,
};

use super::{
    i18n::Locale,
    style::{self, ButtonStyle},
};

mod drag;

pub(super) const HEIGHT: f32 = 42.0;
pub(super) const RESIZE_BORDER: f32 = 5.0;
const WINDOW_BUTTON_WIDTH: f32 = 46.0;

#[derive(Clone, Copy, Debug)]
pub(super) enum Message {
    Drag,
    Resize(Direction),
    Minimize,
    ToggleMaximize,
    Close,
}

pub(super) fn drag_region<'a, M: Clone + 'a>(
    content: impl Into<Element<'a, M>>,
    message: fn(Message) -> M,
) -> Element<'a, M> {
    drag::region(
        content.into(),
        message(Message::Drag),
        message(Message::ToggleMaximize),
    )
}

pub(super) fn brand<'a, M: 'a>(content: Element<'a, M>, width: f32) -> Element<'a, M> {
    container(content)
        .width(width)
        .height(Fill)
        .align_y(Center)
        .into()
}

pub(super) fn brand_button<'a, M: Clone + 'a>(
    icon: Icon,
    label: &'a str,
    on_press: Option<M>,
) -> Element<'a, M> {
    tooltip(style::soft_icon_button(icon, false, on_press), label)
        .side(Side::Bottom)
        .into()
}

pub(super) fn panel_button<'a, M: Clone + 'a>(
    icon: Icon,
    label: &'a str,
    variant: ButtonStyle,
    on_press: Option<M>,
) -> Element<'a, M> {
    let control: Element<'a, M> = match variant {
        ButtonStyle::Primary => style::icon_control(icon, variant, on_press).into(),
        ButtonStyle::Selected => style::soft_icon_button(icon, true, on_press),
        ButtonStyle::Quiet | ButtonStyle::Plain => style::soft_icon_button(icon, false, on_press),
    };
    tooltip(control, label).side(Side::Bottom).into()
}

pub(super) fn window_buttons(maximized: bool, locale: Locale) -> Element<'static, Message> {
    let t = locale.updates();
    let (icon, label) = if maximized {
        (lucide::COPY, t.window_restore)
    } else {
        (lucide::SQUARE, t.window_maximize)
    };
    let divider = container(Space::new())
        .width(1)
        .height(16)
        .style(|theme: &Theme| {
            container::Style::default().background(tokens(theme).palette.sidebar_border)
        });
    row![
        divider,
        Space::new().width(6),
        window_button(lucide::MINUS, t.window_minimize, Message::Minimize),
        window_button(icon, label, Message::ToggleMaximize),
        window_button(lucide::X, t.window_close, Message::Close),
    ]
    .align_y(Center)
    .height(Fill)
    .into()
}

fn window_button(icon: Icon, label: &'static str, message: Message) -> Element<'static, Message> {
    let control = Pressable::new(container(icon.sized(13.5)).center(Fill))
        .width(WINDOW_BUTTON_WIDTH)
        .height(Fill)
        .on_press(message)
        .style(move |theme: &Theme, status| {
            let palette = tokens(theme).palette;
            let (background, text_color) = match (status, message) {
                (button::Status::Hovered, Message::Close) => (Some(color!(0xc42b1c)), Color::WHITE),
                (button::Status::Pressed, Message::Close) => (Some(color!(0xa92417)), Color::WHITE),
                (button::Status::Hovered, _) => (Some(palette.accent), palette.foreground),
                (button::Status::Pressed, _) => (
                    Some(Color {
                        a: (palette.accent.a * 2.0).min(0.24),
                        ..palette.accent
                    }),
                    palette.foreground,
                ),
                (_, _) => (None, palette.muted_foreground),
            };
            button::Style {
                background: background.map(Into::into),
                text_color,
                ..Default::default()
            }
        });
    tooltip(control, label)
        .side(Side::Bottom)
        .delay(std::time::Duration::from_millis(550))
        .into()
}

pub(super) fn resize_border() -> Element<'static, Message> {
    let edge = Length::Fixed(RESIZE_BORDER);
    column![
        row![
            grip(Direction::NorthWest, edge, edge),
            grip(Direction::North, Fill, edge),
            grip(Direction::NorthEast, edge, edge),
        ],
        row![
            grip(Direction::West, edge, Fill),
            Space::new().width(Fill).height(Fill),
            grip(Direction::East, edge, Fill),
        ]
        .height(Fill),
        row![
            grip(Direction::SouthWest, edge, edge),
            grip(Direction::South, Fill, edge),
            grip(Direction::SouthEast, edge, edge),
        ],
    ]
    .width(Fill)
    .height(Fill)
    .into()
}

fn grip(direction: Direction, width: Length, height: Length) -> Element<'static, Message> {
    let cursor = match direction {
        Direction::North | Direction::South => mouse::Interaction::ResizingVertically,
        Direction::West | Direction::East => mouse::Interaction::ResizingHorizontally,
        Direction::NorthEast | Direction::SouthWest => mouse::Interaction::ResizingDiagonallyUp,
        Direction::NorthWest | Direction::SouthEast => mouse::Interaction::ResizingDiagonallyDown,
    };
    mouse_area(Space::new().width(width).height(height))
        .interaction(cursor)
        .on_press(Message::Resize(direction))
        .into()
}
