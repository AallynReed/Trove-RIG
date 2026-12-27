use super::machine::Through;
use super::times::hands_on;
use super::{Event, Walk, clamp};
use crate::graph::{EventRenamer, EventRule, NodeId, NodeKind};

/// An event source keeps at least this many events until somebody asks for them.
const ROOM: usize = 4;

#[derive(Clone, Copy, Debug)]
pub struct Found<'a> {
    pub time: f32,
    pub text: &'a str,
    pub from: NodeId,
    pub weight: f32,
}

impl Found<'_> {
    pub fn own(&self) -> Event {
        Event {
            time: self.time,
            text: self.text.to_owned(),
            from: self.from,
            weight: self.weight,
        }
    }
}

/// The events of an event source, by their numbers.
#[derive(Clone, Debug, Default)]
pub struct Queue {
    waiting: Vec<usize>,
    given: Vec<usize>,
    at: Option<f32>,
}

/// Puts the latest one last over and over, as the original does. That says who comes first at the same time.
fn sort(events: &mut [Found]) {
    for end in (1..events.len()).rev() {
        let mut latest = 0;
        for i in 1..=end {
            if events[i].time > events[latest].time {
                latest = i;
            }
        }
        events.swap(latest, end);
    }
}

fn scaled(mut events: Vec<Found>, by: f32) -> Vec<Found> {
    for event in &mut events {
        event.weight = clamp(0.0, event.weight * by, 1.0);
    }
    events
}

impl EventRenamer {
    fn pairs(&self) -> impl Iterator<Item = (&str, &str)> {
        let pairs = self.renames.as_chunks::<2>().0.iter();
        pairs.filter_map(|pair| Some((pair[0].as_deref()?, pair[1].as_deref()?)))
    }
}

impl<'a> Walk<'a> {
    pub fn trigger(&mut self, id: NodeId, event: &str) -> bool {
        self.visit(id, false, |walk, node| {
            let NodeKind::EventSource(own) = &node.kind else {
                return false;
            };
            let fits = |name: &Option<String>| {
                let name = name.as_ref();
                name.is_some_and(|name| name.eq_ignore_ascii_case(event))
            };
            let Some(index) = own.events.iter().position(fits) else {
                return false;
            };
            let queue = walk.state.queues.entry(id).or_default();
            if queue.waiting.len() >= own.events.len().max(ROOM) {
                queue.waiting.remove(0);
            }
            queue.waiting.push(index);
            true
        })
    }

