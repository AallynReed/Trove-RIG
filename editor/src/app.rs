//! The state of the editor and how it changes.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::animation::Easing;
use iced::keyboard::key::Named;
use iced::keyboard::{Key as Button, Modifiers};
use iced::widget::scrollable;
use iced::{Animation, Size, Subscription, Task, Theme, Vector, event, keyboard, window};
use trove_rig::matrix::{self, Matrix4};
use trove_rig::quaternion;
use trove_rig::skeleton::chain_up;
use trove_rig::{Scene, Skeleton, Transform};

use crate::gpu::{Picture, Vertex};
use crate::keys::{self, Channel};
use crate::look::{Colors, DARK, LIGHT, bytes};
use crate::orbit::{Orbit, Side};
use crate::project::{Clip, Document, Project, Rig};
use crate::shape::{self, Shape, cross, length, minus, plus, unit};
use crate::timeline::{self, Key, Kind};
use crate::{settings, view};

const SLOW: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Rig,
    Animate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Move,
    Turn,
}

/// A field that is being typed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    BoneName,
    Number(Channel, usize),
    ClipName,
    Duration,
    Frame,
}

/// What to do once nothing is left to save.
#[derive(Clone, Debug)]
pub enum Then {
    Nothing,
    New,
    Choose,
    Open(Vec<PathBuf>),
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Mesh,
    Bones,
    Grid,
    Names,
}

#[derive(Clone, Debug)]
pub enum Message {
    Go(Tab),
    New,
    Choose,
    ChooseMore,
    Open(Vec<PathBuf>),
    Add(Vec<PathBuf>),
    Save,
    SaveAs,
    SaveTo(usize, Option<PathBuf>, Then),
    Discard,
    Cancel,
    SaveFirst,
    CloseFile(usize),
    Undo,
    Redo,
    SwitchTheme,
    SystemTheme(iced::theme::Mode),
    Resized(Size),
    CloseRequested,
    Press(Button, Modifiers),
    Tick(Instant),

    ChooseRig(Rig),
    ChooseBone(Option<usize>),
    /// In the view, so that the list has to follow.
    PickBone(usize),
    Fold(usize),
    Search(String),
    AddBone,
    RemoveBone,
    Hang(Option<usize>),
    Type(Field, String),
    Typed,

    Tool(Tool),
    SwitchAxes,
    Show(Part),
    Orbit(Vector),
    Slide(Vector, [f32; 2]),
    Zoom(f32),
    LookFrom(Side),
    Frame,
    DragStarted,
    MoveBone([f32; 3]),
    TurnBone([f32; 3], f32),
    DragEnded,

    ChooseClip(Clip),
    AddClip,
    RemoveClip,
    Play,
    Loop,
    Seek(f32),
    Step(i32),
    End(bool),
    ShowTimes([f32; 2]),
    ChooseKeys(Vec<Key>),
    DragKeys {
        begins: bool,
        time: f32,
        value: Option<(usize, f32)>,
    },
    SetKey,
    RemoveKeys,
    Kind(Kind),
    Channel(Channel),
}

pub struct App {
    pub project: Project,
    pub tab: Tab,
    pub rig: Rig,
    pub bone: Option<usize>,
    pub clip: Option<Clip>,
    pub tool: Tool,
    /// The handles point along the bone.
    pub own_axes: bool,
    pub shown: [bool; 4],
    pub search: String,
    pub folded: HashSet<usize>,
    pub draft: Option<(Field, String)>,
    pub time: f32,
    pub playing: Option<(Instant, f32)>,
    pub loops: bool,
    pub range: [f32; 2],
    pub chosen: Vec<Key>,
    pub kind: Kind,
    pub channel: Channel,
    pub orbit: Orbit,
    pub size: Size,
    pub notice: Option<(String, bool)>,
    pub ask: Option<Then>,
    pub tabs: Animation<bool>,
    pub now: Instant,
    pub all_times: Vec<f32>,
    pub texts: Vec<(f32, String)>,
    light: Option<bool>,
    system_light: bool,
    motion: bool,
    moving: Option<(Orbit, Orbit, Instant)>,
    /// The number of this drag, or of what is typed.
    together: u64,
    /// The keys and values before they were dragged.
    dragged: Vec<Key>,
    shape: Shape,
    shape_of: Option<(Arc<Scene>, Arc<Skeleton>)>,
    /// Where each bone is, seen from its parent and in the world.
    pub pose: Vec<Transform>,
    pub world: Vec<Transform>,
    pub ends: Vec<[[f32; 3]; 2]>,
    picture: Picture,
    pictures: u64,
    /// What the mesh was last made from.
    skinned: Option<(Vec<Matrix4>, bool, bool)>,
}

impl Default for App {
    fn default() -> Self {
        let mut app = Self {
            project: Project::with(Document::new()),
            tab: Tab::Rig,
            rig: Rig {
                document: 0,
                skeleton: 0,
            },
            bone: Some(0),
            clip: None,
            tool: Tool::Move,
            own_axes: false,
            shown: [true, true, true, false],
            search: String::new(),
            folded: HashSet::new(),
            draft: None,
            time: 0.0,
            playing: None,
            loops: true,
            range: [0.0, 1.0],
            chosen: Vec::new(),
            kind: Kind::Keys,
            channel: Channel::Rotation,
            orbit: Orbit::default(),
            size: Size::new(1180.0, 720.0),
            notice: None,
            ask: None,
            tabs: Animation::new(false)
                .duration(SLOW)
                .easing(Easing::EaseInOutCubic),
            now: Instant::now(),
            all_times: Vec::new(),
            texts: Vec::new(),
            light: None,
            system_light: false,
            motion: true,
            moving: None,
            together: 1,
            dragged: Vec::new(),
            shape: Shape::default(),
            shape_of: None,
            pose: Vec::new(),
            world: Vec::new(),
            ends: Vec::new(),
            picture: Picture::default(),
            pictures: 0,
            skinned: None,
        };
        app.refresh();
        app
    }
}

