//! Which input is used when, and at what time of its own.

use super::machine::Through;
use super::{Link, Walk, clamp};
use crate::graph::{Blend, BlendSelection, Node, NodeId, NodeKind, Selection, TimeClamp};

/// Keeps the inputs of a blend in step.
#[derive(Clone, Copy, Debug)]
pub struct Lock {
    offset: f32,
    t: f32,
    durations: [f32; 2],
}

impl Default for Lock {
    fn default() -> Self {
        Self {
            offset: 0.0,
            t: 0.0,
            durations: [-1.0; 2],
        }
    }
}

impl Lock {
    fn duration(&self) -> f32 {
        let [from, to] = self.durations;
        from + self.t * (to - from)
    }
}

/// How far a time shift is off because its scale changed.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shift {
    offset: f32,
    scale: Option<f32>,
}

/// The input that a blend selection comes from and the one it goes to.
#[derive(Clone, Copy, Debug, Default)]
pub struct Switch {
    from: Option<usize>,
    to: Option<usize>,
    left: f32,
    blending: bool,
}

/// Two inputs of a blend, and how far it is from the first.
#[derive(Clone, Copy, Debug)]
pub struct Between {
    pub t: f32,
    pub links: [Option<Link>; 2],
    durations: [f32; 2],
    locked: bool,
}

/// An input of a node, at a time of its own.
pub struct Timed {
    pub link: Link,
    pub at: f32,
    pub step: f32,
}

fn mapped(node: &Node, map: &[i32], index: usize, output: usize) -> Option<usize> {
    if map.is_empty() {
        return Some(index + 1);
    }
    let place = node.common.outputs.len() * index + output + 1;
    usize::try_from(*map.get(place)?).ok()
}

/// The input that a morph output goes on from when nobody asks for a time.
fn shown(map: &[i32], output: usize) -> Option<usize> {
    if map.is_empty() {
        return Some(output + 1);
    }
    usize::try_from(*map.get(output + 1)?).ok()
}

/// Which of `count` steps are next to `part`, and how far it is from the first.
fn step_of(part: f32, count: usize, circular: bool) -> (usize, usize, f32) {
    let steps = if circular { count } else { count - 1 };
    let index = (part * steps as f32) as usize;
    let t = (part - index as f32 / steps as f32) / (1.0 / steps as f32);
    let next = if index + 1 == count { 0 } else { index + 1 };
    (index, if circular { next } else { index + 1 }, t)
}

fn part_of(value: f32, [low, high]: [f32; 2]) -> f32 {
    let value = if value < low {
        low
    } else if value > high {
        high
    } else {
        value
    };
    if low == high {
        0.0
    } else {
        (value - low) / (high - low)
    }
}

impl<'a> Walk<'a> {
    /// How long ago an animation started. 0 where that makes no sense.
    pub fn offset(&mut self, id: NodeId, output: usize, at: f32) -> f32 {
        self.visit(id, 0.0, |walk, node| {
            let link = match &node.kind {
                NodeKind::AnimSource(own) => return walk.clip_offset(id, own),
                NodeKind::BlendGraph(_) => node.inside(output),
                NodeKind::StateMachine(_) => match walk.through(id, node, output) {
                    Some(Through::State(link)) => Some(link),
                    _ => None,
                },
                NodeKind::Selection(own) => walk.selected(id, node, own, output, at),
                NodeKind::TimeClamp(_) => node.link(2),
                NodeKind::TimeSelect(_) => node.link(output + 1),
                NodeKind::TimeShift(_) => node.link(output + 2),
                kind if hands_on(kind) => node.link(0),
                _ => None,
            };
            link.map_or(0.0, |(id, output)| walk.offset(id, output, at))
        })
    }

    /// Below 0 where that makes no sense.
    pub fn duration(&mut self, id: NodeId, output: usize, at: f32) -> f32 {
        self.visit(id, -1.0, |walk, node| {
            let link = match &node.kind {
                NodeKind::AnimSource(own) => return walk.clip_duration(id, own),
                NodeKind::Blend(own) => {
                    let lock = walk.lock(id);
                    return if !own.locked || !walk.can_lock(id) {
                        -1.0
                    } else if lock.durations.iter().any(|&duration| duration < 0.0) {
                        1.0
                    } else {
                        lock.duration()
                    };
                }
                NodeKind::BlendGraph(_) => match node.inside(output) {
                    None => return 0.0,
                    link => link,
                },
                NodeKind::Selection(own) => walk.selected(id, node, own, output, at),
                NodeKind::TimeClamp(own) => return walk.clamped_duration(node, own, at),
                NodeKind::TimeShift(own) => {
                    let Some(link) = node.link(output + 2) else {
                        return -1.0;
                    };
                    let (at, scale) = walk.shifted(id, node, own.relative, link, at);
                    let duration = walk.duration(link.0, link.1, at);
                    return if duration < 0.0 {
                        -1.0
                    } else {
                        duration * scale
                    };
                }
                kind if hands_on(kind) => node.link(0),
                _ => None,
            };
            link.map_or(-1.0, |(id, output)| walk.duration(id, output, at))
        })
    }

