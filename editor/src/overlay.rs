//! What lies over the 3D view: names, handles, and what the mouse does there.

use std::f32::consts::{PI, TAU};

use iced::widget::canvas::{self, Action, Event, Frame, Geometry, Path, Stroke, Text};
use iced::{Point, Rectangle, Renderer, Theme, Vector, mouse};
use trove_rig::Skeleton;
use trove_rig::camera::View;
use trove_rig::ray::Ray;

use crate::app::{Message, Tool};
use crate::look::{Colors, FONT};
use crate::orbit::{Orbit, Side};
use crate::shape::{cross, dot, minus, plus, unit};

/// How long the handles are.
const REACH: f32 = 84.0;
/// How near to something a click has to be.
const NEAR: f32 = 9.0;
/// How long the arms of the small axes are, and how far from the corner they are.
const ARM: f32 = 22.0;
const CORNER: f32 = 40.0;

pub struct Overlay<'a> {
    pub colors: Colors,
    pub orbit: Orbit,
    /// Where each bone starts and ends. Empty if they are hidden.
    pub bones: &'a [[[f32; 3]; 2]],
    pub skeleton: Option<&'a Skeleton>,
    pub show_names: bool,
    pub chosen: Option<usize>,
    pub tool: Tool,
    /// Which ways the handles point.
    pub axes: [[f32; 3]; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Doing {
    Turning,
    Sliding,
    Handle {
        axis: usize,
        /// Which way the handle pointed at the start, and where.
        way: [f32; 3],
        place: [f32; 3],
        /// Where the pointer was, along the handle or as an angle around it.
        last: f32,
        done: f32,
    },
    /// Across the screen.
    Free {
        place: [f32; 3],
        start: [f32; 3],
    },
}

#[derive(Debug, Default)]
pub struct State {
    doing: Option<Doing>,
    last: Point,
    over: Option<usize>,
    handle: Option<usize>,
}

struct Screen {
    view: View,
    size: [f32; 2],
}

impl Screen {
    fn point(&self, place: &[f32; 3]) -> Option<Point> {
        let from = self.view.position();
        if dot(&minus(place, &from), &self.view.back()) > -1e-6 {
            return None;
        }
        let [x, y, _] = self.view.to_window(self.size, *place);
        (x.is_finite() && y.is_finite()).then(|| Point::new(x, self.size[1] - y))
    }

    fn ray(&self, at: Point) -> Ray {
        Ray {
            from: self.view.position(),
            along: self.view.ray(self.size, [at.x, self.size[1] - at.y]),
        }
    }

    /// How long something at this place has to be to look `pixels` long.
    fn length(&self, place: &[f32; 3], pixels: f32) -> f32 {
        let away = -dot(&minus(place, &self.view.position()), &self.view.back());
        away * 2.0 * self.view.inverse_projection[5] * pixels / self.size[1]
    }

    /// Where the pointer is along a line through `place`.
    fn along(&self, place: &[f32; 3], axis: &[f32; 3], at: Point) -> Option<f32> {
        let ray = self.ray(at);
        let normal = cross(axis, &cross(axis, &ray.along));
        let through = dot(&normal, &ray.along);
        if through.abs() < 1e-5 {
            return None;
        }
        let far = dot(&normal, &minus(place, &ray.from)) / through;
        Some(dot(&minus(&ray.point(far), place), axis))
    }

    /// Where the pointer is on the plane through `place`.
    fn on_plane(&self, place: &[f32; 3], normal: &[f32; 3], at: Point) -> Option<[f32; 3]> {
        let ray = self.ray(at);
        let through = dot(normal, &ray.along);
        if through.abs() < 1e-4 {
            return None;
        }
        Some(ray.point(dot(normal, &minus(place, &ray.from)) / through))
    }

    /// The angle of the pointer around an axis. Seen from the side, it goes along the screen instead.
    fn around(&self, place: &[f32; 3], axis: &[f32; 3], at: Point) -> f32 {
        let away = unit(&minus(place, &self.view.position()));
        if dot(axis, &away).abs() < 0.15 {
            let across = unit(&cross(axis, &away));
            let [right, up] = [self.view.right(), self.view.up()].map(|side| dot(&across, &side));
            let middle = self.point(place).unwrap_or_default();
            return ((at.x - middle.x) * right - (at.y - middle.y) * up) / REACH;
        }
        let Some(hit) = self.on_plane(place, axis, at) else {
            return 0.0;
        };
        let [x, y] = beside(axis);
        let out = minus(&hit, place);
        dot(&out, &y).atan2(dot(&out, &x))
    }
}

/// Two directions square to an axis, so that a turn goes from the first to the second.
fn beside(axis: &[f32; 3]) -> [[f32; 3]; 2] {
    let other = match axis[0].abs() < 0.8 {
        true => [1.0, 0.0, 0.0],
        false => [0.0, 1.0, 0.0],
    };
    let x = unit(&cross(&other, axis));
    [x, cross(axis, &x)]
}

fn to_segment(at: Point, a: Point, b: Point) -> f32 {
    let (whole, part) = (b - a, at - a);
    let size = whole.x * whole.x + whole.y * whole.y;
    let t = match size > 0.0 {
        true => ((part.x * whole.x + part.y * whole.y) / size).clamp(0.0, 1.0),
        false => 0.0,
    };
    at.distance(a + whole * t)
}

impl Overlay<'_> {
    fn screen(&self, bounds: Rectangle) -> Screen {
        let size = [bounds.width, bounds.height];
        Screen {
            view: self.orbit.view(size),
            size,
        }
    }

    fn bone_at(&self, screen: &Screen, at: Point) -> Option<usize> {
        let far = |[a, b]: &[[f32; 3]; 2]| {
            let (a, b) = (screen.point(a)?, screen.point(b)?);
            // The start of a bone counts more than the way to its child.
            Some((at.distance(a) - 3.0).min(to_segment(at, a, b)))
        };
        let near = self.bones.iter().enumerate();
        let near = near.filter_map(|(i, bone)| Some((i, far(bone)?)));
        let best = near.min_by(|a, b| a.1.total_cmp(&b.1))?;
        (best.1 < NEAR).then_some(best.0)
    }

    fn handle_place(&self) -> Option<[f32; 3]> {
        if self.tool == Tool::Select {
            return None;
        }
        Some(self.bones.get(self.chosen?)?[0])
    }

    fn ring(&self, screen: &Screen, place: &[f32; 3], axis: usize) -> Vec<(Point, bool)> {
        let radius = screen.length(place, REACH);
        let [x, y] = beside(&self.axes[axis]);
        let from = screen.view.back();
        let points = (0..=64).filter_map(|i| {
            let (sin, cos) = (i as f32 / 64.0 * TAU).sin_cos();
            let out = plus(&x.map(|v| v * cos), &y, sin);
            let front = dot(&out, &from) > -0.05;
            Some((screen.point(&plus(place, &out, radius))?, front))
        });
        points.collect()
    }

    /// 3 is the middle.
    fn handle_at(&self, screen: &Screen, at: Point) -> Option<usize> {
        let place = self.handle_place()?;
        let middle = screen.point(&place)?;
        if self.tool == Tool::Move && at.distance(middle) < NEAR {
            return Some(3);
        }
        let far = |axis: usize| match self.tool {
            Tool::Move => {
                let end = plus(&place, &self.axes[axis], screen.length(&place, REACH));
                Some(to_segment(at, middle, screen.point(&end)?))
            }
            _ => {
                let ring = self.ring(screen, &place, axis);
                let pairs = ring.windows(2).filter(|pair| pair[0].1 && pair[1].1);
                let far = pairs.map(|pair| to_segment(at, pair[0].0, pair[1].0));
                Some(far.fold(f32::MAX, f32::min))
            }
        };
        let near = (0..3).filter_map(|axis| Some((axis, far(axis)?)));
        let best = near.min_by(|a, b| a.1.total_cmp(&b.1))?;
        (best.1 < NEAR).then_some(best.0)
    }

    fn small_axes(&self, screen: &Screen) -> [(Point, usize, Side); 3] {
        let middle = Point::new(screen.size[0] - CORNER, CORNER);
        let [right, up] = [screen.view.right(), screen.view.up()];
        let sides = [Side::Right, Side::Top, Side::Front];
        let along = |i: usize, own: usize| self.orbit.axes[own][i].abs();
        [0, 1, 2].map(|i| {
            let mut axis = [0.0; 3];
            axis[i] = 1.0;
            let end = middle + Vector::new(dot(&axis, &right), -dot(&axis, &up)) * ARM;
            let own = (0..3).max_by(|&a, &b| along(i, a).total_cmp(&along(i, b)));
            (end, i, sides[own.unwrap_or(i)])
        })
    }

    /// How far things went since the button was pressed.
    fn drag(&self, state: &mut State, screen: &Screen, at: Point) -> Option<Message> {
        match state.doing.as_mut()? {
            Doing::Handle {
                way,
                place,
                last,
                done,
                ..
            } => {
                if self.tool == Tool::Move {
                    *done = screen.along(place, way, at)? - *last;
                    return Some(Message::MoveBone(way.map(|v| v * *done)));
                }
                let now = screen.around(place, way, at);
                *done += (now - *last + PI).rem_euclid(TAU) - PI;
                *last = now;
                Some(Message::TurnBone(*way, *done))
            }
            Doing::Free { place, start } => {
                let now = screen.on_plane(place, &screen.view.back(), at)?;
                Some(Message::MoveBone(minus(&now, start)))
            }
            _ => None,
        }
    }

    fn grab(&self, screen: &Screen, at: Point) -> Option<Doing> {
        let axis = self.handle_at(screen, at)?;
        let place = self.handle_place()?;
        if axis == 3 {
            let start = screen.on_plane(&place, &screen.view.back(), at)?;
            return Some(Doing::Free { place, start });
        }
        let way = self.axes[axis];
        let last = match self.tool {
            Tool::Move => screen.along(&place, &way, at)?,
            _ => screen.around(&place, &way, at),
        };
        Some(Doing::Handle {
            axis,
            way,
            place,
            last,
            done: 0.0,
        })
    }
}

