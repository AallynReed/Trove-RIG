use super::machine::Through;
use super::{Random, Walk, clamp};
use crate::graph::{
    CustomRemap, EdgeKind, LinearRemap, Node, NodeId, NodeKind, Parameter as Settings,
    ParameterKind, Parameters, Remap,
};
use crate::mask::Mask;

/// Added to timers that count in whole numbers, so that the first one lasts as long as the others.
const ALMOST_ONE: f32 = 0.999999;

/// The value of a parameter.
#[derive(Clone, Copy, Debug)]
pub struct Parameter {
    value: f32,
    pub target: f32,
    /// When `value` was found.
    known: Option<f32>,
    speed: f32,
    activated: f32,
    /// Where a timer counts down from.
    timer: f32,
}

impl Parameter {
    fn new(settings: &Settings) -> Self {
        Self {
            value: settings.default,
            target: settings.default,
            known: None,
            speed: 0.0,
            activated: 0.0,
            timer: 0.0,
        }
    }

    pub fn set(&mut self, value: f32) {
        (self.value, self.target, self.known) = (value, value, None);
    }

    fn activate(&mut self, settings: &Settings, whole: bool, at: f32, random: &mut Random) {
        let (low, high) = (settings.random_low, settings.high);
        self.activated = at;
        self.speed = 0.0;
        self.timer = match low == high {
            true => high,
            false => clamp(low, low + (high - low) * random.unit(), high),
        };
        if whole {
            self.timer += ALMOST_ONE;
        }
    }

    fn count(&mut self, settings: &Settings, high: f32, now: f32) {
        let low = settings.low;
        let mut value = self.timer - (now - self.activated);
        if value < low {
            value = match settings.cyclic {
                true => high - (low - value) % (high - low),
                false => low,
            };
        } else if value > high {
            value = match settings.cyclic {
                true => low + (value - high) % (high - low),
                false => high,
            };
        }
        self.target = clamp(low, value, high);
    }

    /// Goes towards the target. Returns the new value and speed.
    fn approach(&self, settings: &Settings, high: f32, step: f32) -> (f32, f32) {
        let (low, range) = (settings.low, high - settings.low);
        let forwards = if step < 0.0 { -1.0 } else { 1.0 };
        let step = step.abs();
        let mut target = self.target;
        if settings.cyclic {
            let way = target - self.value;
            if way < 0.0 {
                let other = range + way;
                if other.abs() < way.abs() {
                    target = self.value + other;
                }
            } else {
                let other = range - way;
                if other.abs() < way.abs() {
                    target = self.value - other;
                }
            }
        }
        let way = target - self.value;
        let side = if way < 0.0 { -1.0 } else { 1.0 };
        let measurable = step > 0.0001;
        let mut speed = if measurable { way.abs() / step } else { 0.0 };
        if speed > settings.max_speed {
            speed = settings.max_speed;
        }
        let mut speed = speed * side;
        let mut value = self.value + speed * step * forwards;
        if settings.acceleration > 0.0 {
            let last = match (self.speed < 0.0) == (speed < 0.0) {
                true => self.speed,
                false => 0.0,
            };
            let side = if speed < 0.0 { -1.0 } else { 1.0 };
            let faster = speed.abs() - last.abs();
            if faster > 0.0 && measurable && faster / step > settings.acceleration {
                speed = last + settings.acceleration * side * step;
                value = self.value + speed * step;
            }
        }
        if settings.cyclic {
            value = (value - low + range) % range + low;
        }
        (clamp(low, value, high), speed)
    }

    fn sample(
        &mut self,
        settings: &Settings,
        whole: bool,
        [at, now, step]: [f32; 3],
        random: &mut Random,
    ) -> f32 {
        let (low, mut high) = (settings.low, settings.high);
        match settings.kind {
            ParameterKind::Random => {
                let mut value = (high - low) * random.unit();
                if whole {
                    value = (value + 0.5).floor();
                }
                self.target = clamp(low, value, high);
                return self.target;
            }
            ParameterKind::Timer => {
                if whole {
                    high += ALMOST_ONE;
                }
                self.count(settings, high, now);
            }
            ParameterKind::Value => {}
        }
        if self.value == self.target {
            (self.value, self.speed) = (clamp(low, self.value, high), 0.0);
        } else if settings.max_speed > 0.0 {
            if self.known == Some(at) {
                self.value = clamp(low, self.value, high);
                return self.value;
            }
            (self.value, self.speed) = self.approach(settings, high, step);
        } else {
            if whole {
                self.target = self.target.floor();
            }
            (self.value, self.speed) = (clamp(low, self.target, high), 0.0);
        }
        self.known = Some(at);
        self.value
    }
}

