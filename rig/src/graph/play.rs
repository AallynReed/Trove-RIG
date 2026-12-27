//! Plays a graph on a character.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use super::*;
use crate::animation::Animation;
use crate::mask::Mask;
use crate::matrix::Matrix4;
use crate::mesh::Mesh;
use crate::mirror::{Axis, Mirror};
use crate::player;
use crate::pose::Pose;
use crate::retarget::Retarget;
use crate::skeleton::{Lod, Skeleton};
use crate::world::WorldPose;

mod clip;
mod events;
mod machine;
mod movement;
mod numbers;
mod poses;
mod random;
mod times;
mod transition;

pub use random::Random;

use clip::{Clip as BoundClip, ClipState};
use events::Queue;
use machine::Machine;
use numbers::Parameter as ParameterState;
use poses::Stored;
use times::{Lock, Shift, Switch};
use transition::{Run, Seen, Takeover};

/// How far nodes can hang from each other, and how many are visited for one answer. More is a graph in circles.
const DEEPEST: usize = 200;
const MOST_VISITS: usize = 1 << 17;

/// How a model moves and turns.
pub type Movement = [[f32; 3]; 2];

/// A node and the number of one of its outputs.
type Link = (NodeId, usize);

#[derive(Clone, Debug)]
pub struct Actor {
    pub name: String,
    pub skeleton: Arc<Skeleton>,
}

/// What a graph is played with.
#[derive(Clone, Debug)]
pub struct Cast {
    /// The model that is drawn.
    pub actor: Actor,
    /// The model the animations were made for, if that is another one.
    pub source: Option<Actor>,
    pub meshes: Vec<Arc<Mesh>>,
    /// Which of the graph's sets to take.
    pub set: usize,
    /// The animations in each of the set's sources. `None` for a file that is missing.
    pub animations: Vec<Option<Vec<Arc<Animation>>>>,
}

impl Cast {
    pub fn source(&self) -> &Actor {
        self.source.as_ref().unwrap_or(&self.actor)
    }
}

/// Something in an animation or from outside that happened.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub time: f32,
    pub text: String,
    /// The node it comes from.
    pub from: NodeId,
    pub weight: f32,
}

/// A graph while it plays. A copy goes on from the same moment.
///
/// Newer files have the members `delta`, `unbounded`, `global` and `disabled`. What they do isn't known, so they are
/// not used here.
#[derive(Clone, Debug)]
pub struct Character {
    graph: Arc<Graph>,
    cast: Arc<Cast>,
    bound: Arc<Bound>,
    state: State,
}

/// What a graph needs from the character, looked up once.
#[derive(Clone, Debug, Default)]
struct Bound {
    clips: HashMap<NodeId, BoundClip>,
    masks: HashMap<NodeId, Mask>,
    mirrors: HashMap<NodeId, Mirror>,
    /// How long the inputs of each blend take. Below 0 if that isn't known.
    durations: HashMap<NodeId, Vec<f32>>,
    parents: BTreeMap<NodeId, NodeId>,
    retarget: Option<Retarget>,
}

#[derive(Clone, Debug, Default)]
struct State {
    time: f32,
    /// Below 0 until time goes on for the first time.
    step: f32,
    random: Random,
    matrices: Vec<(String, Matrix4)>,
    clips: HashMap<NodeId, ClipState>,
    locks: HashMap<NodeId, Lock>,
    switches: HashMap<NodeId, Switch>,
    shifts: HashMap<NodeId, Shift>,
    chosen: HashMap<NodeId, f32>,
    parameters: HashMap<NodeId, Vec<ParameterState>>,
    queues: HashMap<NodeId, Queue>,
    stored: HashMap<NodeId, Stored>,
    /// Where nodes that turn bones get their bones to, if not where the graph says.
    targets: HashMap<NodeId, Matrix4>,
    machines: HashMap<NodeId, Machine>,
    runs: HashMap<TransitionId, Run>,
    takeovers: HashMap<TransitionId, Takeover>,
    seen: HashMap<ConditionId, Seen>,
}