    /// Whether an animation started over in the `step` before `at`.
    pub fn looped(&mut self, id: NodeId, output: usize, at: f32, step: f32) -> bool {
        self.visit(id, false, |walk, node| {
            let link = match &node.kind {
                NodeKind::AnimSource(own) => return walk.clip_looped(id, own, at, step),
                NodeKind::Blend(own) => {
                    let Some(between) = walk.between(id, node, own, output, at) else {
                        return false;
                    };
                    // The second input is asked for the output of the first. The original does so too.
                    match between.links {
                        [Some(from), Some(to)] if between.t >= 0.5 => Some((to.0, from.1)),
                        [Some(from), _] => Some(from),
                        [None, to] => to.map(|(id, _)| (id, 0)),
                    }
                }
                NodeKind::BlendGraph(_) => node.inside(output),
                NodeKind::BlendSelection(own) => walk
                    .switched(id, own)
                    .and_then(|(from, to, t)| node.link(if t <= 0.5 { from? } else { to? }))
                    .map(|(id, _)| (id, output)),
                NodeKind::Selection(own) => walk
                    .selected(id, node, own, output, at)
                    .map(|(id, _)| (id, output)),
                NodeKind::StateMachine(_) => match walk.state.machines.get(&id) {
                    Some(own) => own.state().map(|state| (state, output)),
                    None => None,
                },
                NodeKind::TimeClamp(_) | NodeKind::TimeShift(_) => {
                    let output = match &node.kind {
                        NodeKind::TimeClamp(_) => 0,
                        _ => output,
                    };
                    let timed = walk.timed(id, node, output, at, step);
                    return timed.is_some_and(|timed| {
                        let (id, output) = timed.link;
                        walk.looped(id, output, timed.at, timed.step)
                    });
                }
                kind if hands_on(kind) => node.link(0),
                _ => None,
            };
            link.is_some_and(|(id, output)| walk.looped(id, output, at, step))
        })
    }

    /// For nodes that change the time, the input that an output goes on from. Extra outputs follow the pose.
    pub fn timed(
        &mut self,
        id: NodeId,
        node: &'a Node,
        output: usize,
        at: f32,
        step: f32,
    ) -> Option<Timed> {
        let moved = |link, at, step| Some(Timed { link, at, step });
        match &node.kind {
            NodeKind::TimeShift(own) => {
                let link = node.link(output + 2)?;
                let edge = node.common.inputs.get(output + 2)?;
                let pose = match edge.kind {
                    crate::graph::EdgeKind::Pose => link,
                    _ => node.link(2)?,
                };
                let (at, scale) = self.shifted(id, node, own.relative, pose, at);
                moved(link, at, step * scale)
            }
            NodeKind::TimeClamp(own) => {
                let (pose, link) = (node.link(2)?, node.link(output + 2)?);
                let now = self.clamped(node, own, pose, at);
                let step = match step == 0.0 {
                    true => 0.0,
                    false => now - self.clamped(node, own, pose, at - step),
                };
                moved(link, now, step)
            }
            NodeKind::TimeSelect(own) => {
                let link = node.link(output + 1)?;
                let mut position = match node.link(0) {
                    Some((id, output)) => self.number(id, output, at),
                    None => 0.0,
                };
                if own.relative {
                    position = clamp(0.0, position, 1.0);
                    let duration = self.duration(link.0, link.1, position);
                    position = if duration >= 0.0 {
                        position * duration
                    } else {
                        0.0
                    };
                }
                moved(link, position + self.offset(link.0, link.1, at), step)
            }
            _ => None,
        }
    }