impl<'a> Walk<'a> {
    fn parameters(&mut self, id: NodeId, own: &Parameters) -> &mut Vec<Parameter> {
        let state = self.state.parameters.entry(id).or_default();
        let known = state.len().min(own.list.len());
        state.truncate(known);
        state.extend(own.list[known..].iter().map(Parameter::new));
        state
    }

    pub fn parameter(&mut self, id: NodeId, output: usize) -> Option<&mut Parameter> {
        let graph = self.graph;
        let NodeKind::Parameters(own) = &graph.nodes.get(&id)?.kind else {
            return None;
        };
        self.parameters(id, own).get_mut(output)
    }

    pub fn activate_list(&mut self, id: NodeId, own: &Parameters, at: f32) {
        let mut random = std::mem::take(&mut self.state.random);
        for (state, settings) in self.parameters(id, own).iter_mut().zip(&own.list) {
            state.activate(settings, own.whole || settings.whole, at, &mut random);
        }
        self.state.random = random;
    }

    /// Follows a number up to the parameters it comes from, and activates those.
    pub fn activate_parameters(&mut self, mut id: NodeId, mut output: usize, at: f32) {
        for _ in 0..super::DEEPEST {
            let graph = self.graph;
            let Some(node) = graph.nodes.get(&id) else {
                return;
            };
            if let NodeKind::Parameters(own) = &node.kind {
                return self.activate_list(id, own, at);
            }
            let Some(link) = node.link(output) else {
                return;
            };
            (id, output) = link;
        }
    }

    fn sample_parameter(&mut self, id: NodeId, own: &Parameters, output: usize, at: f32) -> f32 {
        let Some(settings) = own.list.get(output) else {
            return 0.0;
        };
        let mut random = std::mem::take(&mut self.state.random);
        let times = [at, self.state.time, self.state.step];
        let whole = own.whole || settings.whole;
        let parameter = &mut self.parameters(id, own)[output];
        let value = parameter.sample(settings, whole, times, &mut random);
        self.state.random = random;
        value
    }

    /// 0 where there is none.
    pub fn number(&mut self, id: NodeId, output: usize, at: f32) -> f32 {
        self.visit(id, 0.0, |walk, node| {
            let through = |walk: &mut Self, input| match node.link(input) {
                Some((id, output)) => walk.number(id, output, at),
                None => 0.0,
            };
            let link = match &node.kind {
                NodeKind::AnimSource(own) => return walk.clip_number(id, own, output, at),
                NodeKind::Parameters(own) => return walk.sample_parameter(id, own, output, at),
                NodeKind::ClampValue(own) => {
                    let value = through(walk, output);
                    return match own.low <= own.high {
                        true => clamp(own.low, value, own.high),
                        false => value,
                    };
                }
                NodeKind::LinearEquation(own) => {
                    return own.factor * through(walk, output) + own.offset;
                }
                NodeKind::LinearRemap(own) => {
                    let Some((id, output)) = node.link(output) else {
                        return 0.0;
                    };
                    let value = walk.number(id, output, at);
                    let [low, high] = walk.range(id, output).unwrap_or([0.0, 1.0]);
                    return own.apply((value - low) / (high - low));
                }
                NodeKind::CustomRemap(own) => return own.apply(through(walk, output)),
                NodeKind::Blend(own) => {
                    let Some(between) = walk.between(id, node, own, output, at) else {
                        return 0.0;
                    };
                    let times = walk.lock_times(id, &between, at);
                    // The original gives 1 for everything between two inputs.
                    return walk.mix_numbers(between.links, times, between.t);
                }
                NodeKind::BlendSelection(own) => {
                    let Some((from, to, t)) = walk.switched(id, own) else {
                        return 0.0;
                    };
                    let links = [from, to].map(|input| node.link(input?));
                    return walk.mix_numbers(links, [at; 2], t);
                }
                NodeKind::Selection(own) => walk.selected(id, node, own, output, at),
                NodeKind::BlendGraph(_) => node.inside(output),
                NodeKind::StateMachine(_) => match walk.through(id, node, output) {
                    Some(Through::State(link) | Through::Inside(link)) => Some(link),
                    Some(Through::Transition(transition, external)) => {
                        let Some(ends) = walk.ends(transition, external) else {
                            return 0.0;
                        };
                        return walk.mix_numbers(ends.links, [at; 2], ends.t);
                    }
                    None => None,
                },
                NodeKind::TimeClamp(_) | NodeKind::TimeSelect(_) | NodeKind::TimeShift(_) => {
                    let Some(timed) = walk.timed(id, node, output, at, 0.0) else {
                        return 0.0;
                    };
                    return walk.number(timed.link.0, timed.link.1, timed.at);
                }
                _ => node.passes(output).and_then(|input| node.link(input)),
            };
            link.map_or(0.0, |(id, output)| walk.number(id, output, at))
        })
    }

