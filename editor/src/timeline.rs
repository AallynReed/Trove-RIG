//! Keys over time, as rows or as curves.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::canvas::{self, Action, Event, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme, Vector, keyboard, mouse};
use trove_rig::animation::Track;
use trove_rig::{Animation, Moment};

use crate::app::Message;
use crate::keys::{self, Channel};
use crate::look::{Colors, FONT, MONO};

const SIDE: f32 = 76.0;
const RULER: f32 = 24.0;
const ROW: f32 = 26.0;
const NEAR: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub channel: Channel,
    pub time: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Keys,
    Curves,
}

pub struct Timeline<'a> {
    pub colors: Colors,
    pub animation: &'a Animation,
    pub track: Option<&'a Track>,
    /// Times at which any bone has a key.
    pub all: &'a [f32],
    pub texts: &'a [(f32, String)],
    pub time: f32,
    /// The part that is shown.
    pub range: [f32; 2],
    pub chosen: &'a [Key],
    pub kind: Kind,
    pub channel: Channel,
}

#[derive(Clone, Copy, Debug)]
enum Doing {
    Seeking,
    Sliding {
        from: f32,
    },
    Keys {
        start: Point,
        moved: bool,
        axis: Option<usize>,
        scale: f32,
    },
    Box {
        start: Point,
    },
}

#[derive(Debug, Default)]
pub struct State {
    doing: Option<Doing>,
    adds: bool,
    at: Point,
    /// Lowest and highest value. Stays as it is during a drag.
    values: Option<[f32; 2]>,
}

/// What a curve shows: positions, angles in degrees, or how much it scales.
pub fn shown(channel: Channel, value: &[f32]) -> [f32; 3] {
    match channel {
        Channel::Position => [value[0], value[1], value[2]],
        Channel::Rotation => keys::to_angles(&[value[0], value[1], value[2], value[3]]),
        Channel::Scale => [value[0], value[4], value[8]],
    }
}

/// The other way around: changes one of the shown numbers in a value.
pub fn change(channel: Channel, value: &mut [f32], axis: usize, to: f32) {
    match channel {
        Channel::Position => value[axis] = to,
        Channel::Scale => value[axis * 4] = to,
        Channel::Rotation => {
            let mut angles = shown(channel, value);
            angles[axis] = to;
            value.copy_from_slice(&keys::from_angles(&angles));
        }
    }
}

/// Moves angles by whole turns to where they are closest to the one before.
fn unwind(points: &mut [[f32; 3]]) {
    for i in 1..points.len() {
        for axis in 0..3 {
            let away = points[i][axis] - points[i - 1][axis];
            points[i][axis] -= (away / 360.0).round() * 360.0;
        }
    }
}