    /// The time for the input of a time shift, and how much faster it goes there.
    fn shifted(
        &mut self,
        id: NodeId,
        node: &Node,
        relative: bool,
        (pose, output): Link,
        at: f32,
    ) -> (f32, f32) {
        let mut scale = 1.0;
        if let Some((id, output)) = node.link(0) {
            scale = self.number(id, output, at);
            if scale < 0.0 {
                scale = 0.0;
            }
        }
        let mut offset = 0.0;
        if let Some((id, output)) = node.link(1) {
            offset = self.number(id, output, at);
            if relative {
                offset = clamp(0.0, offset, 1.0);
            }
        }
        let start = self.offset(pose, output, at);
        let shift = self.state.shifts.entry(id).or_default();
        if let Some(last) = shift.scale.filter(|&last| last != scale) {
            let before = ((at + shift.offset) - start) * last;
            shift.offset = if scale == 0.0 {
                0.0
            } else {
                before / scale + start - at
            };
        }
        shift.scale = Some(scale);
        let own = at + shift.offset - start;
        if relative {
            let duration = self.duration(pose, output, own);
            if duration > 0.0 {
                offset *= duration;
            }
        }
        (own * scale + offset + start, scale)
    }

    /// Between which times the input of a time clamp stays.
    fn clamps(&mut self, node: &Node, at: f32) -> [f32; 2] {
        let mut value = |input, default| match node.link(input) {
            Some((id, output)) => self.number(id, output, at),
            None => default,
        };
        let (low, high) = (value(0, 0.0), value(1, 1.0));
        if low <= high { [low, high] } else { [low, low] }
    }

    fn clamped(&mut self, node: &Node, own: &TimeClamp, (id, output): Link, at: f32) -> f32 {
        let [mut low, mut high] = self.clamps(node, at);
        let start = self.offset(id, output, at);
        if own.relative {
            let duration = self.duration(id, output, at);
            if duration > 0.0 {
                low *= duration;
                high *= duration;
            }
        }
        clamp(low, at - start, high) + start
    }

    fn clamped_duration(&mut self, node: &Node, own: &TimeClamp, at: f32) -> f32 {
        let Some((id, output)) = node.link(2) else {
            return -1.0;
        };
        let [low, high] = self.clamps(node, at);
        if !own.relative {
            return high - low;
        }
        match self.duration(id, output, at) {
            duration if duration > 0.0 => high * duration - low * duration,
            _ => -1.0,
        }
    }

    pub fn activate_shift(&mut self, id: NodeId) {
        self.state.shifts.insert(id, Shift::default());
    }

    fn lock(&self, id: NodeId) -> Lock {
        self.state.locks.get(&id).copied().unwrap_or_default()
    }

    fn can_lock(&self, id: NodeId) -> bool {
        let durations = self.bound.durations.get(&id);
        durations.is_some_and(|all| all.iter().all(|&duration| duration >= 0.0))
    }

    pub fn between(
        &mut self,
        id: NodeId,
        node: &Node,
        own: &Blend,
        output: usize,
        at: f32,
    ) -> Option<Between> {
        let (from, choice) = node.link(0)?;
        let count = usize::try_from(own.poses).ok().filter(|&count| count > 0)?;
        let (inputs, t) = if count == 1 {
            ([0, 0], 0.0)
        } else {
            let range = self.range(from, choice).unwrap_or([0.0, 1.0]);
            let value = match own.choose_once {
                true => self.state.chosen.get(&id).copied().unwrap_or(-1.0),
                false => self.number(from, choice, at),
            };
            let part = part_of(value, range);
            if part == 0.0 {
                ([0, 1], 0.0)
            } else if part == 1.0 {
                match own.circular {
                    true => ([count - 1, 0], 1.0),
                    false => ([count - 2, count - 1], 1.0),
                }
            } else {
                let (from, to, t) = step_of(part, count, own.circular);
                ([from, to], t)
            }
        };
        Some(self.make_between(id, node, own, output, inputs, t))
    }

    fn make_between(
        &self,
        id: NodeId,
        node: &Node,
        own: &Blend,
        output: usize,
        inputs: [usize; 2],
        t: f32,
    ) -> Between {
        let inputs = inputs.map(|index| mapped(node, &own.map, index, output));
        let known = self.bound.durations.get(&id);
        let duration = |input: Option<usize>| Some(*known?.get(input?.checked_sub(1)?)?);
        Between {
            t,
            links: inputs.map(|input| node.link(input?)),
            durations: inputs.map(|input| duration(input).unwrap_or(-1.0)),
            locked: own.locked && self.can_lock(id),
        }
    }