    fn mix_numbers(&mut self, links: [Option<super::Link>; 2], at: [f32; 2], t: f32) -> f32 {
        let mut value = |i: usize| match links[i] {
            Some((id, output)) => self.number(id, output, at[i]),
            None => 0.0,
        };
        if t <= 0.0 {
            value(0)
        } else if t >= 1.0 {
            value(1)
        } else {
            let from = value(0);
            from * (1.0 - t) + value(1) * t
        }
    }

    /// What a number can be, if that is known.
    pub fn range(&mut self, id: NodeId, output: usize) -> Option<[f32; 2]> {
        self.visit(id, None, |walk, node| match &node.kind {
            NodeKind::Parameters(own) => {
                let own = own.list.get(output)?;
                Some([own.low, own.high])
            }
            NodeKind::ClampValue(own) => (own.low <= own.high).then_some([own.low, own.high]),
            NodeKind::LinearEquation(own) => {
                let (id, output) = node.link(output)?;
                let ends = walk.range(id, output)?;
                let [low, high] = ends.map(|end| own.factor * end + own.offset);
                Some(if low <= high {
                    [low, high]
                } else {
                    [high, low]
                })
            }
            NodeKind::LinearRemap(_) => node.link(output).map(|_| [0.0, 1.0]),
            NodeKind::CustomRemap(own) => {
                let (id, output) = node.link(output)?;
                if own.sorted.is_empty() {
                    return walk.range(id, output);
                }
                Some(match own.kind {
                    Remap::WithFallback => [own.low.min(own.fallback), own.high.max(own.fallback)],
                    _ => [own.low, own.high],
                })
            }
            NodeKind::Blend(_) | NodeKind::Selection(_) => {
                // The original only ever looks at the first of its inputs.
                let (id, output) = node.link(1)?;
                let mut inputs = node.common.inputs.iter();
                if !inputs.any(|edge| edge.kind == EdgeKind::Number) {
                    return None;
                }
                let [low, high] = walk.range(id, output).unwrap_or([-1.0; 2]);
                Some([low.min(0.0), high.max(1.0)])
            }
            NodeKind::BlendGraph(_) | NodeKind::StateMachine(_) => {
                let (id, output) = node.inside(output)?;
                walk.range(id, output)
            }
            _ => None,
        })
    }

    pub fn morphs(&mut self, id: NodeId, output: usize, at: f32) -> Option<Vec<f32>> {
        self.visit(id, None, |walk, node| {
            let (id, output) = match &node.kind {
                NodeKind::AnimSource(own) => return walk.clip_morphs(id, own, output, at),
                NodeKind::Blend(own) => {
                    let between = walk.between(id, node, own, output, at)?;
                    let times = walk.lock_times(id, &between, at);
                    return walk.mix_morphs(between.links, times, between.t);
                }
                NodeKind::BlendSelection(own) => {
                    let (from, to, t) = walk.switched(id, own)?;
                    let links = [from, to].map(|input| node.link(input?));
                    return walk.mix_morphs(links, [at; 2], t);
                }
                NodeKind::Selection(own) => walk.selected(id, node, own, output, at)?,
                NodeKind::BlendGraph(_) => node.inside(output)?,
                NodeKind::StateMachine(_) => match walk.through(id, node, output)? {
                    Through::State(link) | Through::Inside(link) => link,
                    Through::Transition(transition, external) => {
                        let ends = walk.ends(transition, external)?;
                        return walk.mix_morphs(ends.links, [at; 2], ends.t);
                    }
                },
                NodeKind::TimeClamp(_) | NodeKind::TimeSelect(_) | NodeKind::TimeShift(_) => {
                    let timed = walk.timed(id, node, output, at, 0.0)?;
                    return walk.morphs(timed.link.0, timed.link.1, timed.at);
                }
                _ => node.link(node.passes(output)?)?,
            };
            walk.morphs(id, output, at)
        })
    }

