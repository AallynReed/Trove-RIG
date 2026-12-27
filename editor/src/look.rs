//! Colors, sizes and the small parts everything is made of.

use iced::border::Radius;
use iced::widget::{
    self, button, container, pick_list, row, scrollable, svg, text, text_input, tooltip,
};
use iced::{Alignment, Background, Border, Color, Element, Font, Length, Padding, Shadow, Theme};

pub const RADIUS: f32 = 4.0;
pub const ROUND: f32 = 7.0;
pub const GAP: f32 = 8.0;
pub const ROW: f32 = 28.0;

#[cfg(windows)]
pub const FONT: Font = Font::with_name("Segoe UI Variable Text");
#[cfg(not(windows))]
pub const FONT: Font = Font::DEFAULT;
#[cfg(windows)]
pub const MONO: Font = Font::with_name("Cascadia Mono");
#[cfg(not(windows))]
pub const MONO: Font = Font::MONOSPACE;
pub const BOLD: Font = Font {
    weight: iced::font::Weight::Semibold,
    ..FONT
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub light: bool,
    pub ground: Color,
    pub panel: Color,
    pub card: Color,
    pub raised: Color,
    pub hover: Color,
    pub press: Color,
    pub line: Color,
    pub edge: Color,
    pub stroke: Color,
    pub field: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub danger: Color,
    /// X, Y and Z. Only for what is drawn, never for controls.
    pub axes: [Color; 3],
}

const fn color(hex: u32) -> Color {
    Color::from_rgb8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const DARK: Colors = Colors {
    light: false,
    ground: color(0x191a1d),
    panel: color(0x1f2023),
    card: color(0x26272b),
    raised: color(0x2e2f34),
    hover: color(0x383a40),
    press: color(0x292a2e),
    line: color(0x313237),
    edge: color(0x3f4147),
    stroke: color(0x84858e),
    field: color(0x1a1b1e),
    text: color(0xf0f0f3),
    muted: color(0xa8a9b1),
    accent: color(0xe8822e),
    on_accent: color(0x17181a),
    danger: color(0xf0b4ab),
    axes: [color(0xe06c6c), color(0x86c06c), color(0x6fa8e8)],
};

pub const LIGHT: Colors = Colors {
    light: true,
    ground: color(0xefeff2),
    panel: color(0xf6f6f8),
    card: color(0xfcfcfd),
    raised: color(0xffffff),
    hover: color(0xe9e9ed),
    press: color(0xdfdfe4),
    line: color(0xdcdce1),
    edge: color(0xc9c9d0),
    stroke: color(0x6e6f78),
    field: color(0xffffff),
    text: color(0x1b1b1f),
    muted: color(0x5c5d66),
    accent: color(0x9c4400),
    on_accent: color(0xffffff),
    danger: color(0xa4262c),
    axes: [color(0xb93333), color(0x3d7a24), color(0x2a68b0)],
};

pub fn bytes(color: Color, alpha: f32) -> [u8; 4] {
    let [r, g, b, _] = color.into_rgba8();
    [r, g, b, (alpha * 255.0) as u8]
}

impl Colors {
    pub fn theme(&self) -> Theme {
        let palette = iced::theme::Palette {
            background: self.ground,
            text: self.text,
            primary: self.accent,
            success: self.accent,
            warning: self.danger,
            danger: self.danger,
        };
        Theme::custom(if self.light { "Light" } else { "Dark" }, palette)
    }
}

pub fn edge(color: Color, width: f32, radius: impl Into<Radius>) -> Border {
    Border {
        color,
        width,
        radius: radius.into(),
    }
}

pub fn card<'a, M: 'a>(
    colors: Colors,
    content: impl Into<Element<'a, M>>,
) -> container::Container<'a, M> {
    container(content).style(move |_| container::Style {
        background: Some(colors.panel.into()),
        border: edge(colors.line, 1.0, ROUND),
        ..Default::default()
    })
}

pub fn heading<'a>(content: impl text::IntoFragment<'a>) -> widget::Text<'a> {
    text(content).size(13).font(BOLD)
}