    /// The events in the `step` before `at`. `None` if there is nothing that could have any.
    pub fn events(
        &mut self,
        id: NodeId,
        output: usize,
        at: f32,
        step: f32,
    ) -> Option<Vec<Found<'a>>> {
        self.visit(id, None, |walk, node| {
            let (id, output) = match &node.kind {
                NodeKind::AnimSource(own) => {
                    return walk.clip_events(id, node, own, output, at, step);
                }
                NodeKind::Blend(own) => {
                    let between = walk.between(id, node, own, output, at)?;
                    let times = walk.lock_times(id, &between, at);
                    match between.links {
                        [Some(from), Some(to)] if between.t > 0.0 && between.t < 1.0 => {
                            let from = walk.events(from.0, from.1, times[0], step)?;
                            let to = walk.events(to.0, to.1, times[1], step)?;
                            let mut events = scaled(from, 1.0 - between.t);
                            events.extend(scaled(to, between.t));
                            sort(&mut events);
                            return Some(events);
                        }
                        [Some(_), Some(to)] if between.t >= 1.0 => {
                            return walk.events(to.0, to.1, times[1], step);
                        }
                        [Some(from), Some(_)] => {
                            return walk.events(from.0, from.1, times[0], step);
                        }
                        [from, to] => from.or(to)?,
                    }
                }
                NodeKind::BlendGraph(_) => match node.inside(output) {
                    Some(link) => link,
                    None => return Some(Vec::new()),
                },
                NodeKind::EventMixer(_) => {
                    let mut events = Vec::new();
                    for input in 0..node.common.inputs.len() {
                        if let Some((id, output)) = node.link(input) {
                            events.extend(walk.events(id, output, at, step)?);
                        }
                    }
                    sort(&mut events);
                    return Some(events);
                }
                NodeKind::EventRenamer(own) => {
                    let Some((id, output)) = node.link(0) else {
                        return Some(Vec::new());
                    };
                    let mut events = walk.events(id, output, at, step)?;
                    for event in &mut events {
                        if let Some((_, new)) = own.pairs().find(|(old, _)| *old == event.text) {
                            event.text = new;
                        }
                    }
                    return Some(events);
                }
                NodeKind::EventSelection(_) => node.link(walk.picked_input(node, at)?)?,
                NodeKind::EventSource(own) => {
                    let queue = walk.state.queues.entry(id).or_default();
                    if queue.at != Some(at) {
                        queue.given = std::mem::take(&mut queue.waiting);
                        queue.at = Some(at);
                    }
                    let texts = queue.given.iter().map(|&i| own.events.get(i)?.as_deref());
                    let events = texts.flatten().map(|text| Found {
                        time: at,
                        text,
                        from: id,
                        weight: 1.0,
                    });
                    return Some(events.collect());
                }
                NodeKind::Selection(own) => walk.selected(id, node, own, output, at)?,
                NodeKind::StateMachine(_) => match walk.through(id, node, output)? {
                    Through::State(link) | Through::Inside(link) => link,
                    Through::Transition(transition, external) => {
                        return walk.transition_events(transition, external, at, step);
                    }
                },
                NodeKind::TimeClamp(_) | NodeKind::TimeSelect(_) | NodeKind::TimeShift(_) => {
                    let timed = walk.timed(id, node, output, at, step)?;
                    return walk.events(timed.link.0, timed.link.1, timed.at, timed.step);
                }
                _ => node.link(node.passes(output)?)?,
            };
            walk.events(id, output, at, step)
        })
    }

    fn transition_events(
        &mut self,
        id: crate::graph::TransitionId,
        external: usize,
        at: f32,
        step: f32,
    ) -> Option<Vec<Found<'a>>> {
        let ends = self.ends(id, external)?;
        let [from, to] = ends.links;
        let both = match ends.events {
            EventRule::Both => true,
            EventRule::Nearest => ends.duration == 0.0,
            _ => false,
        };
        if both {
            let from = from.and_then(|(id, output)| self.events(id, output, at, step))?;
            let to = to.and_then(|(id, output)| self.events(id, output, at, step))?;
            let weights = match ends.events {
                EventRule::Both => [1.0 - ends.t, ends.t],
                _ => [1.0; 2],
            };
            let mut events = scaled(from, weights[0]);
            events.extend(scaled(to, weights[1]));
            return Some(events);
        }
        let start = match ends.events {
            EventRule::Start => true,
            EventRule::End => false,
            _ => ends.t <= 0.5,
        };
        let (id, output) = if start { from } else { to }?;
        self.events(id, output, at, step)
    }

    /// The last time an event happened and the next time it will.
    pub fn span(&mut self, id: NodeId, output: usize, at: f32, text: &str) -> Option<[f32; 2]> {
        self.visit(id, None, |walk, node| {
            let (id, output) = match &node.kind {
                NodeKind::AnimSource(own) => return walk.clip_span(id, own, output, at, text),
                NodeKind::BlendGraph(_) => node.inside(output)?,
                NodeKind::EventMixer(_) => {
                    let inputs = 0..node.common.inputs.len();
                    let spans = inputs.filter_map(|input| {
                        let (id, output) = node.link(input)?;
                        walk.span(id, output, at, text)
                    });
                    return spans.reduce(|a, b| [a[0].max(b[0]), a[1].min(b[1])]);
                }
                NodeKind::EventRenamer(own) => {
                    let (id, output) = node.link(0)?;
                    let old = own.pairs().find(|(_, new)| *new == text);
                    return walk.span(id, output, at, old.map_or(text, |(old, _)| old));
                }
                NodeKind::Selection(own) => walk.selected(id, node, own, output, at)?,
                NodeKind::StateMachine(_) => match walk.through(id, node, output)? {
                    Through::State(link) | Through::Inside(link) => link,
                    Through::Transition(transition, external) => {
                        let ends = walk.ends(transition, external)?;
                        ends.links[usize::from(ends.t > 0.5)]?
                    }
                },
                NodeKind::TimeClamp(_) | NodeKind::TimeSelect(_) | NodeKind::TimeShift(_) => {
                    let timed = walk.timed(id, node, output, at, 0.0)?;
                    return walk.span(timed.link.0, timed.link.1, timed.at, text);
                }
                kind if hands_on(kind) => node.link(output)?,
                _ => node.link(node.passes(output)?)?,
            };
            walk.span(id, output, at, text)
        })
    }

    /// Everything that could ever happen, each once.
    pub fn all_events(&mut self, id: NodeId, output: usize) -> Vec<&'a str> {
        let mut all = self.visit(id, Vec::new(), |walk, node| {
            let inputs = 0..node.common.inputs.len();
            let links: Vec<_> = match &node.kind {
                NodeKind::AnimSource(own) => return walk.clip_texts(id, own, output),
                NodeKind::EventSource(own) => {
                    return own
                        .events
                        .iter()
                        .filter_map(|text| text.as_deref())
                        .collect();
                }
                NodeKind::EventRenamer(own) => {
                    let link = node.link(0);
                    let texts = link.map_or(Vec::new(), |(id, output)| walk.all_events(id, output));
                    let renamed = texts.into_iter().map(|text| {
                        let new = own.pairs().find(|(old, _)| *old == text);
                        new.map_or(text, |(_, new)| new)
                    });
                    return renamed.collect();
                }
                NodeKind::EventMixer(_) => inputs.filter_map(|input| node.link(input)).collect(),
                NodeKind::EventSelection(_) => inputs
                    .skip(1)
                    .filter_map(|input| node.link(input))
                    .collect(),
                NodeKind::Blend(_) | NodeKind::Selection(_) => {
                    walk.choices(node, output).into_iter().flatten().collect()
                }
                NodeKind::BlendGraph(_) => node.inside(output).into_iter().collect(),
                NodeKind::StateMachine(_) => walk.all_through(id, node, output),
                NodeKind::TimeClamp(_) | NodeKind::TimeShift(_) => {
                    node.link(output + 2).into_iter().collect()
                }
                NodeKind::TimeSelect(_) => node.link(output + 1).into_iter().collect(),
                _ => {
                    let input = node.passes(output);
                    input
                        .and_then(|input| node.link(input))
                        .into_iter()
                        .collect()
                }
            };
            let texts = links.into_iter();
            texts
                .flat_map(|(id, output)| walk.all_events(id, output))
                .collect()
        });
        let mut seen = std::collections::HashSet::new();
        all.retain(|text| seen.insert(*text));
        all
    }
}