struct Walk<'a> {
    graph: &'a Graph,
    cast: &'a Cast,
    bound: &'a Bound,
    state: &'a mut State,
    depth: usize,
    visits: usize,
}

impl Character {
    /// `time` is where its clock starts.
    pub fn new(graph: Arc<Graph>, cast: Arc<Cast>, time: f32, random: Random) -> Self {
        let state = State {
            time,
            step: -1.0,
            random,
            ..State::default()
        };
        let mut character = Self {
            bound: Arc::new(Bound::new(&graph, &cast)),
            graph,
            cast,
            state,
        };
        character.measure();
        if let Some(root) = character.graph.root {
            character.walk().activate(root, time);
        }
        character
    }

    pub fn graph(&self) -> &Arc<Graph> {
        &self.graph
    }

    /// Goes on with a graph that was changed. What has the same number as before keeps its state.
    pub fn set_graph(&mut self, graph: Arc<Graph>) {
        self.bound = Arc::new(Bound::new(&graph, &self.cast));
        self.graph = graph;
        self.measure();
    }

    pub fn time(&self) -> f32 {
        self.state.time
    }

    /// How far time went on the last time. Below 0 if it didn't yet.
    pub fn step(&self) -> f32 {
        self.state.step
    }

    pub fn cast(&self) -> &Arc<Cast> {
        &self.cast
    }

    pub fn random(&self) -> &Random {
        &self.state.random
    }

    pub fn advance(&mut self, step: f32) {
        self.state.time += step;
        self.state.step = step;
        let time = self.state.time;
        if let Some(root) = self.graph.root {
            self.walk().advance(root, time, step);
        }
    }

    /// `None` before time went on for the first time, and if nothing in the graph gives a pose. `error` is how far off
    /// things may be, for something small or far away.
    pub fn pose(&mut self, error: f32) -> Option<Pose> {
        let (root, time) = (self.graph.root?, self.moved()?);
        let (pose, _) = self.walk().pose(root, 0, time, error)?;
        let Some(retarget) = &self.bound.retarget else {
            return Some(pose);
        };
        let mut own = Pose::new(self.cast.actor.skeleton.bones.len());
        retarget.pose(&pose, &mut own);
        Some(own)
    }

    /// How the model moved in the last step.
    pub fn movement(&mut self) -> Option<Movement> {
        let (root, time, step) = (self.graph.root?, self.moved()?, self.state.step);
        self.walk().movement(root, 0, time, step)
    }

    /// The model's matrix after the last step.
    pub fn move_model(&mut self, model: &Matrix4) -> Option<Matrix4> {
        Some(player::move_model(model, &self.movement()?))
    }

    /// The time, if it went on at all.
    fn moved(&self) -> Option<f32> {
        (self.state.step >= 0.0).then_some(self.state.time)
    }

    /// What an output of the graph is now.
    pub fn number(&mut self, output: usize) -> Option<f32> {
        let (root, time) = (self.graph.root?, self.state.time);
        self.has(root, output, EdgeKind::Number)
            .then(|| self.walk().number(root, output, time))
    }

    /// How much of each morph a mesh has.
    pub fn morphs(&mut self, output: usize) -> Option<Vec<f32>> {
        let (root, time) = (self.graph.root?, self.state.time);
        self.has(root, output, EdgeKind::Morph)
            .then(|| self.walk().morphs(root, output, time))?
    }

    /// The vector tracks that the numbers from `morphs` come from.
    pub fn morph_names(&mut self, output: usize) -> Option<Vec<Option<String>>> {
        let root = self.graph.root?;
        self.has(root, output, EdgeKind::Morph)
            .then(|| self.walk().morph_names(root, output))?
            .map(|names| names.iter().map(|name| name.map(str::to_owned)).collect())
    }