    pub fn between_all(&mut self, node: &Node, at: f32) -> Option<([Option<Link>; 2], f32)> {
        let (id, output) = node.link(0)?;
        let range = self.range(id, output).unwrap_or([0.0, 1.0]);
        let part = part_of(self.number(id, output, at), range);
        let count = node.common.inputs.len() - 1;
        let (from, to, t) = if part == 0.0 || count < 2 {
            (0, 1, 0.0)
        } else if part == 1.0 {
            (count - 2, count - 1, 1.0)
        } else {
            step_of(part, count, false)
        };
        Some(([node.link(from + 1), node.link(to + 1)], t))
    }

    /// The times for both inputs. They are as far in one as in the other if they go in step.
    pub fn lock_times(&mut self, id: NodeId, between: &Between, at: f32) -> [f32; 2] {
        let [Some(from), Some(to)] = between.links else {
            return [at; 2];
        };
        if !between.locked {
            return [at; 2];
        }
        let starts = [from, to].map(|(id, output)| self.offset(id, output, at));
        let position = self.follow(id, between, at);
        [0, 1].map(|i| starts[i] + position * between.durations[i])
    }

    /// The same for movement, with how far the time goes on in each. The original leaves out here when they started.
    pub fn lock_steps(
        &mut self,
        id: NodeId,
        between: &Between,
        at: f32,
        step: f32,
    ) -> [[f32; 2]; 2] {
        if !between.locked || between.links.iter().any(Option::is_none) {
            return [[at, step]; 2];
        }
        let lock = self.lock(id);
        let before = ((at - step) - lock.offset) / lock.duration();
        let position = self.follow(id, between, at);
        between
            .durations
            .map(|duration| [position * duration, (position - before) * duration])
    }

    /// How many rounds went by, and no jump when that changes with the blend.
    fn follow(&mut self, id: NodeId, between: &Between, at: f32) -> f32 {
        let lock = self.state.locks.entry(id).or_default();
        let position = (at - lock.offset) / lock.duration();
        if between.t != lock.t {
            let [from, to] = between.durations;
            let duration = from + between.t * (to - from);
            lock.offset = -(position * duration - at);
        }
        position
    }

    pub fn keep_lock(&mut self, id: NodeId, between: &Between, durations: bool) {
        let lock = self.state.locks.entry(id).or_default();
        lock.t = between.t;
        if durations {
            lock.durations = between.durations;
        }
    }

    pub fn activate_blend(&mut self, id: NodeId, node: &'a Node, at: f32) {
        self.state.locks.entry(id).or_default().offset = at;
        let Some((from, output)) = self.choice(id, node) else {
            return;
        };
        self.activate_parameters(from, output, at);
        let value = self.number(from, output, at);
        self.state.chosen.insert(id, value);
    }

    /// Where the number comes from that a blend goes by. Looks through the container the blend is in.
    fn choice(&self, id: NodeId, node: &Node) -> Option<Link> {
        let link = node.link(0)?;
        if self.bound.parents.get(&id) == Some(&link.0) {
            return self.graph.nodes.get(&link.0)?.link(link.1);
        }
        Some(link)
    }

    pub fn selected(
        &mut self,
        id: NodeId,
        node: &Node,
        own: &Selection,
        output: usize,
        at: f32,
    ) -> Option<Link> {
        node.link(self.selected_input(id, node, own, output, at)?)
    }

    fn selected_input(
        &mut self,
        id: NodeId,
        node: &Node,
        own: &Selection,
        output: usize,
        at: f32,
    ) -> Option<usize> {
        let (from, choice) = node.link(0)?;
        let [low, high] = self.wide_range(from, choice);
        let known = self.state.chosen.get(&id).copied();
        let value = known.filter(|_| own.choose_once).unwrap_or_else(|| {
            let value = self.number(from, choice, at);
            self.state.chosen.insert(id, value);
            value
        });
        let (value, whole) = (clamp(low, value, high) - low, high - low);
        let count = own.poses as f32;
        let index = if whole == (own.poses - 1) as f32 {
            value.floor()
        } else {
            (value / whole * count).floor().min(count - 1.0)
        };
        if index < 0.0 || index.is_nan() {
            return None;
        }
        mapped(node, &own.map, index as usize, output)
    }

    fn wide_range(&mut self, id: NodeId, output: usize) -> [f32; 2] {
        let range = self.range(id, output);
        range
            .filter(|[low, high]| low != high)
            .unwrap_or([0.0, 1.0])
    }

