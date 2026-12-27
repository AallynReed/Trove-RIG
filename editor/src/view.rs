//! How the window is laid out.

use iced::widget::{
    Space, button, canvas, center, column, container, mouse_area, opaque, row, shader, stack, text,
};
use iced::{Alignment, Color, Length, Padding, mouse};
use trove_rig::Skeleton;

use crate::app::{App, Field, Message, Part, Tab, Tool};
use crate::gpu::Picture;
use crate::keys::{self, Channel};
use crate::look::{self, Colors, Face, GAP, Icon, ROW};
use crate::overlay::Overlay;
use crate::project::{Clip, Rig};
use crate::timeline::{self, Kind, Timeline};

type Element<'a> = iced::Element<'a, Message>;

const TAB: f32 = 104.0;
const BAR: f32 = 48.0;
pub const BONES: &str = "bones";

pub fn view(app: &App) -> Element<'_> {
    let colors = app.colors();
    let compact = app.size.width < 1000.0;
    let (left, right) = if compact { (200, 220) } else { (260, 300) };
    let list = match app.tab {
        Tab::Rig => bones(app, colors),
        Tab::Animate => column![
            container(clips(app, colors)).height(Length::FillPortion(2)),
            container(bones(app, colors)).height(Length::FillPortion(3)),
        ]
        .spacing(GAP)
        .into(),
    };
    let above = row![
        stage(app, colors),
        container(inspector(app, colors)).width(right),
    ];
    let mut main = column![above.spacing(GAP).height(Length::Fill)].spacing(GAP);
    if app.tab == Tab::Animate {
        let high = (app.size.height * 0.32).clamp(172.0, 340.0);
        main = main.push(container(time(app, colors, compact)).height(high));
    }
    let body = row![container(list).width(left), main].spacing(GAP);
    let whole = column![
        top(app, colors, compact),
        container(body)
            .padding(Padding::from([0.0, GAP]))
            .height(Length::Fill),
        status(app, colors),
    ];
    let whole = container(whole)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(colors.ground.into()),
            text_color: Some(colors.text),
            ..Default::default()
        });
    match app.ask {
        Some(_) => stack![whole, question(colors)].into(),
        None => whole.into(),
    }
}

fn top(app: &App, colors: Colors, compact: bool) -> Element<'_> {
    let tab = |which: Tab, icon: Icon, label: &'static str| {
        let ink = if app.tab == which {
            colors.text
        } else {
            colors.muted
        };
        let inside = look::middle([
            look::icon(icon, ink, 16.0),
            text(label).size(13).color(ink).into(),
        ]);
        button(center(inside))
            .width(TAB)
            .height(34)
            .padding(0)
            .style(look::face(colors, Face::Flat))
            .on_press(Message::Go(which))
    };
    let tabs = row![
        tab(Tab::Rig, Icon::Rig, "Rig"),
        tab(Tab::Animate, Icon::Animate, "Animate"),
    ]
    .spacing(4);
    let at = app.tabs.interpolate(0.0, TAB + 4.0, app.now);
    let pill = container(Space::new())
        .width(20)
        .height(3)
        .style(move |_| container::Style {
            background: Some(colors.accent.into()),
            border: look::edge(Color::TRANSPARENT, 0.0, 1.5),
            ..Default::default()
        });
    let pill = container(pill)
        .height(BAR)
        .padding(Padding::default().left(at + (TAB - 20.0) * 0.5).bottom(3))
        .align_y(Alignment::End);
    let tabs = stack![container(tabs).center_y(BAR), pill].width(TAB * 2.0 + 4.0);

    let project = &app.project;
    let undo = project.can_undo().then_some(Message::Undo);
    let redo = project.can_redo().then_some(Message::Redo);
    let mut tools = row![
        look::tool(colors, Face::Flat, Icon::Undo, "Undo (Ctrl+Z)", undo),
        look::tool(colors, Face::Flat, Icon::Redo, "Redo (Ctrl+Y)", redo),
        look::tool(
            colors,
            Face::Flat,
            Icon::Theme,
            "Light or dark",
            Some(Message::SwitchTheme)
        ),
        Space::new().width(6),
        look::labelled(colors, Face::Button, "New", Some(Message::New)),
        look::labelled(colors, Face::Button, "Open", Some(Message::Choose)),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    if !compact {
        let own = look::labelled(colors, Face::Button, "Save as", Some(Message::SaveAs));
        tools = tools.push(own);
    }
    let save = project.has_changes().then_some(Message::Save);
    let kind = if save.is_some() {
        Face::Main
    } else {
        Face::Button
    };
    tools = tools.push(look::labelled(colors, kind, "Save", save));
    container(row![tabs, Space::new().width(Length::Fill), tools].align_y(Alignment::Center))
        .padding([0.0, GAP])
        .height(BAR)
        .into()
}