impl App {
    pub fn start() -> (Self, Task<Message>) {
        let mut app = Self {
            light: settings::light(),
            motion: settings::motion(),
            ..Self::default()
        };
        app.refresh();
        let files: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
        if !files.is_empty() {
            app.open(files);
        }
        (app, iced::system::theme().map(Message::SystemTheme))
    }

    pub fn title(&self) -> String {
        let Some(document) = self.project.documents.get(self.rig.document) else {
            return "Trove-RIG".to_string();
        };
        let mark = if self.project.has_changes() { "* " } else { "" };
        format!("{mark}{} - Trove-RIG", document.name)
    }

    pub fn theme(&self) -> Theme {
        self.colors().theme()
    }

    pub fn colors(&self) -> Colors {
        if self.light.unwrap_or(self.system_light) {
            LIGHT
        } else {
            DARK
        }
    }

    pub fn set_light(&mut self, light: bool) {
        self.light = Some(light);
        self.refresh();
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut all = vec![
            event::listen_with(|event, status, _| match event {
                iced::Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
                    if status == event::Status::Ignored =>
                {
                    Some(Message::Press(key, modifiers))
                }
                iced::Event::Window(window::Event::FileDropped(path)) => {
                    Some(Message::Open(vec![path]))
                }
                iced::Event::Window(window::Event::Resized(size)) => Some(Message::Resized(size)),
                iced::Event::Window(window::Event::Opened { size, .. }) => {
                    Some(Message::Resized(size))
                }
                iced::Event::Window(window::Event::CloseRequested) => Some(Message::CloseRequested),
                _ => None,
            }),
            iced::system::theme_changes().map(Message::SystemTheme),
        ];
        let moves = self.playing.is_some() || self.moving.is_some();
        if moves || self.tabs.is_animating(self.now) {
            all.push(window::frames().map(Message::Tick));
        }
        Subscription::batch(all)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        self.now = Instant::now();
        if !matches!(
            message,
            Message::Type(..) | Message::Tick(_) | Message::Resized(_)
        ) {
            self.draft = None;
        }
        let task = match self.change(message) {
            Ok(task) => task,
            Err(problem) => {
                self.notice = Some((problem, true));
                Task::none()
            }
        };
        self.settle();
        self.refresh();
        task
    }

    fn change(&mut self, message: Message) -> Result<Task<Message>, String> {
        match message {
            Message::Go(tab) => {
                self.tab = tab;
                self.playing = None;
                self.tabs.go_mut(tab == Tab::Animate, self.now);
                if !self.motion {
                    self.tabs = Animation::new(tab == Tab::Animate).duration(SLOW);
                }
            }
            Message::New => return Ok(self.leave(Then::New)),
            Message::Choose => return Ok(self.leave(Then::Choose)),
            Message::ChooseMore => return Ok(choose(Message::Add)),
            Message::Open(paths) => self.open(paths),
            Message::Add(paths) => {
                let loaded = self.load(&paths);
                self.add(loaded);
            }
            Message::Save => return Ok(self.save(Then::Nothing)),
            Message::SaveAs => return Ok(self.ask_where(self.document(), Then::Nothing)),
            Message::SaveTo(index, path, then) => {
                let Some(path) = path else {
                    return Ok(Task::none());
                };
                self.project.save(index, &path)?;
                self.notice = Some((format!("Saved {}", path.display()), false));
                return Ok(match then {
                    Then::Nothing => Task::none(),
                    then => self.save(then),
                });
            }
            Message::SaveFirst => {
                if let Some(then) = self.ask.take() {
                    return Ok(self.save(then));
                }
            }
            Message::Discard => {
                if let Some(then) = self.ask.take() {
                    return Ok(self.go_on(then));
                }
            }
            Message::Cancel => self.ask = None,
            Message::CloseFile(index) => {
                if self.project.is_changed(index) {
                    return Err("Save this file or undo its changes first".to_string());
                }
                if index == self.rig.document {
                    return Err("This file has the rig that is open".to_string());
                }
                self.project.close(index);
                if self.rig.document > index {
                    self.rig.document -= 1;
                }
                self.clip = self.clip.filter(|clip| clip.document != index);
                if let Some(clip) = &mut self.clip
                    && clip.document > index
                {
                    clip.document -= 1;
                }
            }
            Message::Undo => {
                self.project.undo();
            }
            Message::Redo => {
                self.project.redo();
            }
            Message::SwitchTheme => {
                let light = !self.colors().light;
                self.light = Some(light);
                settings::set_light(light).map_err(|error| error.to_string())?;
            }
            Message::SystemTheme(mode) => self.system_light = mode == iced::theme::Mode::Light,
            Message::Resized(size) => self.size = size,
            Message::CloseRequested => return Ok(self.leave(Then::Quit)),
            Message::Press(key, modifiers) => return self.press(&key, modifiers),
            Message::Tick(now) => self.tick(now),

            Message::ChooseRig(rig) => {
                if rig != self.rig {
                    self.rig = rig;
                    self.bone = None;
                    self.folded.clear();
                    self.look_at_rig();
                }
            }
            Message::ChooseBone(bone) => {
                self.bone = bone;
                self.chosen.clear();
                self.unfold();
            }
            Message::PickBone(bone) => {
                let _ = self.change(Message::ChooseBone(Some(bone)))?;
                self.search.clear();
                let Some(skeleton) = self.project.skeleton(self.rig) else {
                    return Ok(Task::none());
                };
                let rows = view::tree(skeleton, |bone| self.folded.contains(&bone));
                let row = rows.iter().position(|row| row.0 == bone).unwrap_or(0);
                let y = (row as f32 - 3.0).max(0.0) * crate::look::ROW;
                let to = scrollable::AbsoluteOffset { x: 0.0, y };
                return Ok(iced::widget::operation::scroll_to(view::BONES, to));
            }
            Message::Fold(bone) => {
                if !self.folded.remove(&bone) {
                    self.folded.insert(bone);
                }
            }
            Message::Search(search) => self.search = search,
            Message::AddBone => {
                self.bone = Some(self.project.add_bone(self.rig, self.bone)?);
                self.folded.clear();
            }
            Message::RemoveBone => {
                let bone = self.bone.ok_or("Choose a bone first")?;
                self.bone = self.project.remove_bone(self.rig, bone)?;
                self.folded.clear();
            }
            Message::Hang(parent) => {
                let bone = self.bone.ok_or("Choose a bone first")?;
                self.bone = Some(self.project.hang_bone(self.rig, bone, parent)?);
                self.folded.clear();
            }
            Message::Type(field, text) => {
                if self.draft.as_ref().is_none_or(|(own, _)| *own != field) {
                    self.together += 1;
                }
                self.draft = Some((field, text.clone()));
                self.typed(field, &text)?;
            }
            Message::Typed => {}

            Message::Tool(tool) => self.tool = tool,
            Message::SwitchAxes => self.own_axes = !self.own_axes,
            Message::Show(part) => self.shown[part as usize] ^= true,
            Message::Orbit(by) => {
                self.moving = None;
                self.orbit.rotate(by.x, by.y);
            }
            Message::Slide(by, size) => {
                self.moving = None;
                self.orbit.slide(by.x, by.y, size);
            }
            Message::Zoom(steps) => {
                self.moving = None;
                self.orbit.zoom(steps);
            }
            Message::LookFrom(side) => self.look(self.orbit.from_side(side)),
            Message::Frame => self.frame(),
            Message::DragStarted => {
                self.together += 1;
                self.playing = None;
            }
            Message::MoveBone(by) => self.move_bone(by)?,
            Message::TurnBone(axis, angle) => self.turn_bone(axis, angle)?,
            Message::DragEnded => self.together += 1,

            Message::ChooseClip(clip) => {
                self.clip = Some(clip);
                self.chosen.clear();
                (self.time, self.playing) = (0.0, None);
                self.show_all_times();
            }
            Message::AddClip => {
                let clip = self.project.add_animation(self.rig)?;
                return self.change(Message::ChooseClip(clip));
            }
            Message::RemoveClip => {
                let clip = self.clip.take().ok_or("Choose an animation first")?;
                self.project.remove_animation(clip);
            }
            Message::Play => {
                self.playing = match self.playing {
                    Some(_) => None,
                    None if self.clip.is_none() => None,
                    None => {
                        let at_end = self.time >= self.duration() - 1e-4;
                        Some((self.now, if at_end { 0.0 } else { self.time }))
                    }
                };
            }
            Message::Loop => self.loops = !self.loops,
            Message::Seek(time) => {
                self.playing = None;
                self.time = time.clamp(0.0, self.duration());
            }
            Message::Step(frames) => {
                let step = self.step();
                let frame = (self.time / step).round() + frames as f32;
                return self.change(Message::Seek(frame * step));
            }
            Message::End(last) => {
                let time = if last { self.duration() } else { 0.0 };
                return self.change(Message::Seek(time));
            }
            Message::ShowTimes([first, last]) => {
                let room = self.duration().max(self.step()) * 4.0;
                let wide = (last - first).clamp(self.step() * 2.0, room);
                let first = first.clamp(-wide * 0.5, (self.duration() - wide * 0.5).max(0.0));
                self.range = [first, first + wide];
            }
            Message::ChooseKeys(keys) => self.chosen = keys,
            Message::DragKeys {
                begins,
                time,
                value,
            } => {
                if begins {
                    self.together += 1;
                    self.dragged = self.chosen.clone();
                }
                self.drag_keys(time, value)?;
            }
            Message::SetKey => self.set_key()?,
            Message::RemoveKeys => self.remove_keys()?,
            Message::Kind(kind) => {
                self.kind = kind;
                self.chosen.clear();
            }
            Message::Channel(channel) => {
                self.channel = channel;
                self.chosen.clear();
            }
        }
        Ok(Task::none())
    }

