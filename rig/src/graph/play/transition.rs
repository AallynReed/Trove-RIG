use super::movement::either;
use super::poses::Weighted;
use super::{Link, Movement, State, Walk, clamp};
use crate::graph::{
    BlendShape, Compared, ConditionId, ConditionKind, EventRule, Graph, NodeId, NodeKind,
    Transition, TransitionCommon, TransitionId, TransitionKind,
};

/// More events than this at once are too many for a condition.
const MOST_EVENTS: usize = 16;

/// A transition that runs, or ran.
#[derive(Clone, Copy, Debug)]
pub struct Run {
    pub active: bool,
    pub left: f32,
    /// Where it started, for transitions that can start anywhere.
    pub start: Option<NodeId>,
}

impl Default for Run {
    fn default() -> Self {
        Self {
            active: false,
            left: -1.0,
            start: None,
        }
    }
}

/// What the transition that takes over from others does at the moment.
#[derive(Clone, Copy, Debug)]
pub struct Takeover {
    pub start: Option<NodeId>,
    pub end: NodeId,
    pub duration: f32,
    pub exit: Option<TransitionId>,
    pub end_start: Option<NodeId>,
    pub events: EventRule,
}

/// What a condition was the last time.
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    pub at: f32,
    pub holds: bool,
}

/// What a transition really does, which is not always what the graph says.
pub struct Facts<'a> {
    pub own: &'a Transition,
    pub start: Option<NodeId>,
    pub end: Option<NodeId>,
    pub duration: f32,
    pub exit: Option<TransitionId>,
    pub end_start: Option<NodeId>,
    pub events: EventRule,
    dynamic: bool,
}

/// The two outputs a transition is between, and how far it is from the first.
pub struct Ends {
    pub links: [Option<Link>; 2],
    pub t: f32,
    pub duration: f32,
    pub events: EventRule,
}

/// Why a transition should start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Time,
    Request,
}

pub fn facts<'a>(graph: &'a Graph, state: &State, id: TransitionId) -> Option<Facts<'a>> {
    let own = graph.transitions.get(&id)?;
    let common = &own.common;
    if let (TransitionKind::Dynamic(_), Some(now)) = (&own.kind, state.takeovers.get(&id)) {
        return Some(Facts {
            own,
            start: now.start,
            end: Some(now.end),
            duration: now.duration,
            exit: now.exit,
            end_start: now.end_start,
            events: now.events,
            dynamic: true,
        });
    }
    let run = state.runs.get(&id);
    Some(Facts {
        own,
        start: run.and_then(|run| run.start).or(common.start),
        end: common.end,
        duration: common.duration,
        exit: common.preferred_exit,
        end_start: common.end_start,
        events: common.events,
        dynamic: false,
    })
}

impl Facts<'_> {
    /// How much of it is over, from 0 to 1.
    pub fn share(&self, state: &State, id: TransitionId) -> f32 {
        clamp(0.0, self.passed(state, id), 1.0)
    }

    fn passed(&self, state: &State, id: TransitionId) -> f32 {
        if self.duration > 0.0 {
            let run = state.runs.get(&id).copied().unwrap_or_default();
            1.0 - run.left / self.duration
        } else {
            1.0
        }
    }

    fn blend(&self, state: &State, id: TransitionId) -> f32 {
        let mut t = self.passed(state, id);
        if self.own.common.shape == BlendShape::Smooth && self.duration > 0.0 {
            t = -2.0 * t * t * t + 3.0 * t * t;
        }
        clamp(0.0, t, 1.0)
    }
}