impl Timeline<'_> {
    fn x(&self, time: f32, width: f32) -> f32 {
        let [first, last] = self.range;
        SIDE + (time - first) / (last - first) * (width - SIDE - 12.0)
    }

    fn time_at(&self, x: f32, width: f32) -> f32 {
        let [first, last] = self.range;
        first + (x - SIDE) / (width - SIDE - 12.0) * (last - first)
    }

    fn on_frame(&self, time: f32) -> f32 {
        let step = keys::step(self.animation);
        ((time / step).round() * step).clamp(0.0, self.animation.duration)
    }

    fn times(&self, channel: Channel) -> Vec<f32> {
        let track = self.track.map(|track| channel.curve(track));
        track.map_or(Vec::new(), |curve| keys::times(curve, self.animation))
    }

    fn sample(&self, channel: Channel, time: f32) -> Option<[f32; 3]> {
        let curve = channel.curve(self.track?);
        let mut value = vec![0.0; channel.size()];
        let step = keys::step(self.animation);
        curve.sample(
            &Moment::new(time, self.animation.duration, step),
            &mut value,
        );
        Some(shown(channel, &value))
    }

    /// The curve at every few pixels.
    fn points(&self, width: f32) -> Vec<(f32, [f32; 3])> {
        let count = ((width - SIDE) / 3.0).max(2.0) as usize;
        let [first, last] = self.range;
        let (first, last) = (first.max(0.0), last.min(self.animation.duration));
        let times = (0..=count).map(|i| first + (last - first) * i as f32 / count as f32);
        let points = times.filter_map(|time| Some((time, self.sample(self.channel, time)?)));
        let (times, mut values): (Vec<_>, Vec<_>) = points.unzip();
        if self.channel == Channel::Rotation {
            unwind(&mut values);
        }
        times.into_iter().zip(values).collect()
    }

    fn values(&self, width: f32) -> [f32; 2] {
        let points = self.points(width);
        let all = points.iter().flat_map(|(_, values)| values);
        let (least, most) = all.fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        if least > most {
            return [-1.0, 1.0];
        }
        let room = ((most - least) * 0.12).max(match self.channel {
            Channel::Position => (most.abs() * 0.05).max(1e-3),
            Channel::Rotation => 5.0,
            Channel::Scale => 0.1,
        });
        [least - room, most + room]
    }

    fn y(&self, value: f32, [least, most]: [f32; 2], height: f32) -> f32 {
        RULER + (most - value) / (most - least) * (height - RULER)
    }

    /// Keys in the picture, with their axis if they are on a curve.
    fn dots(&self, size: Size, values: [f32; 2]) -> Vec<(Key, Point, Option<usize>)> {
        let mut dots = Vec::new();
        if self.kind == Kind::Keys {
            for (row, channel) in Channel::ALL.into_iter().enumerate() {
                let y = RULER + ROW * (row as f32 + 0.5);
                for time in self.times(channel) {
                    let at = Point::new(self.x(time, size.width), y);
                    dots.push((Key { channel, time }, at, None));
                }
            }
            return dots;
        }
        let points = self.points(size.width);
        for time in self.times(self.channel) {
            let Some(mut own) = self.sample(self.channel, time) else {
                continue;
            };
            if self.channel == Channel::Rotation {
                // The same whole turns as the line has there.
                let near = points.partition_point(|(own, _)| *own < time);
                if let Some((_, line)) = points.get(near).or(points.last()) {
                    let mut pair = [*line, own];
                    unwind(&mut pair);
                    own = pair[1];
                }
            }
            for (axis, value) in own.into_iter().enumerate() {
                let at = Point::new(self.x(time, size.width), self.y(value, values, size.height));
                let key = Key {
                    channel: self.channel,
                    time,
                };
                dots.push((key, at, Some(axis)));
            }
        }
        dots
    }

    fn is_chosen(&self, key: &Key) -> bool {
        let close = keys::step(self.animation) * 0.25;
        let same = |own: &Key| own.channel == key.channel && (own.time - key.time).abs() < close;
        self.chosen.iter().any(same)
    }
}