    fn press(&mut self, key: &Button, modifiers: Modifiers) -> Result<Task<Message>, String> {
        let animates = self.tab == Tab::Animate;
        if self.ask.is_some() {
            return match key {
                Button::Named(Named::Escape) => self.change(Message::Cancel),
                Button::Named(Named::Enter) => self.change(Message::SaveFirst),
                _ => Ok(Task::none()),
            };
        }
        let letter = match key {
            Button::Character(letter) => letter.to_lowercase(),
            _ => String::new(),
        };
        let message = if modifiers.command() {
            match (letter.as_str(), key) {
                ("n", _) => Message::New,
                ("o", _) => Message::Choose,
                ("s", _) if modifiers.shift() => Message::SaveAs,
                ("s", _) => Message::Save,
                ("z", _) if modifiers.shift() => Message::Redo,
                ("z", _) => Message::Undo,
                ("y", _) => Message::Redo,
                (_, Button::Named(Named::Tab)) => Message::Go(match self.tab {
                    Tab::Rig => Tab::Animate,
                    Tab::Animate => Tab::Rig,
                }),
                _ => return Ok(Task::none()),
            }
        } else if modifiers.alt() {
            return Ok(Task::none());
        } else {
            match (letter.as_str(), key) {
                ("v", _) => Message::Tool(Tool::Select),
                ("g", _) => Message::Tool(Tool::Move),
                ("r", _) => Message::Tool(Tool::Turn),
                ("x", _) => Message::SwitchAxes,
                ("f", _) => Message::Frame,
                ("1", _) => Message::LookFrom(Side::Front),
                ("3", _) => Message::LookFrom(Side::Right),
                ("7", _) => Message::LookFrom(Side::Top),
                ("a", _) if !animates => Message::AddBone,
                ("k", _) if animates => Message::SetKey,
                (_, Button::Named(Named::Space)) if animates => Message::Play,
                (_, Button::Named(Named::ArrowLeft)) if animates => Message::Step(-1),
                (_, Button::Named(Named::ArrowRight)) if animates => Message::Step(1),
                (_, Button::Named(Named::Home)) if animates => Message::End(false),
                (_, Button::Named(Named::End)) if animates => Message::End(true),
                (_, Button::Named(Named::Delete)) if animates => Message::RemoveKeys,
                (_, Button::Named(Named::Delete)) => Message::RemoveBone,
                (_, Button::Named(Named::Escape)) => Message::ChooseBone(None),
                (_, Button::Named(Named::Tab)) => {
                    return Ok(match modifiers.shift() {
                        true => iced::widget::operation::focus_previous(),
                        false => iced::widget::operation::focus_next(),
                    });
                }
                _ => return Ok(Task::none()),
            }
        };
        self.change(message)
    }