    /// What happened in the last step.
    pub fn events(&mut self, output: usize) -> Option<Vec<Event>> {
        let (root, time, step) = (self.graph.root?, self.state.time, self.state.step);
        self.has(root, output, EdgeKind::Events)
            .then(|| self.walk().events(root, output, time, step))?
            .map(|events| events.iter().map(events::Found::own).collect())
    }

    /// The texts of all events that an output could ever have.
    pub fn possible_events(&mut self, output: usize) -> Vec<String> {
        let Some(root) = self.graph.root else {
            return Vec::new();
        };
        let texts = self.walk().all_events(root, output);
        texts.into_iter().map(str::to_owned).collect()
    }

    fn has(&self, node: NodeId, output: usize, kind: EdgeKind) -> bool {
        let node = self.graph.nodes.get(&node);
        node.and_then(|node| node.common.outputs.get(output))
            .is_some_and(|edge| edge.kind == kind)
    }

    /// Sets a parameter at once.
    pub fn set(&mut self, node: NodeId, output: usize, value: f32) {
        if let Some(parameter) = self.walk().parameter(node, output) {
            parameter.set(value);
        }
    }

    /// Lets a parameter go to a value as fast as it can.
    pub fn request(&mut self, node: NodeId, output: usize, value: f32) {
        if let Some(parameter) = self.walk().parameter(node, output) {
            parameter.target = value;
        }
    }

    /// Lets an event of an event source happen. `false` if it has no such event.
    pub fn trigger(&mut self, node: NodeId, event: &str) -> bool {
        self.walk().trigger(node, event)
    }

    /// Asks a state machine to go to a state. `false` if no transition leads there now.
    pub fn go_to(&mut self, machine: NodeId, state: NodeId) -> bool {
        let (time, step) = (self.state.time, self.state.step);
        self.walk().request_state(machine, state, time, step)
    }

    /// Puts a state machine into a state, whether or not a transition leads there. `false` while one runs.
    pub fn force(&mut self, machine: NodeId, state: NodeId) -> bool {
        let time = self.state.time;
        self.walk().force_change(machine, state, time)
    }

    /// Starts the first transition of that name that can start now.
    pub fn start_transition(&mut self, machine: NodeId, name: &str) -> bool {
        let time = self.state.time;
        self.walk().request_transition(machine, name, time)
    }

    /// The state a state machine is in, or the two that a transition is between.
    pub fn active(&self, machine: NodeId) -> Vec<NodeId> {
        let state = self.state.machines.get(&machine);
        match state.and_then(|state| state.active) {
            Some(machine::Active::State(node)) => vec![node],
            Some(machine::Active::Transition(id)) => {
                let facts = transition::facts(&self.graph, &self.state, id);
                facts.map_or(Vec::new(), |facts| {
                    facts.start.into_iter().chain(facts.end).collect()
                })
            }
            None => Vec::new(),
        }
    }

    /// The transition that runs in a state machine, and how far it is from 0 to 1.
    pub fn transition(&self, machine: NodeId) -> Option<(TransitionId, f32)> {
        match self.state.machines.get(&machine)?.active? {
            machine::Active::State(_) => None,
            machine::Active::Transition(id) => {
                let facts = transition::facts(&self.graph, &self.state, id)?;
                Some((id, facts.share(&self.state, id)))
            }
        }
    }

    /// Puts away matrices under their names, for nodes that turn bones towards something.
    pub fn put_matrix(&mut self, name: &str, matrix: Matrix4) {
        let known = &mut self.state.matrices;
        match known
            .iter_mut()
            .find(|(own, _)| own.eq_ignore_ascii_case(name))
        {
            Some((_, own)) => *own = matrix,
            None => known.push((name.to_owned(), matrix)),
        }
    }

