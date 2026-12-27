use super::transition::{Reason, Seen, Takeover, facts};
use super::{Link, Movement, Walk, clamp};
use crate::graph::{Node, NodeId, NodeKind, StateMachine, TransitionId, TransitionKind};
use crate::pose::Pose;

/// What a transition without a name goes by, as in the original.
const NO_NAME: &str = "<unnamed>";

/// How often a random start is tried again if that state was chosen lately.
const TRIES: usize = 10;

/// What a state machine is doing.
#[derive(Clone, Debug, Default)]
pub struct Machine {
    pub active: Option<Active>,
    /// Is tried before the others.
    pub preferred: Option<TransitionId>,
    /// The state to begin with the next time.
    pub start: Option<NodeId>,
    /// The last states that were chosen at random, and where the next one goes.
    recent: [Option<usize>; 3],
    place: usize,
    /// Where the transition that takes over started from.
    pub pose: Option<Pose>,
    pub movement: Movement,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Active {
    State(NodeId),
    Transition(TransitionId),
}

/// Where an output of a state machine comes from at the moment.
pub enum Through {
    State(Link),
    /// For outputs that are only seen from inside.
    Inside(Link),
    /// With the number of the output among those that can be seen from outside.
    Transition(TransitionId, usize),
}

impl Machine {
    pub fn state(&self) -> Option<NodeId> {
        match self.active? {
            Active::State(id) => Some(id),
            Active::Transition(_) => None,
        }
    }

    fn transition(&self) -> Option<TransitionId> {
        match self.active? {
            Active::State(_) => None,
            Active::Transition(id) => Some(id),
        }
    }
}

impl<'a> Walk<'a> {
    fn machine(&mut self, id: NodeId) -> &mut Machine {
        self.state.machines.entry(id).or_default()
    }

    fn own_machine(&self, id: NodeId) -> Option<&'a StateMachine> {
        let graph = self.graph;
        match &graph.nodes.get(&id)?.kind {
            NodeKind::StateMachine(own) => Some(own),
            _ => None,
        }
    }

    /// The transition that runs in a state machine.
    pub fn running(&self, machine: NodeId) -> Option<TransitionId> {
        self.state.machines.get(&machine)?.transition()
    }

    pub fn through(&self, id: NodeId, node: &Node, output: usize) -> Option<Through> {
        if output != 0 && !node.is_external(output) {
            return node.inside(output).map(Through::Inside);
        }
        let outputs = node.common.outputs.iter().take(output);
        let external = outputs.filter(|edge| !edge.internal).count();
        Some(match self.state.machines.get(&id)?.active? {
            Active::State(state) if output == 0 => Through::State((state, 0)),
            Active::State(state) => Through::State(self.output_of(Some(state), external)?),
            Active::Transition(transition) => Through::Transition(transition, external),
        })
    }

    /// The same for all states.
    pub fn all_through(&self, id: NodeId, node: &Node, output: usize) -> Vec<Link> {
        if !node.is_external(output) {
            return node.inside(output).into_iter().collect();
        }
        let outputs = node.common.outputs.iter().take(output);
        let external = outputs.filter(|edge| !edge.internal).count();
        let states = self.states(id).into_iter();
        states
            .filter_map(|state| self.output_of(Some(state), external))
            .collect()
    }

    /// The children that a machine can be in.
    fn states(&self, id: NodeId) -> Vec<NodeId> {
        let children = self.graph.children(id).iter().flatten().copied();
        children.filter(|&child| self.is_state(child)).collect()
    }

    fn is_state(&self, id: NodeId) -> bool {
        let node = self.graph.nodes.get(&id);
        node.is_some_and(|node| {
            !matches!(
                node.kind,
                NodeKind::Parameters(_) | NodeKind::EventSource(_)
            )
        })
    }