pub fn quiet<'a>(colors: Colors, content: impl text::IntoFragment<'a>) -> widget::Text<'a> {
    text(content).size(12).color(colors.muted)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Rig,
    Animate,
    New,
    Add,
    Remove,
    Undo,
    Redo,
    Theme,
    Select,
    Move,
    Turn,
    Play,
    Pause,
    First,
    Last,
    Before,
    After,
    Loop,
    Key,
    Unkey,
    Open,
    Closed,
    Frame,
}

impl Icon {
    fn path(self) -> &'static str {
        match self {
            Self::Rig => {
                "M3 3.2 A1.7 1.7 0 1 0 6.4 3.2 A1.7 1.7 0 1 0 3 3.2 M5.8 4.5 9 8.2M9.6 12.8 A1.7 1.7 0 1 0 13 12.8 A1.7 1.7 0 1 0 9.6 12.8 M8.4 9.2 A1.4 1.4 0 1 0 11.2 9.2 A1.4 1.4 0 1 0 8.4 9.2 M10.4 10.5 10.8 11.2"
            }
            Self::Animate => "M1.5 8h2.2l2-5 3.6 10 2-5h3.2",
            Self::New => "M3.5 1.8h5.6l3.4 3.4v9h-9zM9 2v3.4h3.4",
            Self::Add => "M8 2.8v10.4M2.8 8h10.4",
            Self::Remove => "M3.6 3.6l8.8 8.8M12.4 3.6l-8.8 8.8",
            Self::Undo => "M5.6 2.6 2.4 5.8l3.2 3.2M2.6 5.8h7a3.8 3.8 0 0 1 0 7.6H6",
            Self::Redo => "M10.4 2.6l3.2 3.2-3.2 3.2M13.4 5.8h-7a3.8 3.8 0 0 0 0 7.6H10",
            Self::Theme => {
                "M8 2.2 A5.8 5.8 0 1 0 8 13.8 A5.8 5.8 0 1 0 8 2.2 M8 2.2v11.6M10.6 3v10M12.6 4.8v6.4"
            }
            Self::Select => "M4 2.2l8.4 7-4 .5 2.2 4-1.8 1-2.2-4.1L4 13z",
            Self::Move => {
                "M8 1.6v12.8M1.6 8h12.8M6.2 3.4 8 1.6l1.8 1.8M6.2 12.6 8 14.4l1.8-1.8M3.4 6.2 1.6 8l1.8 1.8M12.6 6.2 14.4 8l-1.8 1.8"
            }
            Self::Turn => "M13 5.2A5.8 5.8 0 1 0 13.8 8M13.4 1.8v3.6H9.8",
            Self::Play => "M4.5 2.8l8.5 5.2-8.5 5.2z",
            Self::Pause => "M5 3v10M11 3v10",
            Self::First => "M3.4 3v10M12.6 3.4 6 8l6.6 4.6z",
            Self::Last => "M12.6 3v10M3.4 3.4 10 8l-6.6 4.6z",
            Self::Before => "M10.4 3.2 5.2 8l5.2 4.8",
            Self::After => "M5.6 3.2 10.8 8l-5.2 4.8",
            Self::Loop => {
                "M4 5.2h7.2a2.8 2.8 0 0 1 2.4 4M12 10.8H4.8a2.8 2.8 0 0 1-2.4-4M9.4 3l2.2 2.2-2.2 2.2M6.6 8.6 4.4 10.8 6.6 13"
            }
            Self::Key => "M8 2.2 13.8 8 8 13.8 2.2 8zM8 5.6v4.8M5.6 8h4.8",
            Self::Unkey => "M8 2.2 13.8 8 8 13.8 2.2 8zM5.6 8h4.8",
            Self::Open => "M4 6l4 4 4-4",
            Self::Closed => "M6 4l4 4-4 4",
            Self::Frame => {
                "M2.2 5.4V2.2h3.2M10.6 2.2h3.2v3.2M13.8 10.6v3.2h-3.2M5.4 13.8H2.2v-3.2M5.8 8 A2.2 2.2 0 1 0 10.2 8 A2.2 2.2 0 1 0 5.8 8"
            }
        }
    }
}