impl canvas::Program<Message> for Timeline<'_> {
    type State = State;

    fn update(
        &self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        if let Event::Keyboard(keyboard::Event::ModifiersChanged(keys)) = event {
            state.adds = keys.shift() || keys.command();
            return None;
        }
        let Event::Mouse(event) = event else {
            return None;
        };
        let at = cursor.position()? - Vector::new(bounds.x, bounds.y);
        state.at = at;
        let size = bounds.size();
        let values = state.values.unwrap_or_else(|| match self.kind {
            Kind::Curves if state.doing.is_some() => self.values(size.width),
            Kind::Curves if matches!(event, mouse::Event::ButtonPressed(_)) => {
                self.values(size.width)
            }
            _ => [0.0, 1.0],
        });
        let publish = |message| Some(Action::publish(message).and_capture());
        match event {
            mouse::Event::ButtonPressed(button) if cursor.is_over(bounds) => {
                let time = self.time_at(at.x, size.width);
                if *button != mouse::Button::Left {
                    state.doing = Some(Doing::Sliding { from: time });
                    return Some(Action::request_redraw().and_capture());
                }
                if at.y < RULER {
                    state.doing = Some(Doing::Seeking);
                    return publish(Message::Seek(self.on_frame(time)));
                }
                let dots = self.dots(size, values);
                let near = dots.into_iter().map(|dot| (dot.1.distance(at), dot));
                let near = near.min_by(|a, b| a.0.total_cmp(&b.0));
                let Some((_, (key, _, axis))) = near.filter(|(far, _)| *far < NEAR) else {
                    state.doing = Some(Doing::Box { start: at });
                    return Some(Action::request_redraw().and_capture());
                };
                state.values = Some(values);
                state.doing = Some(Doing::Keys {
                    start: at,
                    moved: false,
                    axis,
                    scale: (values[1] - values[0]) / (size.height - RULER).max(1.0),
                });
                let chosen = match (self.is_chosen(&key), state.adds) {
                    (true, false) => return Some(Action::capture()),
                    (true, true) => {
                        let others = self.chosen.iter().filter(|own| **own != key);
                        others.copied().collect()
                    }
                    (false, true) => self.chosen.iter().copied().chain([key]).collect(),
                    (false, false) => vec![key],
                };
                publish(Message::ChooseKeys(chosen))
            }
            mouse::Event::CursorMoved { .. } => match state.doing.as_mut()? {
                Doing::Seeking => {
                    publish(Message::Seek(self.on_frame(self.time_at(at.x, size.width))))
                }
                Doing::Sliding { from } => {
                    let by = *from - self.time_at(at.x, size.width);
                    publish(Message::ShowTimes(self.range.map(|own| own + by)))
                }
                Doing::Box { .. } => Some(Action::request_redraw().and_capture()),
                Doing::Keys {
                    start,
                    moved,
                    axis,
                    scale,
                } => {
                    if !*moved && at.distance(*start) < 4.0 {
                        return None;
                    }
                    let begins = !std::mem::replace(moved, true);
                    let width = size.width;
                    let by = self.time_at(at.x, width) - self.time_at(start.x, width);
                    let step = keys::step(self.animation);
                    let value = axis.map(|axis| (axis, (start.y - at.y) * *scale));
                    publish(Message::DragKeys {
                        begins,
                        time: (by / step).round() * step,
                        value,
                    })
                }
            },
            mouse::Event::ButtonReleased(_) => {
                state.values = None;
                match state.doing.take()? {
                    Doing::Keys { moved: true, .. } => publish(Message::DragEnded),
                    Doing::Box { start } if start.distance(at) < 4.0 => {
                        publish(Message::ChooseKeys(Vec::new()))
                    }
                    Doing::Box { start } => {
                        let place = area(start, at);
                        let values = match self.kind {
                            Kind::Curves => self.values(size.width),
                            Kind::Keys => values,
                        };
                        let dots = self.dots(size, values).into_iter();
                        let inside = dots.filter(|dot| place.contains(dot.1)).map(|dot| dot.0);
                        let mut chosen = match state.adds {
                            true => self.chosen.to_vec(),
                            false => Vec::new(),
                        };
                        for key in inside {
                            if !chosen.contains(&key) {
                                chosen.push(key);
                            }
                        }
                        publish(Message::ChooseKeys(chosen))
                    }
                    _ => Some(Action::request_redraw()),
                }
            }
            mouse::Event::WheelScrolled { delta } if cursor.is_over(bounds) => {
                let steps = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y,
                    mouse::ScrollDelta::Pixels { y, .. } => *y / 60.0,
                };
                let middle = self.time_at(at.x.max(SIDE), size.width);
                let by = 0.85f32.powf(steps);
                let range = self.range.map(|own| middle + (own - middle) * by);
                publish(Message::ShowTimes(range))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let colors = &self.colors;
        let size = bounds.size();
        let width = size.width;
        let line = |color: Color, width: f32| Stroke::default().with_color(color).with_width(width);
        let text = |content: String, at: Point, color: Color, mono: bool| Text {
            content,
            position: at,
            color,
            size: 11.0.into(),
            font: if mono { MONO } else { FONT },
            align_y: Vertical::Center,
            ..Text::default()
        };
        let duration = self.animation.duration;
        let [begin, end] = [0.0, duration].map(|time| self.x(time, width).clamp(SIDE, width));
        frame.fill_rectangle(
            Point::new(begin, RULER),
            Size::new((end - begin).max(0.0), size.height - RULER),
            colors.card,
        );

        let step = keys::step(self.animation);
        let pixels = (self.x(step, width) - self.x(0.0, width)).max(1e-6);
        let every = [
            1, 2, 5, 10, 15, 30, 60, 150, 300, 600, 1500, 3000, 9000, 30000,
        ]
        .into_iter()
        .find(|every| *every as f32 * pixels >= 48.0)
        .unwrap_or(100_000);
        let first = ((self.range[0].max(0.0) / step) as i64 / every) * every;
        let mut number = first;
        let now = self.x(self.time, width);
        while number as f32 * step <= self.range[1].min(duration + step * 0.5) {
            let x = self.x(number as f32 * step, width);
            if x >= SIDE {
                let top = Point::new(x, RULER - 5.0);
                frame.stroke(
                    &Path::line(top, Point::new(x, size.height)),
                    line(colors.line, 1.0),
                );
                if (x - now).abs() > 26.0 {
                    frame.fill_text(Text {
                        align_x: Horizontal::Center.into(),
                        ..text(number.to_string(), Point::new(x, 9.0), colors.muted, true)
                    });
                }
            }
            number += every;
        }

        let values = match (self.kind, state.values) {
            (Kind::Curves, Some(values)) => values,
            (Kind::Curves, None) => self.values(width),
            (Kind::Keys, _) => [0.0, 1.0],
        };
        let visible = |x: f32| x >= SIDE - 1.0 && x <= width;
        if self.kind == Kind::Keys {
            let mut rows = Vec::new();
            if self.track.is_some() {
                rows.extend(Channel::ALL.map(|channel| channel.name()));
            }
            rows.push("All bones");
            if !self.texts.is_empty() {
                rows.push("Events");
            }
            for (row, name) in rows.iter().enumerate() {
                let y = RULER + ROW * (row as f32 + 1.0);
                let middle = Point::new(10.0, y - ROW * 0.5);
                frame.fill_text(text(name.to_string(), middle, colors.muted, false));
                let ends = [0.0, width].map(|x| Point::new(x, y));
                frame.stroke(&Path::line(ends[0], ends[1]), line(colors.line, 1.0));
            }
            let own = if self.track.is_some() { 3.5 } else { 0.5 };
            for &time in self.all {
                let at = Point::new(self.x(time, width), RULER + ROW * own);
                if visible(at.x) {
                    frame.fill(&Path::circle(at, 2.5), colors.stroke);
                }
            }
            let mut free = 0.0;
            for (i, (time, name)) in self.texts.iter().enumerate() {
                let at = Point::new(self.x(*time, width), RULER + ROW * (own + 1.0));
                if !visible(at.x) {
                    continue;
                }
                frame.fill(&Path::circle(at, 2.5), colors.muted);
                let next = self.texts.get(i + 1).map(|next| self.x(next.0, width));
                if at.x > free && next.is_none_or(|next| next - at.x > 10.0) {
                    let at = at + Vector::new(6.0, 0.0);
                    frame.fill_text(text(name.clone(), at, colors.muted, false));
                    free = at.x + name.chars().count() as f32 * 6.5;
                }
            }
        } else if self.track.is_some() {
            let gap = round_gap((values[1] - values[0]) / 5.0);
            let first = (values[0] / gap).ceil() as i64;
            let last = (values[1] / gap).floor() as i64;
            for part in first..=last {
                let value = part as f32 * gap;
                let y = self.y(value, values, size.height);
                let ends = [SIDE, width].map(|x| Point::new(x, y));
                frame.stroke(&Path::line(ends[0], ends[1]), line(colors.line, 1.0));
                frame.fill_text(Text {
                    align_x: Horizontal::Right.into(),
                    ..text(short(value), Point::new(SIDE - 8.0, y), colors.muted, true)
                });
            }
            let points = self.points(width);
            for axis in 0..3 {
                let path = Path::new(|path| {
                    for (i, (time, own)) in points.iter().enumerate() {
                        let x = self.x(*time, width);
                        let at = Point::new(x, self.y(own[axis], values, size.height));
                        match i {
                            0 => path.move_to(at),
                            _ => path.line_to(at),
                        }
                    }
                });
                frame.stroke(&path, line(colors.axes[axis], 1.5));
            }
        }
        if self.track.is_some() {
            for (key, at, axis) in self.dots(size, values) {
                if !visible(at.x) {
                    continue;
                }
                let chosen = self.is_chosen(&key);
                let color = match (chosen, axis) {
                    (true, _) => colors.accent,
                    (false, Some(axis)) => colors.axes[axis],
                    (false, None) => colors.text,
                };
                let reach = match (chosen, axis) {
                    (true, _) => 5.5,
                    (false, None) => 4.5,
                    (false, Some(_)) => 3.5,
                };
                let diamond = Path::new(|path| {
                    path.move_to(at + Vector::new(0.0, -reach));
                    path.line_to(at + Vector::new(reach, 0.0));
                    path.line_to(at + Vector::new(0.0, reach));
                    path.line_to(at + Vector::new(-reach, 0.0));
                    path.close();
                });
                frame.fill(&diamond, color);
                frame.stroke(&diamond, line(colors.card, 1.0));
            }
        }

        let x = self.x(self.time, width);
        if visible(x) {
            let ends = [0.0, size.height].map(|y| Point::new(x, y));
            frame.stroke(&Path::line(ends[0], ends[1]), line(colors.accent, 1.5));
            let content = format!("{}", (self.time / step).round());
            let wide = content.len() as f32 * 7.0 + 10.0;
            let left = (x - wide * 0.5).clamp(0.0, (width - wide).max(0.0));
            let tag =
                Path::rounded_rectangle(Point::new(left, 1.0), Size::new(wide, 16.0), 4.0.into());
            frame.fill(&tag, colors.accent);
            frame.fill_text(Text {
                align_x: Horizontal::Center.into(),
                ..text(
                    content,
                    Point::new(left + wide * 0.5, 9.0),
                    colors.on_accent,
                    true,
                )
            });
        }
        if let Some(Doing::Box { start }) = state.doing {
            let place = area(start, state.at);
            let fill = Color {
                a: 0.12,
                ..colors.text
            };
            frame.fill_rectangle(place.position(), place.size(), fill);
            let path = Path::rectangle(place.position(), place.size());
            frame.stroke(&path, line(colors.stroke, 1.0));
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        match state.doing {
            Some(Doing::Sliding { .. } | Doing::Keys { .. }) => mouse::Interaction::Grabbing,
            Some(_) => mouse::Interaction::default(),
            None => match cursor.position_in(bounds) {
                Some(at) if at.y < RULER => mouse::Interaction::ResizingHorizontally,
                _ => mouse::Interaction::default(),
            },
        }
    }
}

/// 1, 2 or 5 with any number of zeros, and at least this much.
fn round_gap(least: f32) -> f32 {
    let base = 10f32.powf(least.log10().floor());
    let steps = [1.0, 2.0, 5.0, 10.0];
    let fits = steps.into_iter().find(|step| step * base >= least);
    fits.unwrap_or(10.0) * base
}

fn area(a: Point, b: Point) -> Rectangle {
    Rectangle::new(
        Point::new(a.x.min(b.x), a.y.min(b.y)),
        Size::new((a.x - b.x).abs(), (a.y - b.y).abs()),
    )
}

pub fn short(value: f32) -> String {
    let places = match value.abs() {
        v if v >= 1000.0 => 0,
        v if v >= 100.0 => 1,
        v if v >= 1.0 => 2,
        _ => 3,
    };
    let text = format!("{value:.places$}");
    let is_nothing = text.starts_with('-') && !text.contains(|c| ('1'..='9').contains(&c));
    text[usize::from(is_nothing)..].to_string()
}