impl<'a> Walk<'a> {
    pub fn facts(&self, id: TransitionId) -> Option<Facts<'a>> {
        facts(self.graph, self.state, id)
    }

    /// An output of a state, by its number among those that can be seen from outside.
    pub fn output_of(&self, state: Option<NodeId>, external: usize) -> Option<Link> {
        let state = state?;
        Some((state, self.graph.nodes.get(&state)?.external(external)?))
    }

    pub fn ends(&self, id: TransitionId, external: usize) -> Option<Ends> {
        let facts = self.facts(id)?;
        Some(Ends {
            links: [facts.start, facts.end].map(|state| self.output_of(state, external)),
            t: facts.blend(self.state, id),
            duration: facts.duration,
            events: facts.events,
        })
    }

    pub fn transition_link(&self, id: TransitionId, external: usize, end: bool) -> Option<Link> {
        self.ends(id, external)?.links[usize::from(end)]
    }

    pub fn transition_pose(
        &mut self,
        machine: NodeId,
        id: TransitionId,
        at: f32,
        error: f32,
    ) -> Option<Weighted> {
        let dynamic = self.facts(id)?.dynamic;
        let Ends { links, t, .. } = self.ends(id, 0)?;
        let pose = |walk: &mut Self, link: Option<Link>| walk.linked_pose(link?, at, error);
        if dynamic {
            let end = pose(self, links[1]);
            let state = self.state.machines.get(&machine);
            let Some(mut held) = state.and_then(|state| state.pose.clone()) else {
                return end;
            };
            let mut weight = 1.0;
            if let Some((end, own)) = end {
                weight = own;
                let bones = 0..held.len();
                held.blend(&end, t, None, bones);
            }
            return Some((held, weight));
        }
        if t == 0.0 || t == 1.0 {
            let (pose, _) = pose(self, links[usize::from(t == 1.0)])?;
            return Some((pose, 1.0));
        }
        let (start, end) = (pose(self, links[0]), pose(self, links[1]));
        let rest = clamp(0.0, 1.0 - t, 1.0);
        match (start, end) {
            (Some((mut pose, start)), Some((other, end))) => {
                let bones = 0..pose.len();
                pose.blend(&other, t, None, bones);
                Some((pose, rest * start + t * end))
            }
            (Some((pose, weight)), None) => Some((pose, weight * rest)),
            (None, end) => end.map(|(pose, weight)| (pose, weight * t)),
        }
    }

    pub fn transition_movement(
        &mut self,
        machine: NodeId,
        id: TransitionId,
        at: f32,
        step: f32,
    ) -> Option<Movement> {
        let facts = self.facts(id)?;
        let t = facts.share(self.state, id);
        let links = [facts.start, facts.end].map(|state| self.output_of(state, 0));
        if !facts.dynamic {
            return self.mixed_movement(links, t, at, step);
        }
        // The original takes its turn for its way here and the other way around.
        let held = self
            .state
            .machines
            .get(&machine)
            .map(|state| state.movement);
        if t == 0.0 {
            return held;
        }
        let end = links[1].and_then(|(id, output)| self.movement(id, output, at, step));
        if t == 1.0 { end } else { either(held, end, t) }
    }

    pub fn activate_transition(&mut self, machine: NodeId, id: TransitionId, at: f32) {
        let Some(facts) = self.facts(id) else { return };
        let run = self.state.runs.entry(id).or_default();
        (run.active, run.left) = (true, facts.duration);
        self.state.machines.entry(machine).or_default().preferred = facts.exit;
        let Some(end) = facts.end else { return };
        if let Some(start) = facts.end_start {
            let graph = self.graph;
            let machines: Vec<_> = match graph.nodes.get(&end).map(|node| &node.kind) {
                Some(NodeKind::StateMachine(_)) => vec![end],
                Some(NodeKind::BlendGraph(_)) => graph
                    .children(end)
                    .iter()
                    .flatten()
                    .copied()
                    .filter(|&child| graph.children(child).contains(&Some(start)))
                    .filter(|child| {
                        let kind = graph.nodes.get(child).map(|node| &node.kind);
                        matches!(kind, Some(NodeKind::StateMachine(_)))
                    })
                    .collect(),
                _ => Vec::new(),
            };
            for machine in machines {
                self.state.machines.entry(machine).or_default().start = Some(start);
            }
        }
        self.activate(end, at);
        if !facts.dynamic {
            self.synchronize_all(&facts.own.common, at + facts.duration * 0.5);
        }
    }

    pub fn deactivate_transition(&mut self, id: TransitionId) {
        let run = self.state.runs.entry(id).or_default();
        (run.active, run.left) = (false, -1.0);
    }

    fn synchronize_all(&mut self, transition: &TransitionCommon, at: f32) {
        for sync in &transition.syncs {
            let (Some(reference), Some(synced)) = (sync.reference, sync.synced) else {
                continue;
            };
            let spans = match &sync.event {
                Some(event) => {
                    let mut span = |id, edge: i16| {
                        let output = usize::try_from(edge).ok()?;
                        self.span(id, output, at, event)
                    };
                    let first = span(reference, sync.reference_edge);
                    first.and_then(|first| Some((first, span(synced, sync.synced_edge)?)))
                }
                None => self
                    .clip_round(reference, at)
                    .zip(self.clip_round(synced, at)),
            };
            if let Some((reference, own)) = spans {
                self.synchronize(synced, at, reference, own);
            }
        }
    }

    /// Whether it is over.
    pub fn advance_transition(&mut self, id: TransitionId, at: f32, step: f32) -> bool {
        let Some(facts) = self.facts(id) else {
            return true;
        };
        for state in [facts.start, facts.end].into_iter().flatten() {
            self.advance(state, at, step);
        }
        let run = self.state.runs.entry(id).or_default();
        let was_running = run.left > 0.0;
        run.left -= step;
        if !was_running && run.left <= 0.0 {
            run.active = false;
        }
        !run.active
    }

    /// `last` asks those that only want to start when nobody else does.
    pub fn should_start(
        &mut self,
        id: TransitionId,
        last: bool,
        reason: Reason,
        at: f32,
        step: f32,
    ) -> bool {
        let graph = self.graph;
        let Some(own) = graph.transitions.get(&id) else {
            return false;
        };
        let common = &own.common;
        let start = self.facts(id).and_then(|facts| facts.start);
        let by_time = reason == Reason::Time;
        match &own.kind {
            TransitionKind::Dynamic(_) => false,
            TransitionKind::OnCondition(_) => {
                !common.conditions.is_empty() && self.conditions_hold(common, at)
            }
            TransitionKind::OnRequest(_) => self.conditions_hold(common, at) && !by_time,
            TransitionKind::LastResort(own) => {
                let start = self.output_of(start, 0);
                last && by_time
                    && self.conditions_hold(common, at)
                    && start
                        .is_some_and(|(id, output)| self.looped(id, output, at + own.ahead, step))
            }
            TransitionKind::OnLoop(own) => {
                let start = self.output_of(start, 0);
                !last
                    && by_time
                    && self.conditions_hold(common, at)
                    && start
                        .is_some_and(|(id, output)| self.looped(id, output, at + own.ahead, step))
                    && self.by_chance(own.chance)
            }
            TransitionKind::OnSubLoop(own) => {
                let Some(node) = own.node else { return false };
                if !self.conditions_hold(common, at) || last || !by_time {
                    return false;
                }
                let (Some(output), Some(start)) = (own.output, start) else {
                    return false;
                };
                let kind = graph.nodes.get(&start).map(|node| &node.kind);
                if !kind.is_some_and(NodeKind::is_container) {
                    return false;
                }
                if let Some(running) = self.running(start)
                    && self.facts(running).and_then(|facts| facts.end) != Some(node)
                {
                    return false;
                }
                self.is_active(start, node)
                    && self.looped(node, output, at + own.ahead, step)
                    && self.by_chance(1.0 - own.chance_not)
            }
        }
    }

    fn by_chance(&mut self, chance: f32) -> bool {
        if chance == 1.0 {
            true
        } else if chance == 0.0 {
            false
        } else {
            self.state.random.unit() <= chance
        }
    }

    fn conditions_hold(&mut self, transition: &TransitionCommon, at: f32) -> bool {
        if transition.conditions.is_empty() {
            return true;
        }
        for (i, condition) in transition.conditions.iter().enumerate() {
            let holds = condition.is_some_and(|condition| self.holds(condition, at));
            let inverted = transition.inverted.get(i).is_some_and(|&flag| flag != 0);
            if (holds != inverted) != transition.all {
                return !transition.all;
            }
        }
        transition.all
    }

    pub fn holds(&mut self, id: ConditionId, at: f32) -> bool {
        let graph = self.graph;
        let Some(condition) = graph.conditions.get(&id) else {
            return false;
        };
        let last = self.state.seen.get(&id).copied().unwrap_or(Seen {
            at: -1.0,
            holds: condition.common.at_start,
        });
        if last.at == at || self.depth == super::DEEPEST {
            return last.holds;
        }
        self.depth += 1;
        let holds = self.look_at(&condition.kind, condition.common.owner, at, at - last.at);
        self.depth -= 1;
        self.state.seen.insert(id, Seen { at, holds });
        holds
    }

    fn look_at(
        &mut self,
        condition: &'a ConditionKind,
        owner: Option<NodeId>,
        at: f32,
        step: f32,
    ) -> bool {
        match condition {
            ConditionKind::Numbers(own) => {
                for compare in &own.list {
                    let holds = match (compare.node.or(owner), compare.output) {
                        (Some(node), Some(output)) => {
                            let value = self.number(node, output, at);
                            compare.how.holds(value, compare.value)
                        }
                        _ => false,
                    };
                    if holds != own.all {
                        return holds;
                    }
                }
                own.all && !own.list.is_empty()
            }
            ConditionKind::Event(own) => {
                let (Some(node), Some(output), Some(event)) =
                    (own.node.or(owner), own.output, &own.event)
                else {
                    return false;
                };
                let events = self.events(node, output, at, step);
                events.is_some_and(|events| {
                    events.len() <= MOST_EVENTS && events.iter().any(|found| found.text == event)
                })
            }
            ConditionKind::Parent(own) => {
                let above = |machine: NodeId| self.bound.parents.get(&machine).copied();
                let machine = own.machine.or_else(|| {
                    let mut up = owner;
                    for _ in 0..own.levels {
                        up = above(up?);
                    }
                    up
                });
                let graph = self.graph;
                let kind = machine
                    .and_then(|id| graph.nodes.get(&id))
                    .map(|node| &node.kind);
                let (Some(NodeKind::StateMachine(machine)), Some(index)) = (kind, own.condition)
                else {
                    return false;
                };
                let condition = machine.conditions.get(index).copied().flatten();
                condition.is_some_and(|condition| self.holds(condition, at))
            }
            ConditionKind::NodeState(own) => {
                let Some(node) = own.node else { return false };
                if own.active && owner.is_some_and(|owner| self.is_active(owner, node)) {
                    return true;
                }
                let machine = self.bound.parents.get(&node);
                let running = machine.and_then(|&machine| self.running(machine));
                running.and_then(|id| self.facts(id)).is_some_and(|facts| {
                    own.starting && facts.end == Some(node)
                        || own.ending && facts.start == Some(node)
                })
            }
        }
    }
}

impl Compared {
    fn holds(self, value: f32, other: f32) -> bool {
        match self {
            Self::Less => value < other,
            Self::More => value > other,
            Self::AtMost => value <= other,
            Self::AtLeast => value >= other,
            Self::Equal => value == other,
            Self::NotEqual => value != other,
        }
    }
}