    /// Whether a node is in use, seen from a container around it.
    pub fn is_active(&self, container: NodeId, node: NodeId) -> bool {
        let mut node = node;
        for _ in 0..super::DEEPEST {
            let Some(&parent) = self.bound.parents.get(&node) else {
                return true;
            };
            if self.own_machine(parent).is_some() {
                let machine = self.state.machines.get(&parent);
                let used = match machine.and_then(|machine| machine.active) {
                    Some(Active::State(id)) => id == node,
                    Some(Active::Transition(id)) => self
                        .facts(id)
                        .is_some_and(|facts| facts.start == Some(node) || facts.end == Some(node)),
                    None => false,
                };
                if !used {
                    return false;
                }
            }
            if node == container {
                return true;
            }
            node = parent;
        }
        false
    }

    pub fn activate(&mut self, id: NodeId, at: f32) {
        self.visit(id, (), |walk, node| match &node.kind {
            NodeKind::AnimSource(own) => walk.activate_clip(id, own, at),
            NodeKind::Blend(_) => walk.activate_blend(id, node, at),
            NodeKind::BlendGraph(_) => {
                for &child in walk.graph.children(id).iter().flatten() {
                    walk.activate(child, at);
                }
            }
            NodeKind::Parameters(own) => walk.activate_list(id, own, at),
            NodeKind::Selection(own) => walk.activate_selection(id, node, own, at),
            NodeKind::StateMachine(own) => walk.activate_machine(id, own, at),
            NodeKind::TimeShift(_) => walk.activate_shift(id),
            _ => {}
        });
    }

    fn activate_machine(&mut self, id: NodeId, own: &StateMachine, at: f32) {
        if own.use_last {
            let last = match self.machine(id).active {
                Some(Active::State(state)) => Some(state),
                Some(Active::Transition(transition)) => {
                    self.facts(transition).and_then(|facts| facts.end)
                }
                None => None,
            };
            if let Some(last) = last {
                return self.enter(id, last, at);
            }
        }
        let children = self.graph.children(id);
        if let Some(start) = self.machine(id).start.take() {
            self.enter(id, start, at);
        } else if own.random_start {
            let states = self.states(id);
            if !states.is_empty() {
                let index = self.random_state(id, states.len());
                if let Some(&state) = states.get(index) {
                    self.enter(id, state, at);
                }
            }
        } else if let Some(start) = own.start {
            if let Some(&Some(start)) = children.get(start) {
                self.enter(id, start, at);
            }
        } else if let Some(&state) = self.states(id).first() {
            return self.enter(id, state, at);
        }
        for &child in children.iter().flatten() {
            let graph = self.graph;
            if let Some(NodeKind::Parameters(own)) = graph.nodes.get(&child).map(|node| &node.kind)
            {
                self.activate_list(child, own, at);
            }
        }
    }

    /// As in the original, this gives `count` itself if the random number is exactly 1.
    fn random_state(&mut self, id: NodeId, count: usize) -> usize {
        let mut index = 0;
        for _ in 0..TRIES {
            let part = self.state.random.unit() * count as f32;
            index = clamp(0.0, part, count as f32) as usize;
            if !self.machine(id).recent.contains(&Some(index)) {
                break;
            }
        }
        let machine = self.machine(id);
        machine.recent[machine.place] = Some(index);
        machine.place = (machine.place + 1) % machine.recent.len();
        index
    }

    fn activate_conditions(&mut self, id: NodeId, at: f32) {
        let conditions = self.own_machine(id).map(|own| &own.conditions);
        for id in conditions.into_iter().flatten().flatten() {
            if let Some(condition) = self.graph.conditions.get(id) {
                let holds = condition.common.at_start;
                self.state.seen.insert(*id, Seen { at, holds });
            }
        }
    }

    fn set_active(&mut self, id: NodeId, active: Active) {
        let dynamic = self.own_machine(id).and_then(|own| own.dynamic);
        let machine = self.machine(id);
        if dynamic.is_none_or(|dynamic| active != Active::Transition(dynamic)) {
            machine.pose = None;
        }
        machine.active = Some(active);
    }