pub fn icon<'a, M: 'a>(which: Icon, color: Color, size: f32) -> Element<'a, M> {
    let data = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16' fill='none' stroke='#000' \
         stroke-width='1.5' stroke-linecap='round' stroke-linejoin='round'><path d='{}'/></svg>",
        which.path()
    );
    svg(svg::Handle::from_memory(data.into_bytes()))
        .width(size)
        .height(size)
        .style(move |_, _| svg::Style { color: Some(color) })
        .into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    /// With a border around it.
    Button,
    /// Only shows up under the pointer.
    Flat,
    Chosen,
    Main,
    Row,
    ChosenRow,
}

pub fn face(colors: Colors, face: Face) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hot = status == button::Status::Hovered;
        let down = status == button::Status::Pressed;
        let off = status == button::Status::Disabled;
        let under = |rest: Option<Color>| match () {
            () if down => Some(colors.press),
            () if hot => Some(colors.hover),
            () => rest,
        };
        let (background, border) = match face {
            Face::Button if off => (Some(colors.panel), edge(colors.line, 1.0, RADIUS)),
            Face::Button => (under(Some(colors.raised)), edge(colors.edge, 1.0, RADIUS)),
            Face::Flat | Face::Row => (under(None), edge(Color::TRANSPARENT, 0.0, RADIUS)),
            Face::Chosen => (Some(colors.hover), edge(colors.stroke, 1.0, RADIUS)),
            Face::ChosenRow => (Some(colors.raised), edge(colors.edge, 1.0, RADIUS)),
            Face::Main => {
                let mut fill = colors.accent;
                fill.a = if down {
                    0.8
                } else if hot {
                    0.9
                } else {
                    1.0
                };
                (Some(fill), edge(colors.accent, 0.0, RADIUS))
            }
        };
        let text_color = match face {
            Face::Main => colors.on_accent,
            _ if off => Color {
                a: 0.55,
                ..colors.muted
            },
            _ => colors.text,
        };
        button::Style {
            background: background.map(Background::Color),
            text_color,
            border,
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn labelled<'a, M: Clone + 'a>(
    colors: Colors,
    kind: Face,
    label: &'a str,
    message: Option<M>,
) -> button::Button<'a, M> {
    button(container(text(label).size(13)).center_y(Length::Fill))
        .height(ROW)
        .padding(Padding::from([0.0, 12.0]))
        .style(face(colors, kind))
        .on_press_maybe(message)
}

/// Only an icon, with its name and key beside the pointer.
pub fn tool<'a, M: Clone + 'a>(
    colors: Colors,
    kind: Face,
    which: Icon,
    label: &'a str,
    message: Option<M>,
) -> Element<'a, M> {
    let ink = match (&message, kind) {
        (None, _) => Color {
            a: 0.45,
            ..colors.muted
        },
        (_, Face::Chosen) => colors.accent,
        _ => colors.text,
    };
    let own = button(container(icon(which, ink, 16.0)).center(Length::Fill))
        .width(ROW)
        .height(ROW)
        .padding(0)
        .style(face(colors, kind))
        .on_press_maybe(message);
    hint(colors, own, label)
}

pub fn hint<'a, M: 'a>(
    colors: Colors,
    own: impl Into<Element<'a, M>>,
    label: &'a str,
) -> Element<'a, M> {
    let label = container(text(label).size(12).color(colors.text))
        .padding([4, 8])
        .style(move |_| container::Style {
            background: Some(colors.raised.into()),
            border: edge(colors.edge, 1.0, RADIUS),
            ..Default::default()
        });
    tooltip(own, label, tooltip::Position::Bottom)
        .gap(4)
        .delay(std::time::Duration::from_millis(400))
        .into()
}