fn header<'a>(title: &'a str, tools: Vec<Element<'a>>) -> Element<'a> {
    container(
        row![
            look::heading(title),
            Space::new().width(Length::Fill),
            row(tools).spacing(2)
        ]
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([0.0, 6.0]).left(12))
    .center_y(36)
    .into()
}

/// The bones in the order of the tree, with how deep they are and whether others hang from them.
pub fn tree(skeleton: &Skeleton, folded: impl Fn(usize) -> bool) -> Vec<(usize, usize, bool)> {
    let mut children = vec![Vec::new(); skeleton.bones.len()];
    let mut next = Vec::new();
    for (i, bone) in skeleton.bones.iter().enumerate().rev() {
        match bone.parent {
            Some(parent) => children[parent].push(i),
            None => next.push((i, 0)),
        }
    }
    let mut rows = Vec::new();
    while let Some((bone, depth)) = next.pop() {
        rows.push((bone, depth, !children[bone].is_empty()));
        if !folded(bone) {
            next.extend(children[bone].iter().map(|&child| (child, depth + 1)));
        }
    }
    rows
}

/// A row of a list, with a mark at its left if it is the chosen one.
fn line<'a>(
    colors: Colors,
    chosen: bool,
    message: Message,
    content: impl Into<Element<'a>>,
) -> Element<'a> {
    let mark = container(Space::new())
        .width(3)
        .height(14)
        .style(move |_| container::Style {
            background: chosen.then(|| colors.accent.into()),
            border: look::edge(Color::TRANSPARENT, 0.0, 1.5),
            ..Default::default()
        });
    let kind = if chosen { Face::ChosenRow } else { Face::Row };
    let inside = row![mark, content.into()]
        .spacing(4)
        .align_y(Alignment::Center);
    button(container(inside).center_y(Length::Fill))
        .width(Length::Fill)
        .height(ROW)
        .padding([0, 4])
        .style(look::face(colors, kind))
        .on_press(message)
        .into()
}

fn name<'a>(colors: Colors, name: &'a str, instead: &'a str) -> Element<'a> {
    let (own, color) = match name.is_empty() {
        true => (instead, colors.muted),
        false => (name, colors.text),
    };
    let own = text(own)
        .size(13)
        .color(color)
        .wrapping(text::Wrapping::None);
    container(own).width(Length::Fill).clip(true).into()
}

fn nothing<'a>(colors: Colors, label: &'a str) -> Element<'a> {
    container(look::quiet(colors, label))
        .padding([8, 12])
        .into()
}

#[derive(Clone, Debug, PartialEq)]
struct Choice<T> {
    value: T,
    name: String,
}

impl<T> std::fmt::Display for Choice<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

/// Leaves out the middle of a name that is too long, as names often only differ at the end.
fn shorten(name: &str, most: usize) -> String {
    let count = name.chars().count();
    if count <= most {
        return name.to_string();
    }
    let part = (most - 3) / 2;
    let start = name.chars().take(part);
    let end = name.chars().skip(count - part);
    start.chain("...".chars()).chain(end).collect()
}