    fn enter(&mut self, id: NodeId, state: NodeId, at: f32) {
        if let Some(running) = self.running(id) {
            self.deactivate_transition(running);
        }
        self.set_active(id, Active::State(state));
        self.activate(state, at);
        self.activate_conditions(id, at);
    }

    fn start(&mut self, id: NodeId, transition: TransitionId, at: f32) {
        self.set_active(id, Active::Transition(transition));
        self.activate_transition(id, transition, at);
        self.activate_conditions(id, at);
    }

    /// Only if it leaves the state the machine is in.
    fn start_from_here(&mut self, id: NodeId, transition: TransitionId, at: f32) -> bool {
        let start = self.facts(transition).and_then(|facts| facts.start);
        let state = self.machine(id).state();
        if state.is_none() || start != state {
            return false;
        }
        self.machine(id).preferred = None;
        self.start(id, transition, at);
        true
    }

    /// Goes to a state from the middle of something else, starting with the pose of right now.
    fn take_over(
        &mut self,
        id: NodeId,
        state: NodeId,
        duration: f32,
        like: Option<TransitionId>,
        [at, step]: [f32; 2],
    ) -> bool {
        let graph = self.graph;
        let dynamic = self.own_machine(id).and_then(|own| own.dynamic);
        let dynamic = dynamic.filter(|dynamic| {
            let kind = graph.transitions.get(dynamic).map(|own| &own.kind);
            matches!(kind, Some(TransitionKind::Dynamic(_)))
        });
        let (Some(dynamic), true) = (dynamic, graph.children(id).contains(&Some(state))) else {
            return false;
        };
        let Some(active) = self.machine(id).active else {
            return true;
        };
        let duration = match duration >= 0.0 {
            true => duration,
            false => graph
                .nodes
                .get(&state)
                .map_or(0.0, |node| node.kind.any_duration()),
        };
        let pose = self.pose(id, 0, at, 0.0).map(|(pose, _)| pose);
        let movement = self.movement(id, 0, at, step).unwrap_or_default();
        let start = match active {
            Active::State(state) => Some(state),
            Active::Transition(running) => self.facts(running).and_then(|facts| facts.start),
        };
        let Some(before) = self.facts(dynamic) else {
            return false;
        };
        let (mut end_start, mut events, mut exit) = (before.end_start, before.events, None);
        if let Some(like) = like.and_then(|like| facts(graph, self.state, like)) {
            (end_start, events, exit) = (like.end_start, like.events, like.exit);
        }
        if let Active::Transition(running) = active {
            self.deactivate_transition(running);
        }
        let takeover = Takeover {
            start,
            end: state,
            duration,
            exit,
            end_start,
            events,
        };
        self.state.takeovers.insert(dynamic, takeover);
        self.set_active(id, Active::Transition(dynamic));
        let machine = self.machine(id);
        (machine.pose, machine.movement) = (pose, movement);
        self.activate_transition(id, dynamic, at);
        true
    }

    /// Goes to a state with the transition that leads there from anywhere.
    fn start_any(
        &mut self,
        id: NodeId,
        any: TransitionId,
        state: NodeId,
        duration: f32,
        times: [f32; 2],
    ) {
        let graph = self.graph;
        if self.running(id).is_some() {
            let own = graph
                .nodes
                .get(&id)
                .and_then(|node| node.common.any_transition);
            self.take_over(id, state, duration, own, times);
            return;
        }
        let start = self.machine(id).state();
        self.machine(id).preferred = None;
        self.set_active(id, Active::Transition(any));
        self.activate_transition(id, any, times[0]);
        self.state.runs.entry(any).or_default().start = start;
    }

    /// The transition that leads to a state from anywhere, if it may.
    fn any_transition(&self, state: NodeId) -> Option<TransitionId> {
        let node = self.graph.nodes.get(&state)?;
        node.common
            .any_transition
            .filter(|_| node.kind.allows_any_transition())
    }