    /// A new choice, if possible another one than before.
    pub fn activate_selection(&mut self, id: NodeId, node: &'a Node, own: &Selection, at: f32) {
        if !own.choose_once {
            return;
        }
        let Some((from, output)) = self.choice(id, node) else {
            return;
        };
        let before = self.selected_input(id, node, own, 0, at);
        self.activate_parameters(from, output, at);
        for _ in 0..4 {
            let value = self.number(from, output, at);
            self.state.chosen.insert(id, value);
            if self.selected_input(id, node, own, 0, at) != before {
                break;
            }
        }
    }

    /// Everything an output could come from.
    pub fn choices(&self, node: &Node, output: usize) -> Vec<Option<Link>> {
        let (NodeKind::Blend(Blend { map, poses, .. })
        | NodeKind::Selection(Selection { map, poses, .. })) = &node.kind
        else {
            return Vec::new();
        };
        let poses = 0..usize::try_from(*poses).unwrap_or(0);
        let inputs = poses.map(|index| mapped(node, map, index, output));
        inputs.map(|input| node.link(input?)).collect()
    }

    /// The input for nodes that only choose by the number they get.
    pub fn picked_input(&mut self, node: &Node, at: f32) -> Option<usize> {
        let (id, output) = node.link(0)?;
        let [low, high] = self.wide_range(id, output);
        let value = clamp(low, self.number(id, output, at), high) - low;
        let (whole, count) = (high - low, node.common.inputs.len());
        if whole == count as f32 - 2.0 {
            return Some(value.floor() as usize + 1);
        }
        let index = ((count as f32 - 1.0) * (value / whole) + 1.0).floor() as usize;
        Some(index.min(count - 1))
    }

    pub fn advance_switch(
        &mut self,
        id: NodeId,
        node: &Node,
        own: &BlendSelection,
        at: f32,
        step: f32,
    ) {
        let Some(chosen) = self.picked_input(node, at) else {
            return;
        };
        let switch = self.state.switches.entry(id).or_default();
        if switch.blending {
            switch.left -= step;
        }
        if switch.to == Some(chosen) {
            if switch.blending && switch.left <= 0.0 {
                (switch.from, switch.left, switch.blending) = (None, 0.0, false);
            }
            return;
        }
        if switch.blending {
            let rest = switch.left / own.duration;
            if rest > 0.5 {
                switch.from = switch.to;
                switch.left = (1.0 - rest.min(1.0)) * own.duration;
            }
        } else {
            switch.from = switch.to;
            switch.blending = switch.from.is_some();
            switch.left = if switch.blending { own.duration } else { 0.0 };
        }
        switch.to = Some(chosen);
    }

    /// The inputs a blend selection is between, and how far it is from the first.
    pub fn switched(
        &self,
        id: NodeId,
        own: &BlendSelection,
    ) -> Option<(Option<usize>, Option<usize>, f32)> {
        let switch = self.state.switches.get(&id)?;
        let t = match switch.blending {
            true => clamp(0.0, 1.0 - switch.left / own.duration, 1.0),
            false => 1.0,
        };
        Some((switch.from, switch.to, t))
    }

    /// The input that gives the names and number of morphs.
    pub fn morph_input(&mut self, id: NodeId, node: &'a Node, output: usize) -> Option<Link> {
        match &node.kind {
            NodeKind::Blend(own) => node.link(shown(&own.map, output)?),
            NodeKind::Selection(own) => node.link(shown(&own.map, output)?),
            NodeKind::BlendGraph(_) => node.inside(output),
            NodeKind::StateMachine(_) => match self.through(id, node, output)? {
                Through::State(link) | Through::Inside(link) => Some(link),
                Through::Transition(transition, external) => {
                    self.transition_link(transition, external, false)
                }
            },
            NodeKind::TimeShift(_) | NodeKind::TimeClamp(_) => node.link(output + 2),
            NodeKind::TimeSelect(_) => node.link(output + 1),
            _ => node.link(node.passes(output)?),
        }
    }
}

/// Nodes with one pose that they change.
pub fn hands_on(kind: &NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::AimAtIk(_)
            | NodeKind::ConstantVelocity(_)
            | NodeKind::LodProtect(_)
            | NodeKind::Mirror(_)
            | NodeKind::OrientMatch(_)
            | NodeKind::OrientTowards(_)
            | NodeKind::PositionIk(_)
            | NodeKind::TwoBoneIk(_)
    )
}
