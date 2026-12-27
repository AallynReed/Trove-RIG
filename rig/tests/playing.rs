//! Plays state graphs next to the original. `GSTATE_DLL` names a library built from the SDK's own source, with functions
//! that give what this asks for.
#![cfg(windows)]

mod common;

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs, mem};

use common::bench::{Address, Check, TheirPose};
use common::original::{Loaded, Original, call};
use trove_rig::graph::play::{Actor, Cast, Character, Random};
use trove_rig::graph::{EdgeKind, Graph, NodeId, NodeKind, TransitionKind};
use trove_rig::matrix::{IDENTITY4, Matrix4};
use trove_rig::mesh::Mesh;
use trove_rig::{File, Limits, Scene, Transform, Tree};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryA(name: *const c_char) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *const c_void;
}

struct Machines(*mut c_void);

macro_rules! ask {
    ($dll:expr, $name:expr, ($($value:expr => $kind:ty),*) -> $back:ty) => {{
        let function: unsafe extern "system" fn($($kind),*) -> $back =
            unsafe { mem::transmute($dll.address($name)) };
        unsafe { function($($value),*) }
    }};
}

impl Machines {
    fn load() -> Self {
        let path = env::var("GSTATE_DLL").expect("GSTATE_DLL is not set");
        let path = CString::new(path).unwrap();
        let module = unsafe { LoadLibraryA(path.as_ptr()) };
        assert!(!module.is_null(), "{path:?} can't be loaded");
        Self(module)
    }

    fn address(&self, name: &str) -> *const c_void {
        let name = CString::new(name).unwrap();
        let address = unsafe { GetProcAddress(self.0, name.as_ptr()) };
        assert!(!address.is_null(), "no function {name:?}");
        address
    }
}

/// A file with models or animations, for us and for them.
struct Source<'a> {
    scene: Scene,
    info: Address,
    _loaded: Loaded<'a>,
}

struct Library<'a> {
    original: &'a Original,
    machines: &'a Machines,
    paths: HashMap<String, PathBuf>,
    open: HashMap<String, Option<Source<'a>>>,
}

fn base(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.trim_end_matches(';').to_ascii_lowercase()
}

impl<'a> Library<'a> {
    /// A model with its skeleton, the meshes with it, the file for the original and the place in it.
    fn actor(&mut self, path: &str, index: i32) -> Option<(Actor, Vec<Arc<Mesh>>, Address, usize)> {
        let Source { scene, info, .. } = self.get(path)?;
        let index = (index.max(0) as usize).min(scene.models.len().checked_sub(1)?);
        let model = &scene.models[index];
        let actor = Actor {
            name: model.name.clone(),
            skeleton: Arc::new(scene.skeletons[model.skeleton?].clone()),
        };
        let meshes = scene.meshes.iter().map(|own| Arc::new(own.clone()));
        Some((actor, meshes.collect(), *info, index))
    }

    fn get(&mut self, path: &str) -> Option<&Source<'a>> {
        let name = base(path);
        if !self.open.contains_key(&name) {
            let source = self.paths.get(&name).map(|path| {
                let data = fs::read(path).unwrap();
                let file = File::read(&data, Limits::default()).unwrap();
                let tree = Tree::with_budget(&file, usize::MAX);
                let loaded = self.original.read(&data).unwrap();
                Source {
                    scene: Scene::read(&tree.root().unwrap()).unwrap(),
                    info: ask!(self.machines, "gs_file_info", (loaded.file() => Address) -> Address),
                    _loaded: loaded,
                }
            });
            self.open.insert(name.clone(), source);
        }
        self.open[&name].as_ref()
    }
}

extern "system" fn find(_: Address, name: *const c_char, library: *mut c_void) -> Address {
    let name = unsafe { CStr::from_ptr(name) }.to_string_lossy();
    let library = unsafe { &mut *library.cast::<Library>() };
    let source = library.get(&name);
    source.map_or(std::ptr::null(), |source| source.info)
}