    fn can_interrupt(&self, running: TransitionId) -> bool {
        self.facts(running).is_some_and(|facts| {
            let end = facts.end.and_then(|end| self.graph.nodes.get(&end));
            facts.own.common.interrupts || end.is_some_and(|end| end.kind.allows_exit())
        })
    }

    pub fn advance(&mut self, id: NodeId, at: f32, step: f32) {
        self.visit(id, (), |walk, node| match &node.kind {
            NodeKind::StateMachine(own) => walk.advance_machine(id, own, at, step),
            NodeKind::BlendGraph(_) => {
                for &child in walk.graph.children(id).iter().flatten() {
                    walk.advance(child, at, step);
                }
            }
            NodeKind::BlendSelection(own) => walk.advance_switch(id, node, own, at, step),
            _ => {}
        });
    }

    fn advance_machine(&mut self, id: NodeId, own: &StateMachine, at: f32, step: f32) {
        let graph = self.graph;
        for &child in graph.children(id).iter().flatten() {
            let Some(any) = self.any_transition(child) else {
                continue;
            };
            let running = self.running(id);
            let running = running.and_then(|running| self.facts(running));
            if self.machine(id).state() == Some(child)
                || running
                    .as_ref()
                    .is_some_and(|facts| facts.end == Some(child))
                || running.is_some_and(|facts| !facts.own.common.interrupts)
            {
                continue;
            }
            if self.should_start(any, false, Reason::Time, at, step) {
                let duration = self.facts(any).map_or(-1.0, |facts| facts.duration);
                self.start_any(id, any, child, duration, [at, step]);
            }
        }
        match self.machine(id).active {
            Some(Active::State(state)) => {
                self.advance(state, at, step);
                if let Some(exit) = self.machine(id).preferred
                    && self.should_start(exit, false, Reason::Time, at, step)
                {
                    self.start_from_here(id, exit, at);
                    return;
                }
                let next = self.transitions_of(state);
                for last in [false, true] {
                    for &next in &next {
                        if self.should_start(next, last, Reason::Time, at, step) {
                            return self.start(id, next, at);
                        }
                    }
                }
            }
            Some(Active::Transition(running)) => {
                let over = self.advance_transition(running, at, step);
                let Some(end) = self.facts(running).and_then(|facts| facts.end) else {
                    return;
                };
                if over {
                    self.set_active(id, Active::State(end));
                    return self.activate_conditions(id, at);
                }
                for next in self.transitions_of(end) {
                    let kind = graph.transitions.get(&next).map(|next| &next.kind);
                    let fits = matches!(
                        kind,
                        Some(
                            TransitionKind::OnCondition(_)
                                | TransitionKind::OnRequest(_)
                                | TransitionKind::OnLoop(_)
                                | TransitionKind::OnSubLoop(_)
                        )
                    );
                    if fits
                        && self.can_interrupt(running)
                        && self.should_start(next, false, Reason::Time, at, step)
                        && let Some(next) = self.facts(next)
                        && let Some(end) = next.end
                    {
                        self.take_over(id, end, next.duration, None, [at, step]);
                    }
                }
            }
            None => {
                let start = own.start.and_then(|start| graph.children(id).get(start));
                if let Some(&Some(start)) = start {
                    self.enter(id, start, at);
                }
            }
        }
    }

    fn transitions_of(&self, state: NodeId) -> Vec<TransitionId> {
        let node = self.graph.nodes.get(&state);
        let all = node.map_or(&[][..], |node| &node.common.transitions);
        all.iter().copied().flatten().collect()
    }

    /// Whether a transition leads to a state, maybe by way of one that goes on by itself.
    fn leads_to(&self, transition: TransitionId, state: NodeId) -> bool {
        let Some(end) = self.facts(transition).and_then(|facts| facts.end) else {
            return false;
        };
        end == state || self.goes_on_to(end, state)
    }