    fn mix_morphs(
        &mut self,
        links: [Option<super::Link>; 2],
        at: [f32; 2],
        t: f32,
    ) -> Option<Vec<f32>> {
        let mut morphs = |i: usize| {
            let (id, output) = links[i]?;
            self.morphs(id, output, at[i])
        };
        if t <= 0.0 || links[1].is_none() {
            return morphs(0);
        }
        if t >= 1.0 || links[0].is_none() {
            return morphs(1);
        }
        let (from, to) = (morphs(0)?, morphs(1)?);
        if from.len() != to.len() {
            return None;
        }
        let pairs = from.iter().zip(&to);
        Some(pairs.map(|(from, to)| to * t + from * (1.0 - t)).collect())
    }

    /// The tracks behind the numbers of `morphs`.
    pub fn morph_names(&mut self, id: NodeId, output: usize) -> Option<Vec<Option<&'a str>>> {
        self.visit(id, None, |walk, node| {
            if let NodeKind::AnimSource(_) = &node.kind {
                let bound: &'a super::Bound = walk.bound;
                return bound.clips.get(&id)?.morph_names(output);
            }
            let (id, output) = walk.morph_input(id, node, output)?;
            walk.morph_names(id, output)
        })
    }

    pub fn mask(&mut self, id: NodeId, output: usize) -> Option<Mask> {
        self.visit(id, None, |walk, node: &Node| {
            let mut from = |(id, output)| walk.mask(id, output);
            match &node.kind {
                NodeKind::BlendGraph(_) => from(node.inside(output)?),
                NodeKind::MaskInvert(_) => {
                    let mut mask = from(node.link(output)?)?;
                    mask.invert();
                    Some(mask)
                }
                NodeKind::MaskSource(_) => walk.bound.masks.get(&id).cloned(),
                NodeKind::MaskUnion(_) => match (node.link(0), node.link(1)) {
                    (Some(one), Some(other)) => {
                        let (mut mask, other) = (from(one)?, from(other)?);
                        for (i, weight) in mask.weights.iter_mut().enumerate() {
                            let any = *weight != 0.0 || other.get(i) != 0.0;
                            *weight = f32::from(any);
                        }
                        Some(mask)
                    }
                    (one, other) => from(one.or(other)?),
                },
                _ => None,
            }
        })
    }
}

impl LinearRemap {
    /// From 0 to 1, both ways.
    fn apply(&self, value: f32) -> f32 {
        let x = (clamp(0.0, value, 1.0) * 65535.0 + 0.5) as i32;
        match (self.points.first(), self.points.last()) {
            (Some(first), _) if x == 0 && first.x == 0 => return f32::from(first.y) / 65535.0,
            (_, Some(last)) if x == 65535 && last.x == 65535 => {
                return f32::from(last.y) / 65535.0;
            }
            _ => {}
        }
        let points = self.points.iter().map(|p| [i32::from(p.x), i32::from(p.y)]);
        let mut before = [0, 0];
        for next in points.chain([[65535, 65535]]) {
            if x <= next[0] {
                let [from, to] = [before, next];
                if from[0] == to[0] {
                    return from[1] as f32 / 65535.0;
                }
                let part = (x - from[0]) as f32 / (to[0] - from[0]) as f32;
                return (from[1] as f32 + part * (to[1] - from[1]) as f32) / 65535.0;
            }
            before = next;
        }
        1.0
    }
}

impl CustomRemap {
    fn apply(&self, value: f32) -> f32 {
        let points = &self.sorted;
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            return value;
        };
        let index = points.iter().rposition(|point| value >= point.x);
        let index = index.unwrap_or(0);
        let exact = points.iter().any(|point| value == point.x);
        match self.kind {
            Remap::Steps => points[index].y,
            Remap::Exact if exact => points[index].y,
            Remap::Exact => 0.0,
            Remap::WithFallback if exact => points[index].y,
            Remap::WithFallback => self.fallback,
            Remap::Smooth | Remap::WholeNumbers => {
                if value < first.x {
                    return first.y;
                }
                let Some(next) = points.get(index + 1).filter(|_| value < last.x) else {
                    return last.y;
                };
                let from = &points[index];
                let width = next.x - from.x;
                let part = if width < 0.00001 {
                    0.0
                } else {
                    (value - from.x) / width
                };
                let y = (1.0 - part) * from.y + part * next.y;
                let y = match from.y < next.y {
                    true => clamp(from.y, y, next.y),
                    false => clamp(next.y, y, from.y),
                };
                match self.kind {
                    Remap::WholeNumbers => y as i32 as f32,
                    _ => y,
                }
            }
        }
    }
}