/// Choices of which one is taken.
pub fn choice<'a, M: Clone + 'a, T: Copy + PartialEq + 'a>(
    colors: Colors,
    all: &[(T, &'a str)],
    chosen: T,
    message: impl Fn(T) -> M,
) -> Element<'a, M> {
    let parts = all.iter().map(|&(own, label)| {
        let kind = if own == chosen {
            Face::ChosenRow
        } else {
            Face::Flat
        };
        let color = if own == chosen {
            colors.text
        } else {
            colors.muted
        };
        let label = text(label).size(12).color(color);
        button(container(label).center_y(Length::Fill))
            .height(22)
            .padding([0, 10])
            .style(face(colors, kind))
            .on_press(message(own))
            .into()
    });
    container(row(parts).spacing(2))
        .padding(2)
        .style(move |_| container::Style {
            background: Some(colors.field.into()),
            border: edge(colors.edge, 1.0, RADIUS + 1.0),
            ..Default::default()
        })
        .into()
}

pub fn field<'a, M: Clone + 'a>(
    colors: Colors,
    hint: &str,
    value: &str,
    change: impl Fn(String) -> M + 'a,
) -> text_input::TextInput<'a, M> {
    text_input(hint, value)
        .size(13)
        .padding([5, 8])
        .on_input(change)
        .style(move |_, status| {
            let border = match status {
                text_input::Status::Focused { .. } => edge(colors.accent, 1.0, RADIUS),
                text_input::Status::Hovered => edge(colors.stroke, 1.0, RADIUS),
                _ => edge(colors.edge, 1.0, RADIUS),
            };
            text_input::Style {
                background: colors.field.into(),
                border,
                icon: colors.muted,
                placeholder: colors.muted,
                value: colors.text,
                selection: Color {
                    a: 0.35,
                    ..colors.accent
                },
            }
        })
}

pub fn picker<'a, M: Clone + 'a, T: Clone + ToString + PartialEq + 'a>(
    colors: Colors,
    all: Vec<T>,
    chosen: Option<T>,
    message: impl Fn(T) -> M + 'a,
) -> Element<'a, M> {
    pick_list(all, chosen, message)
        .text_size(13)
        .padding([5, 8])
        .width(Length::Fill)
        .style(move |_, status| pick_list::Style {
            text_color: colors.text,
            placeholder_color: colors.muted,
            handle_color: colors.muted,
            background: match status {
                pick_list::Status::Hovered => colors.hover.into(),
                _ => colors.raised.into(),
            },
            border: edge(colors.edge, 1.0, RADIUS),
        })
        .menu_style(move |_| iced::overlay::menu::Style {
            background: colors.raised.into(),
            border: edge(colors.edge, 1.0, RADIUS),
            text_color: colors.text,
            selected_text_color: colors.text,
            selected_background: colors.hover.into(),
            shadow: Shadow::default(),
        })
        .into()
}

pub fn list<'a, M: 'a>(
    colors: Colors,
    id: &'static str,
    content: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    let bar = scrollable::Scrollbar::new()
        .width(6)
        .scroller_width(6)
        .margin(2);
    scrollable(content)
        .id(id)
        .direction(scrollable::Direction::Vertical(bar))
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |theme, status| {
            let mut style = scrollable::default(theme, status);
            style.container = container::Style::default();
            style.vertical_rail.background = None;
            style.vertical_rail.border = edge(Color::TRANSPARENT, 0.0, 3.0);
            style.vertical_rail.scroller.background = colors.stroke.into();
            style.vertical_rail.scroller.border = edge(Color::TRANSPARENT, 0.0, 3.0);
            style
        })
        .into()
}

pub fn check<'a, M: Clone + 'a>(
    colors: Colors,
    label: &'a str,
    on: bool,
    message: M,
) -> Element<'a, M> {
    let kind = if on { Face::Chosen } else { Face::Flat };
    let color = if on { colors.text } else { colors.muted };
    button(container(text(label).size(12).color(color)).center_y(Length::Fill))
        .height(24)
        .padding([0, 9])
        .style(face(colors, kind))
        .on_press(message)
        .into()
}

pub fn line<'a, M: 'a>(colors: Colors) -> Element<'a, M> {
    container(widget::Space::new())
        .width(Length::Fill)
        .height(1)
        .style(move |_| container::background(colors.line))
        .into()
}

pub fn middle<'a, M: 'a>(parts: impl IntoIterator<Item = Element<'a, M>>) -> widget::Row<'a, M> {
    row(parts).align_y(Alignment::Center).spacing(6)
}