fn bones(app: &App, colors: Colors) -> Element<'_> {
    let edits = app.tab == Tab::Rig;
    let tools = match edits {
        true => vec![
            look::tool(
                colors,
                Face::Flat,
                Icon::Add,
                "Add a bone here (A)",
                Some(Message::AddBone),
            ),
            look::tool(
                colors,
                Face::Flat,
                Icon::Remove,
                "Remove this bone (Delete)",
                app.bone.map(|_| Message::RemoveBone),
            ),
        ],
        false => Vec::new(),
    };
    let mut parts = column![header("Bones", tools)];
    let mut rigs = app.project.rigs();
    let documents = &app.project.documents;
    rigs.retain(|rig| *rig == app.rig || documents[rig.document].is_rig());
    if rigs.len() > 1 {
        let own = |rig: Rig| Choice {
            value: rig,
            name: match app.project.skeleton(rig) {
                Some(skeleton) if !skeleton.name.is_empty() => shorten(&skeleton.name, 18),
                _ => shorten(&app.project.documents[rig.document].name, 18),
            },
        };
        let all = rigs.into_iter().map(own).collect();
        let picker = look::picker(colors, all, Some(own(app.rig)), |own| {
            Message::ChooseRig(own.value)
        });
        parts = parts.push(container(picker).padding(Padding::from([0, 8]).bottom(6)));
    }
    let search = look::field(colors, "Search", &app.search, Message::Search);
    parts = parts.push(container(search).padding(Padding::from([0, 8]).bottom(6)));

    let Some(skeleton) = app.project.skeleton(app.rig) else {
        return look::card(colors, parts).height(Length::Fill).into();
    };
    let wanted = app.search.trim().to_lowercase();
    let rows: Vec<_> = match wanted.is_empty() {
        true => tree(skeleton, |bone| app.folded.contains(&bone)),
        false => {
            let all = skeleton.bones.iter().enumerate();
            let found = all.filter(|(_, bone)| bone.name.to_lowercase().contains(&wanted));
            found.map(|(i, _)| (i, 0, false)).collect()
        }
    };
    if rows.is_empty() {
        parts = parts.push(nothing(colors, "No bone has this in its name"));
    }
    let rows = rows.into_iter().map(|(bone, depth, holds)| {
        let fold: Element<'_> = match holds {
            true => {
                let icon = match app.folded.contains(&bone) {
                    true => Icon::Closed,
                    false => Icon::Open,
                };
                mouse_area(look::icon(icon, colors.muted, 12.0))
                    .on_press(Message::Fold(bone))
                    .interaction(mouse::Interaction::Pointer)
                    .into()
            }
            false => Space::new().width(12).into(),
        };
        let inside = row![
            Space::new().width(depth.min(12) as f32 * 10.0),
            fold,
            name(colors, &skeleton.bones[bone].name, "Unnamed"),
        ]
        .spacing(4)
        .align_y(Alignment::Center);
        line(
            colors,
            app.bone == Some(bone),
            Message::ChooseBone(Some(bone)),
            inside,
        )
    });
    let rows = column(rows).padding(Padding::from([0, 8]).bottom(6));
    parts = parts.push(look::list(colors, BONES, rows));
    look::card(colors, parts).height(Length::Fill).into()
}

fn clips(app: &App, colors: Colors) -> Element<'_> {
    let tools = vec![
        look::tool(
            colors,
            Face::Flat,
            Icon::New,
            "Add animations from files",
            Some(Message::ChooseMore),
        ),
        look::tool(
            colors,
            Face::Flat,
            Icon::Add,
            "New animation",
            Some(Message::AddClip),
        ),
        look::tool(
            colors,
            Face::Flat,
            Icon::Remove,
            "Remove this animation",
            app.clip.map(|_| Message::RemoveClip),
        ),
    ];
    let mut rows = column![].padding(Padding::from([0, 8]).bottom(6));
    let documents = &app.project.documents;
    for (index, document) in documents.iter().enumerate() {
        let many = document.animations.len() > 1 && documents.len() > 1;
        let close = || {
            let own = mouse_area(look::icon(Icon::Remove, colors.muted, 12.0))
                .on_press(Message::CloseFile(index))
                .interaction(mouse::Interaction::Pointer);
            (index != app.rig.document).then(|| look::hint(colors, own, "Close this file"))
        };
        if many {
            let own = container(look::quiet(colors, &document.name)).width(Length::Fill);
            let own = row![own.clip(true)].push(close());
            rows = rows.push(container(own).padding([0, 6]).center_y(24));
        }
        for (animation, own) in document.animations.iter().enumerate() {
            let clip = Clip {
                document: index,
                animation,
            };
            let close = if many { None } else { close() };
            let inside = row![name(colors, &own.name, "Unnamed")]
                .push(close)
                .align_y(Alignment::Center);
            let chosen = app.clip == Some(clip);
            rows = rows.push(line(colors, chosen, Message::ChooseClip(clip), inside));
        }
    }
    if app.project.clips().is_empty() {
        rows = rows.push(nothing(colors, "Add an animation to start"));
    }
    let parts = column![
        header("Animations", tools),
        look::list(colors, "animations", rows)
    ];
    look::card(colors, parts).height(Length::Fill).into()
}