    /// The same for all bones of a pose.
    pub fn put_pose(&mut self, world: &WorldPose) {
        let skeleton = self.cast.actor.skeleton.clone();
        for (bone, matrix) in skeleton.bones.iter().zip(&world.bones) {
            self.put_matrix(&bone.name, *matrix);
        }
    }

    /// Where a node that turns bones should get them.
    pub fn aim(&mut self, node: NodeId, target: Matrix4) {
        self.state.targets.insert(node, target);
    }

    /// Keeps the pose that goes into a pose storage.
    pub fn store_pose(&mut self, node: NodeId, error: f32) -> bool {
        let time = self.state.time;
        self.walk().store_pose(node, time, error)
    }

    /// Lets a pose storage give the rest pose again.
    pub fn forget_pose(&mut self, node: NodeId) {
        self.state.stored.insert(node, Stored::default());
    }

    fn walk(&mut self) -> Walk<'_> {
        Walk {
            graph: &self.graph,
            cast: &self.cast,
            bound: &self.bound,
            state: &mut self.state,
            depth: 0,
            visits: 0,
        }
    }

    /// Finds out how long the inputs of blends take, from the innermost out.
    fn measure(&mut self) {
        let graph = self.graph.clone();
        let mut done = HashSet::new();
        for &first in graph.nodes.keys() {
            let mut open = vec![(first, false)];
            while let Some((id, ready)) = open.pop() {
                let Some(node) = graph.nodes.get(&id) else {
                    continue;
                };
                if !ready {
                    if done.insert(id) {
                        open.push((id, true));
                        let inputs = 0..node.common.inputs.len();
                        let links = inputs.filter_map(|i| node.link(i));
                        open.extend(links.map(|(id, _)| (id, false)));
                    }
                } else if matches!(node.kind, NodeKind::Blend(_)) {
                    let inputs = 1..node.common.inputs.len();
                    let durations = inputs.map(|input| {
                        node.link(input)
                            .map_or(-1.0, |(id, output)| self.walk().duration(id, output, 0.0))
                    });
                    let durations = durations.collect();
                    Arc::make_mut(&mut self.bound)
                        .durations
                        .insert(id, durations);
                }
            }
        }
    }
}

impl Bound {
    fn new(graph: &Graph, cast: &Cast) -> Self {
        let mut bound = Self {
            parents: graph.parents(),
            ..Self::default()
        };
        if let Some(source) = &cast.source {
            bound.retarget = Some(Retarget::new(&source.skeleton, &cast.actor.skeleton));
        }
        let skeleton = skeleton(graph, cast);
        for (&id, node) in &graph.nodes {
            match &node.kind {
                NodeKind::AnimSource(source) => {
                    if let Some(clip) = BoundClip::new(graph, cast, source) {
                        bound.clips.insert(id, clip);
                    }
                }
                NodeKind::MaskSource(source) => {
                    let names = skeleton.bones.iter().map(|bone| bone.name.as_str());
                    bound.masks.insert(id, source.mask.bind(names));
                }
                NodeKind::Mirror(mirror) => {
                    if let Some(mirror) = make_mirror(mirror, skeleton) {
                        bound.mirrors.insert(id, mirror);
                    }
                }
                _ => {}
            }
        }
        bound
    }
}

/// The skeleton of the poses inside of the graph.
fn skeleton<'a>(graph: &Graph, cast: &'a Cast) -> &'a Skeleton {
    match retargets_sources(graph) {
        true => &cast.actor.skeleton,
        false => &cast.source().skeleton,
    }
}

fn retargets_sources(graph: &Graph) -> bool {
    let root = graph.root.and_then(|root| graph.nodes.get(&root));
    matches!(root.map(|root| &root.kind), Some(NodeKind::StateMachine(own)) if own.retarget_sources)
}