fn is_new(kind: &NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::BlendSelection(_) | NodeKind::EventSelection(_)
    )
}

/// All nodes with their numbers on the way down from the first.
fn nodes(graph: &Graph) -> Vec<(NodeId, Vec<i32>)> {
    let mut found = vec![(graph.root.unwrap(), Vec::new())];
    let mut next = 0;
    while next < found.len() {
        let (id, path) = found[next].clone();
        for (i, child) in graph.children(id).iter().enumerate() {
            let path = path.iter().copied().chain([i as i32]).collect();
            found.push((child.unwrap(), path));
        }
        next += 1;
    }
    found
}

#[repr(C, packed(4))]
#[derive(Clone, Copy)]
struct TheirEvent {
    time: f32,
    name: *const c_char,
    text: *const c_char,
    weight: f32,
}

#[test]
#[ignore = "needs GRANNY_DLL and GSTATE_DLL"]
fn random_numbers() {
    let _original = Original::load();
    let machines = Machines::load();
    ask!(machines, "gs_plain", () -> ());
    let mut random = Random::default();
    for i in 0..1_000_000 {
        let theirs = ask!(machines, "gs_unit", () -> f32);
        assert_eq!(random.unit().to_bits(), theirs.to_bits(), "number {i}");
    }
}

#[test]
#[ignore = "needs GRANNY_DLL, GSTATE_DLL and GRANNY_FILES"]
fn graphs_play() {
    let original = Original::load();
    original.mend_last_knots();
    let machines = Machines::load();
    let known = common::files_with("gr2").into_iter();
    let paths = known.map(|path| (base(&path.to_string_lossy()), path));
    let mut library = Library {
        original: &original,
        machines: &machines,
        paths: paths.collect(),
        open: HashMap::new(),
    };
    let mut others: Vec<String> = library.paths.keys().cloned().collect();
    others.sort();
    let step = others.len() / 12 + 1;
    let has_model = |path: &String| library.actor(path, 0).is_some();
    let others: Vec<_> = others.into_iter().step_by(step).filter(has_model).collect();
    let only = env::var("ONLY").ok();
    let steps = env::var("STEPS").map_or(200, |steps| steps.parse().unwrap());
    let mut check = Check::default();
    let (mut played, mut newer, mut without) = (0, 0, 0);
    let mut kinds: HashMap<String, usize> = HashMap::new();
    for path in common::files_with("gsf") {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if only.as_ref().is_some_and(|only| !name.contains(only)) {
            continue;
        }
        let read = |data: &[u8]| File::read(data, Limits::default()).unwrap();
        let data = fs::read(&path).unwrap();
        let file = read(&data);
        let graph = Graph::read(&Tree::with_budget(&file, usize::MAX)).unwrap();
        if graph.nodes.values().any(|node| is_new(&node.kind)) {
            newer += 1;
            continue;
        }
        let written = graph.to_file().unwrap().write().unwrap();
        library.open.clear();
        // The original has its own cosine, which has another last bit for a few angles.
        check.rough = graph.nodes.values().any(|node| {
            matches!(
                node.kind,
                NodeKind::PositionIk(_) | NodeKind::TwoBoneIk(_) | NodeKind::AimAtIk(_)
            )
        });
        for (set, own) in graph.sets.iter().enumerate() {
            let model = graph.model.0.iter().chain(&graph.source_model.0);
            let sources = own.sources.iter().filter_map(|source| source.path.as_ref());
            let bare = name.replace(".gsf", ".skeleton.gr2");
            let candidates: Vec<_> = model.chain(sources).cloned().chain([bare]).collect();
            let found = candidates.iter().find(|path| {
                let source = library.get(path);
                source.is_some_and(|source| !source.scene.models.is_empty())
            });
            let Some(model) = found else {
                without += 1;
                continue;
            };
            let animations = own.sources.iter().map(|source| {
                let source = library.get(source.path.as_ref()?)?;
                let all = source.scene.animations.iter();
                Some(all.map(|own| Arc::new(own.clone())).collect())
            });
            let animations = animations.collect();
            let Some((actor, meshes, info, index)) = library.actor(model, graph.model.1) else {
                without += 1;
                continue;
            };
            let other = &others[played % others.len()];
            let (other, _, other_info, other_index) = library.actor(other, 0).unwrap();
            let own = Arc::new(Cast {
                actor: actor.clone(),
                source: None,
                meshes,
                set,
                animations,
            });
            let retargeted = Arc::new(Cast {
                actor: other,
                source: Some(actor),
                ..(*own).clone()
            });
            for (again, data) in [&data, &written].into_iter().enumerate() {
                let loaded = original.read(data).unwrap();
                let character = ask!(machines, "gs_info", (loaded.file() => Address) -> Address);
                assert!(!character.is_null(), "{name}");
                let find: extern "system" fn(Address, *const c_char, *mut c_void) -> Address = find;
                ask!(machines, "gs_bind", (character => Address, find => _, (&raw mut library).cast() => *mut c_void) -> bool);
                let model = |info: Address, index: usize| ask!(machines, "gs_model", (info => Address, index as i32 => i32) -> Address);
                let from = model(info, index);
                let runs = [
                    (1, &own, from),
                    (77, &own, from),
                    (5, &retargeted, model(other_info, other_index)),
                ];
                for (seed, cast, to) in runs {
                    check.place = format!("{name}, set {set}, copy {again}, seed {seed}");
                    ask!(machines, "gs_seed", (seed => u32) -> ());
                    let theirs = ask!(machines, "gs_full", (
                        character => Address, 0.0 => f32, set as i32 => i32, from => Address, to => Address, info => Address
                    ) -> Address);
                    if theirs.is_null() {
                        check.that("instances", false, || "none".into());
                        continue;
                    }
                    let mut play = Play {
                        original: &original,
                        machines: &machines,
                        theirs,
                        nodes: nodes(&graph),
                        ours: Character::new(
                            Arc::new(graph.clone()),
                            cast.clone(),
                            0.0,
                            Random::new(seed),
                        ),
                        graph: &graph,
                        choose: Box::new(common::random(seed * 31 + 5)),
                    };
                    play.run(&mut check, steps);
                    ask!(machines, "gs_free", (theirs => Address) -> ());
                    played += 1;
                }
            }
            for node in graph.nodes.values() {
                *kinds.entry(node.kind.name().to_owned()).or_default() += 1;
            }
        }
    }
    println!("{played} played, {newer} files are newer than the SDK, {without} sets have no model");
    let mut kinds: Vec<_> = kinds.into_iter().collect();
    kinds.sort();
    println!("{kinds:?}");
    check.finish();
}