struct Stage<'a>(&'a App);

impl shader::Program<Message> for Stage<'_> {
    type State = ();
    type Primitive = Picture;

    fn draw(&self, _: &(), _: mouse::Cursor, bounds: iced::Rectangle) -> Picture {
        self.0.picture([bounds.width, bounds.height])
    }
}

fn stage(app: &App, colors: Colors) -> Element<'_> {
    let tool = |own: Tool, icon: Icon, label: &'static str| {
        let kind = if app.tool == own {
            Face::Chosen
        } else {
            Face::Flat
        };
        look::tool(colors, kind, icon, label, Some(Message::Tool(own)))
    };
    let tools = row![
        tool(Tool::Select, Icon::Select, "Choose (V)"),
        tool(Tool::Move, Icon::Move, "Move (G)"),
        tool(Tool::Turn, Icon::Turn, "Rotate (R)"),
        Space::new().width(6),
        look::hint(
            colors,
            look::check(colors, "Along the bone", app.own_axes, Message::SwitchAxes),
            "The arrows point where the bone does (X)",
        ),
        Space::new().width(Length::Fill),
        look::tool(
            colors,
            Face::Flat,
            Icon::Frame,
            "Show the bone (F)",
            Some(Message::Frame)
        ),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    let tools = container(tools).padding([0, 6]).center_y(36);

    let shows_bones = app.shown[Part::Bones as usize];
    let overlay = Overlay {
        colors,
        orbit: app.orbit,
        bones: if shows_bones { &app.ends } else { &[] },
        skeleton: app.project.skeleton(app.rig).map(|own| &**own),
        show_names: app.shown[Part::Names as usize],
        chosen: app.bone,
        tool: app.tool,
        axes: app.handle_axes(),
    };
    let parts = [
        (Part::Mesh, "Mesh"),
        (Part::Bones, "Bones"),
        (Part::Grid, "Grid"),
        (Part::Names, "Names"),
    ];
    let shown = parts.map(|(part, label)| {
        look::check(colors, label, app.shown[part as usize], Message::Show(part))
    });
    let shown = container(row(shown).spacing(2))
        .padding(2)
        .style(move |_| container::Style {
            background: Some(colors.panel.into()),
            border: look::edge(colors.line, 1.0, look::RADIUS + 1.0),
            ..Default::default()
        });
    let picture = stack![
        shader(Stage(app)).width(Length::Fill).height(Length::Fill),
        canvas(overlay).width(Length::Fill).height(Length::Fill),
        container(shown)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(8)
            .align_y(Alignment::End),
    ];
    let picture = container(picture).padding(Padding::new(1.0).top(0));
    look::card(colors, column![tools, look::line(colors), picture])
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn draft(app: &App, field: Field, instead: String) -> String {
    match &app.draft {
        Some((own, text)) if *own == field => text.clone(),
        _ => instead,
    }
}

fn typed<'a>(app: &App, colors: Colors, field: Field, value: String) -> Element<'a> {
    let value = draft(app, field, value);
    look::field(colors, "", &value, move |text| Message::Type(field, text))
        .on_submit(Message::Typed)
        .into()
}

fn labelled<'a>(colors: Colors, label: &'a str, content: impl Into<Element<'a>>) -> Element<'a> {
    row![
        container(look::quiet(colors, label)).width(58),
        content.into()
    ]
    .align_y(Alignment::Center)
    .into()
}

fn inspector(app: &App, colors: Colors) -> Element<'_> {
    let mut parts = column![]
        .spacing(6)
        .padding(Padding::from([0, 12]).bottom(12));
    let clip = app.clip.filter(|_| app.tab == Tab::Animate);
    if let Some(animation) = clip.and_then(|clip| app.project.animation(clip)) {
        let step = keys::step(animation);
        let frames = format!("{}", (animation.duration / step).round());
        let rate = format!(
            "{} frames per second, {} seconds",
            (100.0 / step).round() / 100.0,
            timeline::short(animation.duration)
        );
        parts = parts
            .push(container(look::heading("Animation")).center_y(30))
            .push(labelled(
                colors,
                "Name",
                typed(app, colors, Field::ClipName, animation.name.clone()),
            ))
            .push(labelled(
                colors,
                "Frames",
                typed(app, colors, Field::Duration, frames),
            ))
            .push(look::quiet(colors, rate));
    }
    parts = parts.push(container(look::heading("Bone")).center_y(30));
    let skeleton = app.project.skeleton(app.rig);
    let chosen = app.bone.zip(skeleton);
    let Some((bone, skeleton)) = chosen.filter(|(bone, _)| *bone < app.pose.len()) else {
        parts = parts.push(look::quiet(
            colors,
            "Choose a bone in the list or in the view",
        ));
        let parts = look::list(colors, "inspector", parts);
        return look::card(colors, parts).height(Length::Fill).into();
    };
    let own = &skeleton.bones[bone];
    if app.tab == Tab::Rig {
        let most = if app.size.width < 1000.0 { 17 } else { 24 };
        let label = |parent: Option<usize>| Choice {
            value: parent,
            name: parent.map_or("Nothing".to_string(), |i| {
                shorten(&skeleton.bones[i].name, most)
            }),
        };
        // A bone can't hang from what hangs from it.
        let free = |&other: &usize| !skeleton.upwards(other, None).any(|above| above == bone);
        let others = (0..skeleton.bones.len()).filter(free).map(Some);
        let all = [None].into_iter().chain(others).map(label).collect();
        let parent = look::picker(colors, all, Some(label(own.parent)), |own| {
            Message::Hang(own.value)
        });
        parts = parts
            .push(labelled(
                colors,
                "Name",
                typed(app, colors, Field::BoneName, own.name.clone()),
            ))
            .push(labelled(colors, "Parent", parent));
    } else {
        parts = parts.push(name(colors, &own.name, "Unnamed"));
    }
    for channel in Channel::ALL {
        let values = timeline::shown(channel, &channel.of(&app.pose[bone]));
        let title = match channel {
            Channel::Rotation => "Rotation, degrees",
            other => other.name(),
        };
        let fields = [0, 1, 2].map(|axis| {
            let letter = text(["X", "Y", "Z"][axis])
                .size(11)
                .color(colors.axes[axis]);
            let field = Field::Number(channel, axis);
            let own = draft(app, field, timeline::short(values[axis]));
            let own = look::field(colors, "", &own, move |text| Message::Type(field, text))
                .on_submit(Message::Typed)
                .size(12)
                .font(look::MONO)
                .padding([5, 5]);
            row![letter, own]
                .spacing(4)
                .align_y(Alignment::Center)
                .width(Length::Fill)
                .into()
        });
        parts = parts
            .push(look::quiet(colors, title))
            .push(row(fields).spacing(6));
    }
    look::card(colors, look::list(colors, "inspector", parts))
        .height(Length::Fill)
        .into()
}