fn make_mirror(node: &MirrorNode, skeleton: &Skeleton) -> Option<Mirror> {
    let axis = match node.axis {
        0 => Axis::X,
        1 => Axis::Y,
        2 => Axis::Z,
        _ => return None,
    };
    let pairs: Vec<_> = node
        .swaps
        .as_chunks::<2>()
        .0
        .iter()
        .filter_map(|pair| Some((pair[0].as_deref()?, pair[1].as_deref()?)))
        .filter(|(one, other)| !one.is_empty() && !other.is_empty())
        .collect();
    Mirror::for_skeleton(skeleton, axis, |name| {
        let swapped = |from: &str, to: &str| {
            let start = name.get(..from.len())?;
            let fits = start.eq_ignore_ascii_case(from);
            fits.then(|| format!("{to}{}", &name[from.len()..]))
        };
        let other = pairs
            .iter()
            .find_map(|(one, other)| swapped(one, other).or_else(|| swapped(other, one)));
        Some(other.unwrap_or_else(|| name.to_owned()))
    })
}

impl Node {
    /// Where an input comes from.
    pub(super) fn link(&self, input: usize) -> Option<Link> {
        let edge = self.common.inputs.get(input)?;
        Some((edge.from?, edge.output?))
    }

    /// For containers, where an output comes from inside of them.
    fn inside(&self, output: usize) -> Option<Link> {
        self.link(self.common.outputs.get(output)?.forward?)
    }

    fn is_external(&self, output: usize) -> bool {
        self.common
            .outputs
            .get(output)
            .is_some_and(|edge| !edge.internal)
    }

    /// The outputs that can be seen from outside.
    fn external(&self, index: usize) -> Option<usize> {
        let outputs = self.common.outputs.iter().enumerate();
        outputs
            .filter(|(_, edge)| !edge.internal)
            .nth(index)
            .map(|(output, _)| output)
    }

    /// The input that an output just hands on.
    fn passes(&self, output: usize) -> Option<usize> {
        match &self.kind {
            NodeKind::AdditiveBlend(_) => Some(output + 4),
            NodeKind::MaskedCombine(own) => Some(output + if own.amount { 3 } else { 2 }),
            NodeKind::AimAtIk(_)
            | NodeKind::ConstantVelocity(_)
            | NodeKind::LodProtect(_)
            | NodeKind::MaskUnion(_)
            | NodeKind::Mirror(_)
            | NodeKind::OrientMatch(_)
            | NodeKind::OrientTowards(_)
            | NodeKind::PositionIk(_)
            | NodeKind::TwoBoneIk(_) => Some(output),
            _ => None,
        }
    }
}

impl<'a> Walk<'a> {
    /// `none` if there is no such node, or no end to them.
    fn visit<T>(&mut self, id: NodeId, none: T, go: impl FnOnce(&mut Self, &'a Node) -> T) -> T {
        let graph: &'a Graph = self.graph;
        let Some(node) = graph.nodes.get(&id) else {
            return none;
        };
        if self.depth == DEEPEST || self.visits == MOST_VISITS {
            return none;
        }
        self.depth += 1;
        self.visits += 1;
        let result = go(self, node);
        self.depth -= 1;
        result
    }

    fn skeleton(&self) -> &'a Skeleton {
        skeleton(self.graph, self.cast)
    }

    fn matrix(&self, name: &str) -> Option<&Matrix4> {
        let known = self.state.matrices.iter();
        known
            .into_iter()
            .find(|(own, _)| own.eq_ignore_ascii_case(name))
            .map(|(_, matrix)| matrix)
    }
}

fn clamp(low: f32, value: f32, high: f32) -> f32 {
    if value <= low {
        low
    } else if value >= high {
        high
    } else {
        value
    }
}

fn mix_movement(from: Movement, to: Movement, t: f32) -> Movement {
    std::array::from_fn(|i| std::array::from_fn(|j| from[i][j] * (1.0 - t) + to[i][j] * t))
}

fn lod(error: f32) -> Lod {
    Lod {
        error,
        ..Lod::default()
    }
}