impl canvas::Program<Message> for Overlay<'_> {
    type State = State;

    fn update(
        &self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        let Event::Mouse(event) = event else {
            return None;
        };
        let screen = self.screen(bounds);
        let at = cursor.position()? - Vector::new(bounds.x, bounds.y);
        match event {
            mouse::Event::CursorMoved { .. } => {
                let moved = at - state.last;
                state.last = at;
                let message = match state.doing {
                    Some(Doing::Turning) => Message::Orbit(moved),
                    Some(Doing::Sliding) => Message::Slide(moved, screen.size),
                    Some(_) => self.drag(state, &screen, at)?,
                    None => {
                        let inside = cursor.is_over(bounds);
                        let handle = inside.then(|| self.handle_at(&screen, at)).flatten();
                        let over = (inside && handle.is_none())
                            .then(|| self.bone_at(&screen, at))
                            .flatten();
                        let same = (state.handle, state.over) == (handle, over);
                        (state.handle, state.over) = (handle, over);
                        return (!same).then(Action::request_redraw);
                    }
                };
                Some(Action::publish(message).and_capture())
            }
            mouse::Event::ButtonPressed(button) if cursor.is_over(bounds) => {
                state.last = at;
                match button {
                    mouse::Button::Right => state.doing = Some(Doing::Turning),
                    mouse::Button::Middle => state.doing = Some(Doing::Sliding),
                    mouse::Button::Left => {
                        let axes = self.small_axes(&screen);
                        if let Some(side) = axes.iter().find(|own| own.0.distance(at) < NEAR) {
                            return Some(Action::publish(Message::LookFrom(side.2)).and_capture());
                        }
                        if let Some(doing) = self.grab(&screen, at) {
                            state.doing = Some(doing);
                            return Some(Action::publish(Message::DragStarted).and_capture());
                        }
                        match self.bone_at(&screen, at) {
                            Some(bone) => {
                                return Some(
                                    Action::publish(Message::PickBone(bone)).and_capture(),
                                );
                            }
                            None => state.doing = Some(Doing::Turning),
                        }
                    }
                    _ => return None,
                }
                Some(Action::request_redraw().and_capture())
            }
            mouse::Event::ButtonReleased(_) => {
                let doing = state.doing.take()?;
                match doing {
                    Doing::Handle { .. } | Doing::Free { .. } => {
                        Some(Action::publish(Message::DragEnded))
                    }
                    _ => Some(Action::request_redraw()),
                }
            }
            mouse::Event::WheelScrolled { delta } if cursor.is_over(bounds) => {
                let steps = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y,
                    mouse::ScrollDelta::Pixels { y, .. } => *y / 60.0,
                };
                Some(Action::publish(Message::Zoom(steps)).and_capture())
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
        let screen = self.screen(bounds);
        let colors = &self.colors;
        let over = state.over.filter(|_| state.doing.is_none());
        let others = (0..self.bones.len()).filter(|_| self.show_names);
        let mut taken: Vec<Rectangle> = Vec::new();
        for bone in self.chosen.into_iter().chain(over).chain(others) {
            let place = self.bones.get(bone).and_then(|own| screen.point(&own[0]));
            let own = self.skeleton.and_then(|own| own.bones.get(bone));
            let (Some(place), Some(own)) = (place, own) else {
                continue;
            };
            let place = place + Vector::new(9.0, 6.0);
            let wide = own.name.chars().count() as f32 * 6.8;
            let area = Rectangle::new(place, iced::Size::new(wide, 15.0));
            if taken.iter().any(|other| other.intersects(&area)) {
                continue;
            }
            taken.push(area);
            let chosen = self.chosen == Some(bone);
            let color = if chosen { colors.accent } else { colors.text };
            for (by, color) in [(1.0, colors.ground), (0.0, color)] {
                frame.fill_text(Text {
                    content: own.name.clone(),
                    position: place + Vector::new(by, by),
                    color,
                    size: 12.0.into(),
                    font: FONT,
                    ..Text::default()
                });
            }
        }
        if let Some(place) = self.handle_place()
            && let Some(middle) = screen.point(&place)
        {
            let held = match state.doing {
                Some(Doing::Handle { axis, .. }) => Some(axis),
                Some(Doing::Free { .. }) => Some(3),
                _ => state.handle,
            };
            for axis in 0..3 {
                let hot = held == Some(axis);
                let color = if hot { colors.text } else { colors.axes[axis] };
                let stroke =
                    Stroke::default()
                        .with_color(color)
                        .with_width(if hot { 3.0 } else { 2.0 });
                if self.tool == Tool::Move {
                    let end = plus(&place, &self.axes[axis], screen.length(&place, REACH));
                    let Some(end) = screen.point(&end) else {
                        continue;
                    };
                    frame.stroke(&Path::line(middle, end), stroke);
                    frame.fill(&Path::circle(end, 5.0), color);
                } else {
                    let ring = self.ring(&screen, &place, axis);
                    let path = Path::new(|path| {
                        for pair in ring.windows(2).filter(|pair| pair[0].1 && pair[1].1) {
                            path.move_to(pair[0].0);
                            path.line_to(pair[1].0);
                        }
                    });
                    frame.stroke(&path, stroke);
                }
            }
            if self.tool == Tool::Move {
                let color = if held == Some(3) {
                    colors.text
                } else {
                    colors.accent
                };
                frame.fill(&Path::circle(middle, 5.0), color);
            }
        }

        let corner = Point::new(screen.size[0] - CORNER, CORNER);
        for (end, axis, _) in self.small_axes(&screen) {
            let color = colors.axes[axis];
            let stroke = Stroke::default().with_color(color).with_width(1.5);
            frame.stroke(&Path::line(corner, end), stroke);
            frame.fill(&Path::circle(end, 7.0), color);
            frame.fill_text(Text {
                content: ["X", "Y", "Z"][axis].to_string(),
                position: end,
                color: colors.ground,
                size: 10.0.into(),
                font: FONT,
                align_x: iced::alignment::Horizontal::Center.into(),
                align_y: iced::alignment::Vertical::Center,
                ..Text::default()
            });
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
            Some(_) => mouse::Interaction::Grabbing,
            None if !cursor.is_over(bounds) => mouse::Interaction::default(),
            None if state.handle.is_some() => mouse::Interaction::Grab,
            None if state.over.is_some() => mouse::Interaction::Pointer,
            None => mouse::Interaction::default(),
        }
    }
}