    fn tick(&mut self, now: Instant) {
        self.now = now;
        if let Some((from, to, since)) = self.moving {
            let t = now.duration_since(since).as_secs_f32() / SLOW.as_secs_f32();
            if t >= 1.0 {
                self.orbit = to;
                self.moving = None;
            } else {
                self.orbit = from.between(&to, 1.0 - (1.0 - t).powi(3));
            }
        }
        if let Some((since, from)) = self.playing {
            let duration = self.duration();
            let time = from + now.duration_since(since).as_secs_f32();
            if duration <= 0.0 {
                self.playing = None;
            } else if time < duration {
                self.time = time;
            } else if self.loops {
                self.time = time % duration;
            } else {
                (self.time, self.playing) = (duration, None);
            }
        }
    }

    // Files.

    /// The file that what is open belongs to.
    pub fn document(&self) -> usize {
        match (self.tab, self.clip) {
            (Tab::Animate, Some(clip)) => clip.document,
            _ => self.rig.document,
        }
    }

    fn leave(&mut self, then: Then) -> Task<Message> {
        if self.project.has_changes() {
            self.ask = Some(then);
            return Task::none();
        }
        self.go_on(then)
    }

    fn go_on(&mut self, then: Then) -> Task<Message> {
        match then {
            Then::Nothing => {}
            Then::New => self.use_project(Project::with(Document::new())),
            Then::Choose => return choose(Message::Open),
            Then::Open(paths) => self.replace(paths),
            Then::Quit => return iced::exit(),
        }
        Task::none()
    }

    /// Saves every file that changed, one after the other.
    fn save(&mut self, then: Then) -> Task<Message> {
        let count = self.project.documents.len();
        let changed: Vec<_> = (0..count).filter(|&i| self.project.is_changed(i)).collect();
        for index in &changed {
            let Some(path) = self.project.documents[*index].path.clone() else {
                return self.ask_where(*index, then);
            };
            if let Err(problem) = self.project.save(*index, &path) {
                self.notice = Some((format!("Couldn't save {}: {problem}", path.display()), true));
                return Task::none();
            }
            self.notice = Some((format!("Saved {}", path.display()), false));
        }
        if changed.is_empty() && matches!(then, Then::Nothing) {
            self.notice = Some(("Everything is saved".to_string(), false));
        }
        self.go_on(then)
    }

    fn ask_where(&self, index: usize, then: Then) -> Task<Message> {
        let document = &self.project.documents[index];
        let name = match document.path {
            Some(_) => document.name.clone(),
            None => format!("{}.gr2", document.name),
        };
        let mut dialog = rfd::AsyncFileDialog::new()
            .add_filter("Granny 3D", &["gr2"])
            .set_file_name(name);
        if let Some(folder) = document.path.as_ref().and_then(|path| path.parent()) {
            dialog = dialog.set_directory(folder);
        }
        Task::perform(dialog.save_file(), move |file| {
            let path = file.map(|file| file.path().to_path_buf());
            Message::SaveTo(index, path, then.clone())
        })
    }

    /// Files with a rig take the place of what is open. Others only bring their animations.
    pub fn open(&mut self, paths: Vec<PathBuf>) {
        let loaded = self.load(&paths);
        let blank = self.project.documents[0].path.is_none() && !self.project.has_changes();
        let has_rig = |own: &Document| match blank {
            true => !own.skeletons.is_empty(),
            false => own.is_rig(),
        };
        if !loaded.iter().any(has_rig) {
            self.add(loaded);
        } else if self.project.has_changes() {
            self.ask = Some(Then::Open(paths));
        } else {
            self.use_documents(loaded);
        }
    }

    fn add(&mut self, documents: Vec<Document>) {
        let first = self.project.documents.len();
        let (useful, others): (Vec<_>, Vec<_>) = documents
            .into_iter()
            .partition(|own| !own.animations.is_empty());
        if let Some(other) = others.first() {
            self.notice = Some((format!("{} has no animations", other.name), true));
        }
        if useful.is_empty() {
            return;
        }
        for document in useful {
            self.project.add(document);
        }
        self.clip = Some(Clip {
            document: first,
            animation: 0,
        });
        self.chosen.clear();
        (self.time, self.playing) = (0.0, None);
        self.show_all_times();
        let _ = self.change(Message::Go(Tab::Animate));
        self.settle();
        self.refresh();
    }