fn time(app: &App, colors: Colors, compact: bool) -> Element<'_> {
    let Some((clip, animation)) = app
        .clip
        .and_then(|clip| Some((clip, app.project.animation(clip)?)))
    else {
        let own = column![
            look::quiet(colors, "This rig has no animation yet"),
            look::labelled(colors, Face::Main, "New animation", Some(Message::AddClip)),
        ]
        .spacing(10)
        .align_x(Alignment::Center);
        return look::card(colors, center(own)).into();
    };
    let small = |icon, label, message| look::tool(colors, Face::Flat, icon, label, Some(message));
    let mut tools = row![].spacing(2).align_y(Alignment::Center);
    if !compact {
        tools = tools.push(small(Icon::First, "Start (Home)", Message::End(false)));
    }
    let (icon, label) = match app.playing {
        Some(_) => (Icon::Pause, "Stop (Space)"),
        None => (Icon::Play, "Play (Space)"),
    };
    tools = tools
        .push(small(
            Icon::Before,
            "Frame before (Left)",
            Message::Step(-1),
        ))
        .push(small(icon, label, Message::Play))
        .push(small(Icon::After, "Next frame (Right)", Message::Step(1)));
    if !compact {
        tools = tools.push(small(Icon::Last, "End (End)", Message::End(true)));
    }
    let kind = if app.loops { Face::Chosen } else { Face::Flat };
    let frame = format!("{}", (app.time / app.step()).round());
    let last = format!("/ {}", (animation.duration / app.step()).round());
    let bone = app.bone.map(|_| Message::SetKey);
    let track = app
        .bone
        .and_then(|bone| app.project.track(app.rig, clip, bone));
    tools = tools
        .push(look::tool(
            colors,
            kind,
            Icon::Loop,
            "Play again and again",
            Some(Message::Loop),
        ))
        .push(Space::new().width(6))
        .push(container(typed(app, colors, Field::Frame, frame)).width(56))
        .push(look::quiet(colors, last))
        .push(Space::new().width(Length::Fill));
    if app.kind == Kind::Curves {
        let all = Channel::ALL.map(|channel| (channel, channel.name()));
        tools = tools
            .push(look::choice(colors, &all, app.channel, Message::Channel))
            .push(Space::new().width(4));
    }
    tools = tools
        .push(look::choice(
            colors,
            &[(Kind::Keys, "Keys"), (Kind::Curves, "Curves")],
            app.kind,
            Message::Kind,
        ))
        .push(Space::new().width(4))
        .push(look::tool(
            colors,
            Face::Flat,
            Icon::Key,
            "Set a key here (K)",
            bone,
        ))
        .push(look::tool(
            colors,
            Face::Flat,
            Icon::Unkey,
            "Remove keys (Delete)",
            track.map(|_| Message::RemoveKeys),
        ));
    let timeline = Timeline {
        colors,
        animation,
        track,
        all: &app.all_times,
        texts: &app.texts,
        time: app.time,
        range: app.range,
        chosen: &app.chosen,
        kind: app.kind,
        channel: app.channel,
    };
    let picture = canvas(timeline).width(Length::Fill).height(Length::Fill);
    let parts = column![
        container(tools).padding([0, 6]).center_y(36),
        look::line(colors),
        container(picture).padding(Padding::new(1.0).top(0)),
    ];
    look::card(colors, parts).into()
}