/// Somewhere near a model, turned some way.
fn some_place(random: &mut impl FnMut() -> f32) -> Matrix4 {
    let mut place = Transform::IDENTITY;
    place.position = [(); 3].map(|()| (random() - 0.5) * 100.0);
    let turn = [(); 4].map(|()| random() - 0.5);
    let size = turn.iter().map(|v| v * v).sum::<f32>().sqrt();
    place.orientation = turn.map(|v| v / size);
    place.parts = 3;
    place.matrix4()
}

struct Play<'a> {
    original: &'a Original,
    machines: &'a Machines,
    theirs: Address,
    nodes: Vec<(NodeId, Vec<i32>)>,
    ours: Character,
    graph: &'a Graph,
    choose: Box<dyn FnMut() -> f32>,
}

impl Play<'_> {
    fn node(&self, path: &[i32]) -> Address {
        ask!(self.machines, "gs_node", (self.theirs => Address, path.as_ptr() => *const i32, path.len() as i32 => i32) -> Address)
    }

    fn pick(&mut self, count: usize) -> usize {
        ((self.choose)() * count as f32) as usize
    }

    fn run(&mut self, check: &mut Check, steps: usize) {
        let place = check.place.clone();
        let bones = self.ours.cast().actor.skeleton.bones.len();
        let cache = ask!(self.original, "GrannyNewPoseCache", () -> Address);
        let root = self.graph.root.unwrap();
        let paces = [1.0 / 60.0, 1.0 / 30.0, 0.1, 0.37];
        let mut targets: Vec<(CString, Matrix4)> = Vec::new();
        for node in self.graph.nodes.values() {
            let name = match &node.kind {
                NodeKind::AimAtIk(own) => &own.joint,
                NodeKind::OrientMatch(own) => &own.target_bone,
                NodeKind::PositionIk(own) => &own.joint,
                _ => &None,
            };
            let name = CString::new(name.as_deref().unwrap_or_default()).unwrap();
            if !name.is_empty() && targets.iter().all(|(known, _)| *known != name) {
                targets.push((name, IDENTITY4));
            }
        }
        for i in 0..steps {
            let bad = |check: &Check| check.counts.values().map(|counts| counts[1]).sum::<usize>();
            let before = bad(check);
            check.place = format!("{place}, step {i}");
            if i > 0 && self.pick(4) == 0 {
                self.act(check);
            }
            let step = paces[self.pick(paces.len())];
            ask!(self.machines, "gs_clear", (self.theirs => Address) -> ());
            for (name, matrix) in &mut targets {
                if i == 0 || (self.choose)() < 0.3 {
                    *matrix = some_place(&mut self.choose);
                }
                let text = name.to_str().unwrap();
                self.ours.put_matrix(text, *matrix);
                let good = ask!(self.machines, "gs_put", (self.theirs => Address, name.as_ptr() => *const c_char, matrix.as_ptr() => *const f32) -> bool);
                assert!(good, "no room for a matrix");
            }
            self.ours.advance(step);
            ask!(self.machines, "gs_advance", (self.theirs => Address, step => f32) -> ());
            let at = self.ours.time();
            if !self.states(check) {
                break;
            }
            let dynamic = self.is_dynamic();
            let mixes = self
                .nodes
                .iter()
                .any(|(id, _)| self.ours.transition(*id).is_some());
            let outputs = &self.graph.nodes[&root].common.outputs;
            let node = self.node(&[]);
            for (output, edge) in outputs.iter().enumerate() {
                let o = output as i32;
                match edge.kind {
                    EdgeKind::Number => {
                        let theirs = ask!(self.machines, "gs_number", (node => Address, o => i32, at => f32) -> f32);
                        let ours = self.ours.number(output).unwrap();
                        check.floats("numbers", &[ours], &[theirs]);
                    }
                    EdgeKind::Events => {
                        let empty = TheirEvent {
                            time: 0.0,
                            name: std::ptr::null(),
                            text: std::ptr::null(),
                            weight: 0.0,
                        };
                        let mut room = [empty; 64];
                        let count = ask!(self.machines, "gs_events", (
                            node => Address, o => i32, at => f32, step => f32, room.as_mut_ptr() => *mut TheirEvent, 64 => i32
                        ) -> i32);
                        let theirs = usize::try_from(count).ok().map(|count| {
                            let text = |own: &TheirEvent| {
                                let text = own.text;
                                unsafe { CStr::from_ptr(text) }
                                    .to_string_lossy()
                                    .into_owned()
                            };
                            let own = room[..count].iter();
                            own.map(|own| (own.time, text(own), own.weight))
                                .collect::<Vec<_>>()
                        });
                        let ours = self.ours.events(output).map(|events| {
                            let own = events.into_iter();
                            own.map(|own| (own.time, own.text, own.weight))
                                .collect::<Vec<_>>()
                        });
                        // Ours weighs the events of both sides while something takes over or blends.
                        // With more than 8, the original's sort mixes up those at the same time.
                        let whens = |own: &Option<Vec<(f32, String, f32)>>| {
                            let own = own.as_ref()?.iter();
                            let mut all: Vec<_> =
                                own.map(|own| (own.0.to_bits(), own.1.clone())).collect();
                            if all.len() > 8 {
                                all.sort();
                            }
                            Some(all)
                        };
                        let many = ours.as_ref().is_some_and(|own| own.len() > 8);
                        let same =
                            ours == theirs || (mixes || many) && whens(&ours) == whens(&theirs);
                        check.that("events", same, || format!("{ours:?} and not {theirs:?}"));
                    }
                    EdgeKind::Morph => {
                        let mut room = [0.0f32; 256];
                        let count = ask!(self.machines, "gs_morphs", (
                            node => Address, o => i32, at => f32, room.as_mut_ptr() => *mut f32, 256 => i32
                        ) -> i32);
                        let ours = self.ours.morphs(output);
                        let theirs = usize::try_from(count)
                            .ok()
                            .map(|count| room[..count].to_vec());
                        check.that("morphs", ours == theirs, || {
                            format!("{ours:?} and not {theirs:?}")
                        });
                    }
                    _ => {}
                }
            }
            let error = if self.pick(4) == 0 {
                (self.choose)()
            } else {
                0.0
            };
            let sample = || ask!(self.machines, "gs_pose", (self.theirs => Address, error => f32, cache => Address) -> Address);
            let release = |pose: Address| call!(self.original, "GrannyReleaseCachePose", (cache => Address, pose => Address) -> ());
            let ours = self.ours.pose(error);
            let theirs = sample();
            let same = ours.is_some() != theirs.is_null();
            check.that("whether there is a pose", same, || {
                format!("{}", ours.is_some())
            });
            if let Some(ours) = ours.filter(|_| same) {
                assert_eq!(ours.len(), bones);
                let what = match (dynamic, error == 0.0) {
                    (true, _) => "poses that take over",
                    (_, true) => "poses",
                    _ => "rough poses",
                };
                let pose = mem::ManuallyDrop::new(TheirPose(self.original, theirs));
                check.pose(what, &ours, &pose);
            }
            if !theirs.is_null() {
                release(theirs);
            }
            let mut moved = IDENTITY4;
            let good = ask!(self.machines, "gs_move", (self.theirs => Address, IDENTITY4.as_ptr() => *const f32, moved.as_mut_ptr() => *mut f32) -> bool);
            let ours = self.ours.move_model(&IDENTITY4);
            // The original has turns and ways mixed up in these.
            if !dynamic {
                check.that("whether it moves", ours.is_some() == good, || {
                    format!("{good}")
                });
                if let (Some(ours), true) = (ours, good) {
                    check.floats("movements", &ours, &moved);
                }
            }
            if bad(check) > before && env::var_os("GO_ON").is_none() {
                break;
            }
        }
        ask!(self.original, "GrannyFreePoseCache", (cache => Address) -> ());
    }

    /// Whether a transition runs that took over from something else.
    fn is_dynamic(&self) -> bool {
        self.nodes.iter().any(|(id, _)| {
            let running = self.ours.transition(*id);
            running.is_some_and(|(id, _)| {
                matches!(self.graph.transitions[&id].kind, TransitionKind::Dynamic(_))
            })
        })
    }

    /// Whether all state machines are in the same state.
    fn states(&mut self, check: &mut Check) -> bool {
        let mut good = true;
        for (id, path) in &self.nodes {
            if !matches!(self.graph.nodes[id].kind, NodeKind::StateMachine(_)) {
                continue;
            }
            let mut theirs = [0i32; 3];
            ask!(self.machines, "gs_active", (self.node(path) => Address, theirs.as_mut_ptr() => *mut i32) -> ());
            let children = self.graph.children(*id);
            let place = |state: &NodeId| {
                let place = children.iter().position(|&child| child == Some(*state));
                place.map_or(-1, |place| place as i32)
            };
            let own: Vec<_> = self.ours.active(*id).iter().map(place).collect();
            let kind = match self.ours.transition(*id) {
                Some(_) => 2,
                None => i32::from(!own.is_empty()),
            };
            let at = |i| own.get(i).copied().unwrap_or(-1);
            let ours = [kind, at(0), at(1)];
            let name = &self.graph.nodes[id].common.name;
            check.that("states", ours == theirs, || {
                format!("{name:?}: {ours:?} and not {theirs:?}")
            });
            good &= ours == theirs;
        }
        good
    }

    /// Changes something from outside.
    fn act(&mut self, check: &mut Check) {
        let place = self.pick(self.nodes.len());
        let (id, path) = self.nodes[place].clone();
        let theirs = self.node(&path);
        let (at, step) = (self.ours.time(), self.ours.step());
        let graph = self.graph;
        match &graph.nodes[&id].kind {
            NodeKind::Parameters(own) if !own.list.is_empty() => {
                let output = self.pick(own.list.len());
                let own = &own.list[output];
                let value = own.low + (own.high - own.low) * (self.choose)();
                let now = self.pick(2) == 0;
                let name = if now { "gs_set" } else { "gs_ask" };
                ask!(self.machines, name, (theirs => Address, output as i32 => i32, value => f32) -> ());
                match now {
                    true => self.ours.set(id, output, value),
                    false => self.ours.request(id, output, value),
                }
            }
            NodeKind::EventSource(own) if !own.events.is_empty() => {
                let event = own.events[self.pick(own.events.len())].clone().unwrap();
                let text = CString::new(event.clone()).unwrap();
                let there = ask!(self.machines, "gs_poke", (theirs => Address, text.as_ptr() => *const c_char) -> bool);
                let ours = self.ours.trigger(id, &event);
                check.that("triggers", ours == there, || format!("{event}: {there}"));
            }
            NodeKind::StateMachine(_) => {
                let children = graph.children(id);
                if children.is_empty() {
                    return;
                }
                let state = self.pick(children.len());
                let child = children[state].unwrap();
                let kind = &graph.nodes[&child].kind;
                if matches!(kind, NodeKind::Parameters(_) | NodeKind::EventSource(_)) {
                    return;
                }
                let path: Vec<_> = path.iter().copied().chain([state as i32]).collect();
                let there = self.node(&path);
                match self.pick(4) {
                    0 => {
                        // The original goes by name.
                        let names = children.iter().flatten().map(|child| {
                            let name = graph.nodes[child].common.name.as_ref();
                            name.map(|name| name.to_ascii_lowercase())
                        });
                        let own = &graph.nodes[&child].common.name;
                        let own = own.as_ref().map(|own| own.to_ascii_lowercase());
                        if names.filter(|name| *name == own).count() != 1 {
                            return;
                        }
                        let theirs = ask!(self.machines, "gs_force", (theirs => Address, at => f32, there => Address) -> bool);
                        let ours = self.ours.force(id, child);
                        check.that("forced changes", ours == theirs, || format!("{theirs}"));
                    }
                    1 => {
                        let transitions = &graph.nodes[&child].common.transitions;
                        let first = transitions.iter().flatten().next();
                        let name = first.and_then(|id| graph.transitions[id].common.name.clone());
                        let Some(name) = name else { return };
                        let text = CString::new(name.clone()).unwrap();
                        let theirs = ask!(self.machines, "gs_begin", (theirs => Address, at => f32, text.as_ptr() => *const c_char) -> bool);
                        let ours = self.ours.start_transition(id, &name);
                        check.that("named transitions", ours == theirs, || format!("{theirs}"));
                    }
                    _ => {
                        let theirs = ask!(self.machines, "gs_go", (theirs => Address, at => f32, step => f32, there => Address) -> bool);
                        let ours = self.ours.go_to(id, child);
                        check.that("requests", ours == theirs, || format!("{theirs}"));
                    }
                }
            }
            _ => {}
        }
    }
}