    fn load(&mut self, paths: &[PathBuf]) -> Vec<Document> {
        let mut loaded = Vec::new();
        for path in paths {
            match Document::open(path) {
                Ok(document) => loaded.push(document),
                Err(problem) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    self.notice = Some((format!("Couldn't open {name}: {problem}"), true));
                }
            }
        }
        loaded
    }

    fn replace(&mut self, paths: Vec<PathBuf>) {
        let loaded = self.load(&paths);
        self.use_documents(loaded);
    }

    fn use_documents(&mut self, mut documents: Vec<Document>) {
        let Some(first) = documents
            .iter()
            .position(Document::is_rig)
            .or_else(|| documents.iter().position(|own| !own.skeletons.is_empty()))
        else {
            return;
        };
        let mut project = Project::with(documents.remove(first));
        let tab = if documents.is_empty() {
            self.tab
        } else {
            Tab::Animate
        };
        for document in documents {
            project.add(document);
        }
        self.use_project(project);
        let _ = self.change(Message::Go(tab));
        self.refresh();
    }

    pub fn use_project(&mut self, project: Project) {
        self.project = project;
        self.rig = Rig {
            document: 0,
            skeleton: 0,
        };
        self.bone = Some(0);
        self.clip = self.project.clips().first().copied();
        self.folded.clear();
        self.chosen.clear();
        self.search.clear();
        (self.time, self.playing) = (0.0, None);
        self.show_all_times();
        self.refresh();
        self.look_at_rig();
    }

    // Bones.

    fn typed(&mut self, field: Field, text: &str) -> Result<(), String> {
        let together = Some(self.together);
        let number = text.trim().replace(',', ".").parse::<f32>();
        let number = number.ok().filter(|number| number.is_finite());
        match (field, number) {
            (Field::BoneName, _) => {
                let bone = self.bone.ok_or("Choose a bone first")?;
                self.project.rename_bone(self.rig, bone, text, together)?;
            }
            (Field::ClipName, _) => {
                let clip = self.clip.ok_or("Choose an animation first")?;
                self.project.rename_animation(clip, text, together);
            }
            (Field::Duration, Some(frames)) if frames >= 1.0 => {
                let clip = self.clip.ok_or("Choose an animation first")?;
                let duration = frames.round() * self.step();
                self.project.set_duration(clip, duration, together);
                self.show_all_times();
            }
            (Field::Frame, Some(frame)) => {
                self.playing = None;
                self.time = (frame.round() * self.step()).clamp(0.0, self.duration());
            }
            (Field::Number(channel, axis), Some(number)) => {
                let bone = self.bone.ok_or("Choose a bone first")?;
                let mut value = channel.of(&self.pose[bone]);
                if (timeline::shown(channel, &value)[axis] - number).abs() < 1e-6 {
                    return Ok(());
                }
                timeline::change(channel, &mut value, axis, number);
                self.place(channel, value, self.together)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Changes one part of where the chosen bone is: of its rest, or as a key.
    fn place(&mut self, channel: Channel, value: Vec<f32>, together: u64) -> Result<(), String> {
        let bone = self.bone.ok_or("Choose a bone first")?;
        if self.tab == Tab::Animate {
            let clip = self.clip.ok_or("Choose or add an animation first")?;
            self.playing = None;
            let key = (channel, self.time);
            return self
                .project
                .set_key(self.rig, clip, bone, key, value, Some(together));
        }
        let mut local = self.pose[bone];
        match channel {
            Channel::Position => local.position.copy_from_slice(&value),
            Channel::Rotation => local.orientation.copy_from_slice(&value),
            Channel::Scale => local.scale_shear.copy_from_slice(&value),
        }
        self.project
            .place_bone(self.rig, bone, local, Some(together));
        Ok(())
    }

    /// The chosen bone and what it hangs from, as they were before this drag.
    fn before_drag(&mut self) -> Result<(Transform, Transform, Transform), String> {
        let bone = self.bone.ok_or("Choose a bone first")?;
        self.project.restart(self.together);
        self.find_pose();
        let skeleton = self.project.skeleton(self.rig).ok_or("No rig is open")?;
        let above = match skeleton.bones[bone].parent {
            Some(parent) => self.world[parent],
            None => self.project.placement(self.rig),
        };
        Ok((self.pose[bone], self.world[bone], above))
    }

    fn move_bone(&mut self, by: [f32; 3]) -> Result<(), String> {
        let (_, world, above) = self.before_drag()?;
        let there = plus(&world.position, &by, 1.0);
        let back = above.inverse().ok_or("What this bone hangs from is flat")?;
        let position = back.apply_to_point(&there);
        self.place(Channel::Position, position.to_vec(), self.together)
    }

    fn turn_bone(&mut self, axis: [f32; 3], angle: f32) -> Result<(), String> {
        let (local, _, above) = self.before_drag()?;
        let back = above.inverse().ok_or("What this bone hangs from is flat")?;
        let axis = unit(&back.apply_to_vector(&axis));
        let angle = angle * above.determinant().signum();
        let turn = quaternion::around(&axis, angle);
        let turned = quaternion::multiply(&turn, &local.orientation);
        self.place(Channel::Rotation, turned.to_vec(), self.together)
    }

    /// Opens what the chosen bone is in.
    fn unfold(&mut self) {
        if let (Some(skeleton), Some(bone)) = (self.project.skeleton(self.rig), self.bone)
            && bone < skeleton.bones.len()
        {
            for above in skeleton.upwards(bone, None).skip(1) {
                self.folded.remove(&above);
            }
        }
    }

    pub fn handle_axes(&self) -> [[f32; 3]; 3] {
        let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        match self.bone.and_then(|bone| self.world.get(bone)) {
            Some(world) if self.own_axes => axes.map(|axis| unit(&world.apply_to_vector(&axis))),
            _ => axes,
        }
    }

    // Looking.

    fn look(&mut self, to: Orbit) {
        if self.motion {
            self.moving = Some((self.orbit, to, self.now));
        } else {
            self.orbit = to;
        }
    }

    fn bounds(&self) -> [[f32; 3]; 2] {
        let mut bounds = [[f32::MAX; 3], [f32::MIN; 3]];
        // Helpers often are far away from the mesh.
        let bones = self.ends.iter().filter(|_| self.picture.mesh.is_empty());
        let places = self.picture.mesh.iter().map(|vertex| &vertex.place);
        for place in places.chain(bones.flatten()) {
            for i in 0..3 {
                bounds[0][i] = bounds[0][i].min(place[i]);
                bounds[1][i] = bounds[1][i].max(place[i]);
            }
        }
        if bounds[0][0] > bounds[1][0] {
            [[-1.0; 3], [1.0; 3]]
        } else {
            bounds
        }
    }

    fn look_at_rig(&mut self) {
        let axes = self.project.documents[self.rig.document].axes();
        self.orbit.set_axes(axes);
        self.find_pose();
        self.refresh();
        let [least, most] = self.bounds();
        self.orbit = self.orbit.around(least, most);
        self.moving = None;
    }

    /// Shows the chosen bone, or everything if there is none.
    fn frame(&mut self) {
        let to = match self.bone.and_then(|bone| self.ends.get(bone)) {
            Some([start, end]) => {
                let [least, most] = self.bounds();
                let whole = length(&minus(&most, &least));
                let reach = length(&minus(end, start)).max(whole * 0.08);
                let to = self
                    .orbit
                    .around(start.map(|v| v - reach), start.map(|v| v + reach));
                // A second time, or without anything to come closer to, shows all.
                match length(&minus(&to.target, &self.orbit.target)) < whole * 1e-3 {
                    true => self.orbit.around(least, most),
                    false => to,
                }
            }
            None => {
                let [least, most] = self.bounds();
                self.orbit.around(least, most)
            }
        };
        self.look(to);
    }

    // Time.

    pub fn duration(&self) -> f32 {
        let animation = self.clip.and_then(|clip| self.project.animation(clip));
        animation.map_or(0.0, |animation| animation.duration)
    }

    pub fn step(&self) -> f32 {
        let animation = self.clip.and_then(|clip| self.project.animation(clip));
        animation.map_or(1.0 / 30.0, |animation| keys::step(animation))
    }

    fn show_all_times(&mut self) {
        self.range = [0.0, self.duration().max(self.step())];
    }

    fn edited(&self) -> Result<(Clip, usize), String> {
        let clip = self.clip.ok_or("Choose or add an animation first")?;
        Ok((clip, self.bone.ok_or("Choose a bone first")?))
    }

    fn drag_keys(&mut self, by: f32, value: Option<(usize, f32)>) -> Result<(), String> {
        let (clip, bone) = self.edited()?;
        self.playing = None;
        self.project.restart(self.together);
        let duration = self.duration();
        let mut parts: Vec<_> = self.dragged.iter().map(|key| key.channel).collect();
        parts.dedup();
        // All of them stop where the first one reaches an end.
        let times = self.dragged.iter().map(|key| key.time);
        let (first, last) = times.fold((f32::MAX, f32::MIN), |(a, b), t| (a.min(t), b.max(t)));
        let by = by.clamp(-first, (duration - last).max(-first));
        for channel in Channel::ALL.into_iter().filter(|own| parts.contains(own)) {
            let own = self.dragged.iter().filter(|key| key.channel == channel);
            let times: Vec<_> = own.map(|key| key.time).collect();
            let change = |keys: &mut keys::Keys, close: f32| {
                let places: Vec<_> = times.iter().filter_map(|&t| keys.at(t, close)).collect();
                if let Some((axis, by)) = value {
                    for &i in &places {
                        let now = timeline::shown(channel, &keys.values[i])[axis];
                        timeline::change(channel, &mut keys.values[i], axis, now + by);
                    }
                }
                keys.shift(&places, by, duration, close);
            };
            let together = Some(self.together);
            self.project
                .edit_keys(self.rig, clip, bone, channel, together, change)?;
        }
        self.chosen = self
            .dragged
            .iter()
            .map(|key| Key {
                time: (key.time + by).clamp(0.0, duration),
                ..*key
            })
            .collect();
        Ok(())
    }

    /// Keeps how the bone is right now.
    fn set_key(&mut self) -> Result<(), String> {
        let (clip, bone) = self.edited()?;
        self.together += 1;
        let now = self.pose[bone];
        let track = self.project.track(self.rig, clip, bone);
        let scales = now.scale_shear != matrix::IDENTITY3
            || track.is_some_and(|track| !track.scale_shear.is_identity());
        for channel in Channel::ALL {
            if channel != Channel::Scale || scales {
                self.place(channel, channel.of(&now), self.together)?;
            }
        }
        self.together += 1;
        Ok(())
    }

    /// Removes the chosen keys, or those of the bone at this time.
    fn remove_keys(&mut self) -> Result<(), String> {
        let (clip, bone) = self.edited()?;
        if self.project.track(self.rig, clip, bone).is_none() {
            return Err("This bone has no keys".to_string());
        }
        let chosen = match self.chosen.is_empty() {
            true => Channel::ALL
                .map(|channel| Key {
                    channel,
                    time: self.time,
                })
                .to_vec(),
            false => std::mem::take(&mut self.chosen),
        };
        let animation = self.project.animation(clip).ok_or("No animation is open")?;
        let track = self
            .project
            .track(self.rig, clip, bone)
            .ok_or("This bone has no keys")?;
        let close = keys::step(animation) * 0.5;
        let there = |key: &&Key| {
            let times = keys::times(key.channel.curve(track), animation);
            times.iter().any(|time| (time - key.time).abs() < close)
        };
        let chosen: Vec<_> = chosen.iter().filter(there).copied().collect();
        if chosen.is_empty() {
            return Err("There is no key at this time".to_string());
        }
        self.together += 1;
        for channel in Channel::ALL {
            let own = chosen.iter().filter(|key| key.channel == channel);
            let times: Vec<_> = own.map(|key| key.time).collect();
            if times.is_empty() {
                continue;
            }
            let remove = |keys: &mut keys::Keys, close: f32| {
                for time in times {
                    if let Some(i) = keys.at(time, close) {
                        keys.remove(i);
                    }
                }
            };
            let together = Some(self.together);
            self.project
                .edit_keys(self.rig, clip, bone, channel, together, remove)?;
        }
        self.together += 1;
        Ok(())
    }

    // What follows from the rest.

    /// Forgets what isn't there any more.
    fn settle(&mut self) {
        let bones = self
            .project
            .skeleton(self.rig)
            .map_or(0, |own| own.bones.len());
        self.bone = self.bone.filter(|&bone| bone < bones);
        self.clip = self
            .clip
            .filter(|&clip| self.project.animation(clip).is_some())
            .or_else(|| self.project.clips().first().copied());
        self.time = self.time.clamp(0.0, self.duration());
    }

    fn find_pose(&mut self) {
        let clip = self.clip.filter(|_| self.tab == Tab::Animate);
        // While it stands still, the last frame shows what is at the end and not what comes after it.
        let loops = self.loops && self.playing.is_some();
        self.pose = self
            .project
            .pose(self.rig, clip.map(|clip| (clip, self.time, loops)));
        self.world = self.pose.clone();
        let Some(skeleton) = self.project.skeleton(self.rig) else {
            return;
        };
        let placement = self.project.placement(self.rig);
        for (bone, world) in skeleton.bones.iter().zip(&mut self.world) {
            if bone.parent.is_none() {
                *world = placement.multiply(world);
            }
        }
        chain_up(&mut self.world, |i| skeleton.bones[i].parent);
    }

    /// Makes everything that is drawn anew.
    pub fn refresh(&mut self) {
        self.find_pose();
        let Some(skeleton) = self.project.skeleton(self.rig).cloned() else {
            return;
        };
        let scene = self.project.documents[self.rig.document].scene().clone();
        let same = self
            .shape_of
            .as_ref()
            .is_some_and(|(own, bones)| Arc::ptr_eq(own, &scene) && Arc::ptr_eq(bones, &skeleton));
        if !same {
            self.shape = Shape::of(&self.project, self.rig);
            self.shape_of = Some((scene, skeleton.clone()));
        }
        self.ends = ends(&skeleton, &self.world);
        self.all_times = self.find_all_times();
        self.texts = self.find_texts();

        let colors = self.colors();
        let clay = if colors.light { 0xb9babf } else { 0x9a9ca4 };
        let clay = bytes(
            iced::Color::from_rgb8((clay >> 16) as u8, (clay >> 8) as u8, clay as u8),
            1.0,
        );
        let world: Vec<Matrix4> = self.world.iter().map(Transform::matrix4).collect();
        let shows = self.shown[Part::Mesh as usize];
        let from = Some((world, colors.light, shows));
        if self.skinned != from || !same {
            let world = from.as_ref().map_or(&[][..], |(world, ..)| world);
            (self.picture.mesh, self.picture.indices) = match shows {
                true => (
                    Arc::new(self.shape.posed(&skeleton, world, clay)),
                    self.shape.indices.clone(),
                ),
                false => Default::default(),
            };
            self.pictures += 1;
            self.picture.version = self.pictures;
            self.skinned = from;
        }
        let bones = match self.shown[Part::Bones as usize] {
            true => draw_bones(&skeleton, &self.world, &self.ends, self.bone, &colors),
            false => Vec::new(),
        };
        self.picture.bones = Arc::new(bones);
        let lines = match self.shown[Part::Grid as usize] {
            true => grid(&self.orbit, &colors),
            false => Vec::new(),
        };
        self.picture.lines = Arc::new(lines);
        let [r, g, b, _] = colors.panel.into_rgba8();
        self.picture.ground = [r, g, b];
        self.picture.radius = crate::look::ROUND - 1.0;
    }

    pub fn picture(&self, size: [f32; 2]) -> Picture {
        let view = self.orbit.view(size);
        let light = plus(&plus(&view.back(), &view.up(), 0.7), &view.right(), 0.35);
        let camera = matrix::multiply4(&view.view, &view.projection);
        let lines = self.picture.lines.as_chunks::<2>().0.iter();
        let lines = lines.filter_map(|line| cut(line, &camera)).flatten();
        Picture {
            camera,
            light: unit(&light),
            lines: Arc::new(lines.collect()),
            ..self.picture.clone()
        }
    }

    pub fn triangles(&self) -> usize {
        self.shape.triangles()
    }

    fn find_all_times(&self) -> Vec<f32> {
        if self.tab != Tab::Animate {
            return Vec::new();
        }
        let Some((clip, group)) = self
            .clip
            .and_then(|clip| Some((clip, self.project.group(self.rig, clip)?)))
        else {
            return Vec::new();
        };
        let Some(animation) = self.project.animation(clip) else {
            return Vec::new();
        };
        let step = keys::step(animation);
        let tracks = animation.groups[group].tracks.iter();
        let curves = tracks.flat_map(|track| Channel::ALL.map(|channel| channel.curve(track)));
        let frames = curves.flat_map(|curve| keys::times(curve, animation));
        let mut frames: Vec<_> = frames.map(|time| (time / step).round() as i64).collect();
        frames.sort_unstable();
        frames.dedup();
        frames.iter().map(|&frame| frame as f32 * step).collect()
    }

    fn find_texts(&self) -> Vec<(f32, String)> {
        let clip = self.clip.filter(|_| self.tab == Tab::Animate);
        let animation = clip.and_then(|clip| self.project.animation(clip));
        let group = clip.and_then(|clip| self.project.group(self.rig, clip));
        let (Some(animation), Some(group)) = (animation, group) else {
            return Vec::new();
        };
        let tracks = &animation.groups[group].texts;
        tracks
            .iter()
            .flat_map(|track| track.entries.clone())
            .collect()
    }

    pub fn view(&self) -> iced::Element<'_, Message> {
        view::view(self)
    }
}

fn choose(message: fn(Vec<PathBuf>) -> Message) -> Task<Message> {
    let dialog = rfd::AsyncFileDialog::new().add_filter("Granny 3D", &["gr2"]);
    Task::perform(dialog.pick_files(), move |files| {
        let files = files.unwrap_or_default();
        message(files.iter().map(|file| file.path().to_path_buf()).collect())
    })
}

/// Where each bone starts, and where its first child does. The last ones go on a bit the way they came.
fn ends(skeleton: &Skeleton, world: &[Transform]) -> Vec<[[f32; 3]; 2]> {
    let mut ends: Vec<_> = world.iter().map(|own| [own.position; 2]).collect();
    let mut far = vec![0.0; ends.len()];
    for (i, bone) in skeleton.bones.iter().enumerate() {
        if let Some(parent) = bone.parent {
            let away = length(&minus(&world[i].position, &world[parent].position));
            if away > far[parent] {
                (far[parent], ends[parent][1]) = (away, world[i].position);
            }
        }
    }
    for (i, bone) in skeleton.bones.iter().enumerate() {
        if far[i] == 0.0 {
            let own = world[i].position;
            let out = match bone.parent {
                Some(parent) => minus(&own, &world[parent].position),
                None => world[i].apply_to_vector(&[0.0, 2.0, 0.0]),
            };
            ends[i][1] = plus(&own, &out, 0.35);
        }
    }
    ends
}

fn draw_bones(
    skeleton: &Skeleton,
    world: &[Transform],
    ends: &[[[f32; 3]; 2]],
    chosen: Option<usize>,
    colors: &Colors,
) -> Vec<Vertex> {
    let mut out = Vec::new();
    let mut lengths: Vec<_> = ends.iter().map(|[a, b]| length(&minus(b, a))).collect();
    lengths.retain(|&length| length > 0.0);
    lengths.sort_by(f32::total_cmp);
    let usual = lengths.get(lengths.len() / 2).copied().unwrap_or(1.0);
    let plain = if colors.light {
        colors.stroke
    } else {
        colors.muted
    };
    let mut link = |bone: usize, to: [f32; 3]| {
        let from = world[bone].position;
        let way = minus(&to, &from);
        let whole = length(&way);
        if whole < usual * 1e-3 {
            return;
        }
        let color = bytes(
            if chosen == Some(bone) {
                colors.accent
            } else {
                plain
            },
            1.0,
        );
        let wide = (whole * 0.1).min(usual * 0.3);
        let along = unit(&way);
        let other = if along[1].abs() < 0.9 {
            [0.0, 1.0, 0.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        let x = unit(&cross(&along, &other));
        let y = cross(&along, &x);
        let middle = plus(&from, &way, (wide / whole).min(0.3));
        let ring = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)]
            .map(|(a, b)| plus(&plus(&middle, &x, a * wide), &y, b * wide));
        for i in 0..4 {
            let (a, b) = (ring[i], ring[(i + 1) % 4]);
            for corners in [[from, b, a], [to, a, b]] {
                let normal = cross(
                    &minus(&corners[1], &corners[0]),
                    &minus(&corners[2], &corners[0]),
                );
                // Outwards, whichever way around the corners are.
                let outwards = shape::dot(&normal, &minus(&a, &plus(&from, &way, 0.5))) >= 0.0;
                let normal = if outwards { normal } else { normal.map(|v| -v) };
                out.extend(corners.map(|place| Vertex {
                    place,
                    normal: unit(&normal),
                    color,
                }));
            }
        }
    };
    let mut has_child = vec![false; world.len()];
    for (i, bone) in skeleton.bones.iter().enumerate() {
        if let Some(parent) = bone.parent {
            has_child[parent] = true;
            link(parent, world[i].position);
        }
    }
    for i in (0..world.len()).filter(|&i| !has_child[i]) {
        link(i, ends[i][1]);
    }
    out
}

/// The part of a line that is in the picture. Not every driver copes with what is behind the camera.
fn cut([a, b]: &[Vertex; 2], camera: &Matrix4) -> Option<[Vertex; 2]> {
    let inside = |vertex: &Vertex| {
        let [x, y, z] = vertex.place;
        let [x, y, z, w] = [0, 1, 2, 3]
            .map(|i| x * camera[i] + y * camera[4 + i] + z * camera[8 + i] + camera[12 + i]);
        [w + x, w - x, w + y, w - y, z, w - z]
    };
    let (mut first, mut last) = (0f32, 1f32);
    for (from, to) in inside(a).into_iter().zip(inside(b)) {
        if from < 0.0 && to < 0.0 {
            return None;
        } else if from < 0.0 {
            first = first.max(from / (from - to));
        } else if to < 0.0 {
            last = last.min(from / (from - to));
        }
    }
    let at = |t: f32| Vertex {
        place: plus(&a.place, &minus(&b.place, &a.place), t),
        color: std::array::from_fn(|i| {
            let [from, to] = [a, b].map(|own| f32::from(own.color[i]));
            (from + (to - from) * t) as u8
        }),
        ..*a
    };
    (first < last).then(|| [at(first), at(last)])
}

/// Lines on the ground, as far apart as it looks right from here.
fn grid(orbit: &Orbit, colors: &Colors) -> Vec<Vertex> {
    let [x, _, z] = orbit.axes;
    let gap = 10f32.powf((orbit.distance * 0.25).log10().floor());
    let count = 20i32;
    let reach = gap * count as f32;
    let snapped =
        |axis: &[f32; 3]| (shape::dot(&orbit.target, axis) / gap / 10.0).round() * gap * 10.0;
    let middle = [snapped(&x), snapped(&z)];
    let mut lines = Vec::new();
    let names = |axis: &[f32; 3]| {
        (0..3)
            .max_by(|&a, &b| axis[a].abs().total_cmp(&axis[b].abs()))
            .unwrap_or(0)
    };
    for (own, other, [along, across]) in [(x, z, [0, 1]), (z, x, [1, 0])] {
        for i in -count..=count {
            let at = middle[across] + i as f32 * gap;
            let base = plus(&[0.0; 3], &other, at);
            let on_axis = at.abs() < gap * 0.5;
            let tenth = ((at / gap).round() as i64) % 10 == 0;
            let (color, strength) = match (on_axis, tenth) {
                (true, _) => (colors.axes[names(&own)], 0.75),
                (false, true) => (colors.edge, 1.0),
                (false, false) => (colors.line, 0.9),
            };
            let away = i.abs() as f32 / count as f32;
            let ends = [-1.0, 0.0, 0.0, 1.0].map(|side: f32| {
                let strength = if side == 0.0 {
                    strength * (1.0 - away)
                } else {
                    0.0
                };
                Vertex {
                    place: plus(&base, &own, middle[along] + side * reach),
                    normal: [0.0; 3],
                    color: bytes(color, strength),
                }
            });
            lines.extend(ends);
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_end_at_the_edge_of_the_picture() {
        let app = App::default();
        let size = [800.0, 600.0];
        let whole = app.picture.lines.len();
        let picture = app.picture(size);
        assert!(!picture.lines.is_empty() && picture.lines.len() < whole);
        let view = app.orbit.view(size);
        for vertex in picture.lines.iter() {
            let [x, y, _] = view.to_window(size, vertex.place);
            assert!(
                (-1.0..=801.0).contains(&x) && (-1.0..=601.0).contains(&y),
                "{x} {y}"
            );
        }
    }
}