fn status(app: &App, colors: Colors) -> Element<'_> {
    let left = match &app.notice {
        Some((notice, true)) => text(notice).size(12).color(colors.danger),
        Some((notice, false)) => look::quiet(colors, notice),
        None => look::quiet(
            colors,
            "Drag to turn, middle button to move, wheel to come closer",
        ),
    };
    let bones = app
        .project
        .skeleton(app.rig)
        .map_or(0, |own| own.bones.len());
    let count = |count: usize, one: &str| match count {
        1 => format!("1 {one}"),
        _ => format!("{count} {one}s"),
    };
    let right = format!(
        "{}, {}",
        count(bones, "bone"),
        count(app.triangles(), "triangle")
    );
    let parts = row![
        container(left.wrapping(text::Wrapping::None))
            .width(Length::Fill)
            .clip(true),
        look::quiet(colors, right),
    ]
    .spacing(12);
    container(parts).padding([0, 12]).center_y(ROW + 4.0).into()
}

fn question<'a>(colors: Colors) -> Element<'a> {
    let buttons = row![
        look::labelled(colors, Face::Button, "Cancel", Some(Message::Cancel)),
        Space::new().width(Length::Fill),
        look::labelled(colors, Face::Button, "Don't save", Some(Message::Discard)),
        look::labelled(colors, Face::Main, "Save", Some(Message::SaveFirst)),
    ]
    .spacing(8);
    let parts = column![
        look::heading("Save your changes?"),
        look::quiet(colors, "They are lost if you don't save them."),
        Space::new().height(8),
        buttons,
    ]
    .spacing(6);
    let own = look::card(colors, parts).padding(16).width(340);
    let behind = center(opaque(own)).style(move |_| container::Style {
        background: Some(
            Color {
                a: 0.6,
                ..colors.ground
            }
            .into(),
        ),
        ..Default::default()
    });
    opaque(behind)
}