    fn goes_on_to(&self, from: NodeId, state: NodeId) -> bool {
        let root = self.graph.root.and_then(|root| self.own_machine(root));
        if !root.is_some_and(|root| root.forward_requests) {
            return false;
        }
        self.transitions_of(from).iter().any(|id| {
            self.graph.transitions.get(id).is_some_and(|next| {
                let by_itself = matches!(
                    next.kind,
                    TransitionKind::OnLoop(_) | TransitionKind::OnSubLoop(_)
                );
                by_itself && next.common.end == Some(state)
            })
        })
    }

    pub fn request_state(&mut self, id: NodeId, state: NodeId, at: f32, step: f32) -> bool {
        let own = match self.machine(id).active {
            None => return false,
            Some(Active::Transition(running)) => {
                let any = self.any_transition(state);
                if self.leads_to(running, state) || !self.can_interrupt(running) || any.is_none() {
                    return false;
                }
                return self.take_over(id, state, -1.0, any, [at, step]);
            }
            Some(Active::State(own)) => own,
        };
        if let Some(exit) = self.machine(id).preferred
            && self.facts(exit).and_then(|facts| facts.end) == Some(state)
            && self.should_start(exit, false, Reason::Request, at, step)
            && self.start_from_here(id, exit, at)
        {
            return true;
        }
        for last in [false, true] {
            for next in self.transitions_of(own) {
                if self.leads_to(next, state)
                    && self.should_start(next, last, Reason::Request, at, step)
                {
                    return self.start_from_here(id, next, at);
                }
            }
        }
        let is_child = self.graph.children(id).contains(&Some(state));
        match self.any_transition(state) {
            Some(any) if is_child && own != state => {
                self.start_any(id, any, state, -1.0, [at, step]);
                true
            }
            _ => false,
        }
    }

    pub fn force_change(&mut self, id: NodeId, state: NodeId, at: f32) -> bool {
        let Some(own) = self.machine(id).state() else {
            return false;
        };
        self.activate_conditions(id, at);
        for next in self.transitions_of(own) {
            if self.facts(next).and_then(|facts| facts.end) == Some(state) {
                return self.start_from_here(id, next, at);
            }
        }
        if !self.graph.children(id).contains(&Some(state)) {
            return false;
        }
        self.enter(id, state, at);
        true
    }

    pub fn request_transition(&mut self, id: NodeId, name: &str, at: f32) -> bool {
        let Some(own) = self.machine(id).state() else {
            return false;
        };
        let graph = self.graph;
        let fits = |id: TransitionId| {
            let own = graph.transitions.get(&id);
            own.is_some_and(|own| {
                let own = own.common.name.as_deref().unwrap_or(NO_NAME);
                own.eq_ignore_ascii_case(name)
            })
        };
        if let Some(exit) = self.machine(id).preferred
            && fits(exit)
            && self.should_start(exit, false, Reason::Request, at, 0.0)
            && self.start_from_here(id, exit, at)
        {
            return true;
        }
        for last in [false, true] {
            for next in self.transitions_of(own) {
                if fits(next) && self.should_start(next, last, Reason::Request, at, 0.0) {
                    return self.start_from_here(id, next, at);
                }
            }
        }
        false
    }
}

impl NodeKind {
    /// Whether the state can be entered from anywhere.
    pub fn allows_any_transition(&self) -> bool {
        match self {
            Self::AnimSource(own) => own.any_transition,
            Self::BlendGraph(own) => own.any_transition,
            Self::StateMachine(own) => own.any_transition,
            _ => false,
        }
    }

    /// Whether the state can be left again while a transition to it still runs.
    pub fn allows_exit(&self) -> bool {
        match self {
            Self::AnimSource(own) => own.transition_exit,
            Self::BlendGraph(own) => own.transition_exit,
            Self::StateMachine(own) => own.transition_exit,
            _ => false,
        }
    }

    /// How long it takes to get here from anywhere.
    pub fn any_duration(&self) -> f32 {
        match self {
            Self::AnimSource(own) => own.any_duration,
            Self::BlendGraph(own) => own.any_duration,
            Self::StateMachine(own) => own.any_duration,
            _ => 0.3,
        }
    }
}
