use std::sync::Arc;

use super::{Cast, Walk, clamp, events::Found};
use crate::animation::{Animation, TextTrack, VectorTrack};
use crate::curve::Moment;
use crate::graph::{AnimSource, EdgeKind, Graph, Node, NodeId, NodeKind};
use crate::player::{Match, Playing};

/// The animation of a clip, and where each output after the pose is in it.
#[derive(Clone, Debug)]
pub struct Clip {
    pub animation: Arc<Animation>,
    /// `None` if nothing in it is for this model.
    pub playing: Option<Playing>,
    events: Vec<Option<usize>>,
    numbers: Vec<Option<usize>>,
    morphs: Vec<Option<Morphs>>,
}

#[derive(Clone, Debug)]
struct Morphs {
    group: usize,
    /// The vector track for each channel.
    channels: Vec<Option<usize>>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ClipState {
    /// What the clock is ahead of the animation, the other way around.
    offset: f32,
    started: bool,
}

impl Clip {
    pub fn new(graph: &Graph, cast: &Cast, source: &AnimSource) -> Option<Self> {
        let clip = graph.sets.get(cast.set)?.clips.get(source.slot?.0)?;
        let all = cast.animations.get(clip.source?)?.as_ref()?;
        let named = |animation: &&Arc<Animation>| {
            let name = clip.name.as_ref();
            name.is_none_or(|name| animation.name.eq_ignore_ascii_case(name))
        };
        let given = all.get(usize::try_from(clip.animation).ok()?)?;
        let animation = Some(given)
            .filter(named)
            .or_else(|| all.iter().find(named))?;
        let actor = cast.source();
        let group = animation.group_for_model(&actor.name);
        let playing =
            group.map(|group| Playing::new(animation.clone(), group, &actor.skeleton, Match::Name));
        let tracks = group.map(|group| &animation.groups[group]);
        let events = source
            .events
            .iter()
            .map(|track| tracks?.text(track.name.as_ref()?));
        let numbers = source
            .numbers
            .iter()
            .map(|track| tracks?.vector(track.name.as_ref()?, track.key));
        let morphs = source
            .morphs
            .iter()
            .map(|track| Morphs::new(animation, cast, track.mesh.as_ref()?));
        Some(Self {
            events: events.collect(),
            numbers: numbers.collect(),
            morphs: morphs.collect(),
            animation: animation.clone(),
            playing,
        })
    }

    fn text(&self, output: usize) -> Option<&TextTrack> {
        let track = (*self.events.get(output.checked_sub(1)?)?)?;
        Some(&self.tracks()?.texts[track])
    }

    fn vector(&self, output: usize) -> Option<&VectorTrack> {
        let track = (*self.numbers.get(output.checked_sub(1)?)?)?;
        Some(&self.tracks()?.vectors[track])
    }

    fn tracks(&self) -> Option<&crate::animation::TrackGroup> {
        Some(&self.animation.groups[self.playing.as_ref()?.group])
    }

    fn morphs(&self, output: usize) -> Option<&Morphs> {
        self.morphs.get(output.checked_sub(1)?)?.as_ref()
    }

    /// The tracks that move the morphs of a mesh.
    pub fn morph_names(&self, output: usize) -> Option<Vec<Option<&str>>> {
        let own = self.morphs(output)?;
        let vectors = &self.animation.groups[own.group].vectors;
        let name = |&track: &Option<usize>| Some(vectors[track?].name.as_str());
        Some(own.channels.iter().map(name).collect())
    }
}

impl Morphs {
    fn new(animation: &Animation, cast: &Cast, mesh: &str) -> Option<Self> {
        let group = animation.group_for_morphs(mesh)?;
        let vectors = &animation.groups[group].vectors;
        let mut meshes = cast.meshes.iter().rev();
        let channels = match meshes.find(|own| own.name.eq_ignore_ascii_case(mesh)) {
            None => vec![(!vectors.is_empty()).then_some(0)],
            Some(mesh) if mesh.morphs.is_empty() => return None,
            Some(mesh) => {
                let track = |name: &str| {
                    vectors
                        .iter()
                        .position(|track| track.name.eq_ignore_ascii_case(name))
                };
                mesh.morphs.iter().map(|morph| track(&morph.name)).collect()
            }
        };
        Some(Self { group, channels })
    }
}

fn round(value: f32, by: f32) -> f32 {
    (value / by) as i32 as f32 * by
}

impl AnimSource {
    fn raw(&self, offset: f32, at: f32) -> f32 {
        at * self.speed + offset
    }

    /// Without the start or end that a clip which plays once stays at.
    fn bounded(&self, offset: f32, at: f32, duration: f32) -> f32 {
        let time = self.raw(offset, at);
        match self.once {
            true => clamp(0.0, time, duration),
            false => time,
        }
    }

    /// The time in the animation.
    fn inner(&self, offset: f32, at: f32, duration: f32) -> f32 {
        let time = self.bounded(offset, at, duration);
        if self.once && (time <= 0.0 || time >= duration) {
            return time;
        }
        let time = time % duration;
        if time < 0.0 { time + duration } else { time }
    }
}

impl<'a> Walk<'a> {
    fn clip(&self, id: NodeId) -> Option<(&'a Clip, f32)> {
        let bound: &'a super::Bound = self.bound;
        let clip = bound.clips.get(&id)?;
        let offset = self.state.clips.get(&id).map_or(0.0, |state| state.offset);
        Some((clip, offset))
    }

    fn clip_moment(&self, id: NodeId, own: &AnimSource, at: f32) -> Option<(&'a Clip, Moment)> {
        let (clip, offset) = self.clip(id)?;
        let duration = clip.animation.duration;
        let time = clamp(0.0, own.inner(offset, at, duration), duration);
        let mut moment = clip.animation.moment(time);
        [moment.loops_before, moment.loops_after] = [!own.once; 2];
        Some((clip, moment))
    }

    pub fn activate_clip(&mut self, id: NodeId, own: &AnimSource, at: f32) {
        let Some((clip, _)) = self.clip(id).filter(|(clip, _)| clip.playing.is_some()) else {
            return;
        };
        let mut offset = -(at * own.speed);
        if own.once && own.speed < 0.0 {
            offset += clip.animation.duration;
        }
        let state = ClipState {
            offset,
            started: true,
        };
        self.state.clips.insert(id, state);
    }

    pub fn clip_pose(
        &mut self,
        id: NodeId,
        own: &AnimSource,
        at: f32,
        error: f32,
    ) -> Option<crate::pose::Pose> {
        let (clip, moment) = self.clip_moment(id, own, at)?;
        let playing = clip.playing.as_ref()?;
        let skeleton = &self.cast.source().skeleton;
        let lod = super::lod(error);
        let needed = skeleton.bones_needed(&lod);
        let mut pose = crate::pose::Pose::new(skeleton.bones.len());
        pose.begin();
        playing.add(skeleton, &mut pose, 1.0, &moment, needed, |i| i, &lod);
        pose.finish_lod(skeleton, needed, &lod);
        Some(self.inner_pose(pose))
    }

    pub fn clip_movement(
        &self,
        id: NodeId,
        own: &AnimSource,
        at: f32,
        step: f32,
    ) -> Option<super::Movement> {
        let none = [[0.0; 3]; 2];
        let step = if step < 0.0 { 0.0 } else { step };
        let Some((clip, offset)) = self.clip(id) else {
            return Some(none);
        };
        let Some(playing) = &clip.playing else {
            return Some(none);
        };
        if playing.motion == crate::animation::Motion::None {
            return Some(none);
        }
        let duration = clip.animation.duration;
        let to = own.bounded(offset, at, duration);
        let from = own.bounded(offset, at - step, duration);
        playing.binding.bones.first()?.as_ref()?;
        Some(match from > to {
            true => playing.movement(to, from, duration, -1.0),
            false => playing.movement(from, to, duration, 1.0),
        })
    }

    pub fn clip_number(&self, id: NodeId, own: &AnimSource, output: usize, at: f32) -> f32 {
        let sample = || {
            let (clip, moment) = self.clip_moment(id, own, at)?;
            let mut value = [0.0];
            clip.vector(output)?.values.sample(&moment, &mut value);
            Some(value[0])
        };
        sample().unwrap_or(0.0)
    }

    pub fn clip_morphs(
        &self,
        id: NodeId,
        own: &AnimSource,
        output: usize,
        at: f32,
    ) -> Option<Vec<f32>> {
        let (clip, moment) = self.clip_moment(id, own, at)?;
        let morphs = clip.morphs(output)?;
        let vectors = &clip.animation.groups[morphs.group].vectors;
        let sample = |track: &Option<usize>| {
            let mut value = [0.0];
            if let Some(track) = *track {
                vectors[track].values.sample(&moment, &mut value);
            }
            value[0]
        };
        Some(morphs.channels.iter().map(sample).collect())
    }

    pub fn clip_offset(&self, id: NodeId, own: &AnimSource) -> f32 {
        let offset = self.state.clips.get(&id).map_or(0.0, |state| state.offset);
        if own.speed == 0.0 {
            0.0
        } else {
            -offset / own.speed
        }
    }

    pub fn clip_duration(&self, id: NodeId, own: &AnimSource) -> f32 {
        if let Some(clip) = self.bound.clips.get(&id) {
            return clip.animation.duration;
        }
        let clip = own
            .slot
            .and_then(|slot| self.graph.sets.get(self.cast.set)?.clips.get(slot.0));
        if clip.is_some_and(|clip| clip.animation >= 0) {
            1.0
        } else {
            -1.0
        }
    }

    pub fn clip_looped(&self, id: NodeId, own: &AnimSource, at: f32, step: f32) -> bool {
        let Some((clip, offset)) = self.clip(id).filter(|(clip, _)| clip.playing.is_some()) else {
            return false;
        };
        let duration = clip.animation.duration;
        let mut from = own.raw(offset, at - step);
        let mut to = own.raw(offset, at);
        if from > to {
            from = (-(from - duration)).max(0.0);
            to = -(to - duration);
        }
        if from < 0.0 {
            let rounds = ((from.abs() / duration) as i32 + 1) as f32 * duration;
            from += rounds;
            to += rounds;
        }
        from -= from % duration;
        to -= to % duration;
        to - from > duration / 2.0
    }

    /// The first and the last moment of the round that is played at a time.
    pub fn clip_round(&self, id: NodeId, at: f32) -> Option<[f32; 2]> {
        let own = self.source(id)?;
        let (clip, offset) = self.clip(id)?;
        clip.playing.as_ref()?;
        let duration = clip.animation.duration;
        let time = own.inner(offset, at, duration);
        let left = clamp(0.0, duration - time, duration);
        Some([at - time / own.speed, at + left / own.speed])
    }

    /// Moves a clip so that it is as far in its own span as another one is in the reference.
    pub fn synchronize(&mut self, id: NodeId, at: f32, reference: [f32; 2], span: [f32; 2]) {
        let Some(own) = self.source(id) else { return };
        if self.clip(id).is_none_or(|(clip, _)| clip.playing.is_none()) {
            return;
        }
        let part = (at - reference[0]) / (reference[1] - reference[0]);
        let change = at - (span[0] + part * (span[1] - span[0]));
        self.state.clips.entry(id).or_default().offset -= change * own.speed;
    }

    fn source(&self, id: NodeId) -> Option<&'a AnimSource> {
        let graph: &'a Graph = self.graph;
        match &graph.nodes.get(&id)?.kind {
            NodeKind::AnimSource(own) => Some(own),
            _ => None,
        }
    }

    pub fn clip_events(
        &mut self,
        id: NodeId,
        node: &'a Node,
        own: &AnimSource,
        output: usize,
        at: f32,
        step: f32,
    ) -> Option<Vec<Found<'a>>> {
        let index = output.checked_sub(1)?;
        let is_first = || {
            let mut outputs = node.common.outputs.iter();
            outputs.position(|edge| edge.kind == EdgeKind::Events) == Some(output)
        };
        let loops = own.events.get(index).is_some_and(|track| track.loops)
            || self.always_events() && is_first();
        let found = |time, text| Found {
            time,
            text,
            from: id,
            weight: 1.0,
        };
        let mut events = Vec::new();
        if loops {
            if let Some(state) = self.state.clips.get_mut(&id)
                && std::mem::take(&mut state.started)
            {
                events.push(found(at, "Started"));
            }
            if self.clip_looped(id, own, at, step) {
                events.push(found(at, "Looped"));
            }
        }
        let Some((clip, offset)) = self.clip(id) else {
            return Some(events);
        };
        let Some(track) = clip.text(output) else {
            return Some(events);
        };
        let duration = clip.animation.duration;
        let mut to = own.bounded(offset, at, duration);
        let mut from = own.bounded(offset, at - step, duration);
        if !(duration > 0.0 && to.is_finite() && from.is_finite()) {
            return Some(events);
        }
        let mut before = round(from, duration);
        from -= before;
        to -= before;
        while from < 0.0 {
            from += duration;
            to += duration;
            before -= duration;
        }
        while to > 0.0 && events.len() < super::MOST_VISITS {
            for (time, text) in &track.entries {
                if (from..=to).contains(time) {
                    events.push(found(time + (before - offset), text));
                }
            }
            from -= duration;
            to -= duration;
            before += duration;
        }
        Some(events)
    }

    /// Everything that `clip_events` could ever give.
    pub fn clip_texts(&self, id: NodeId, own: &AnimSource, output: usize) -> Vec<&'a str> {
        let track = output.checked_sub(1).and_then(|i| own.events.get(i));
        if track.is_some_and(|track| track.loops) {
            return vec!["Started", "Looped"];
        }
        let clip = self.clip(id).and_then(|(clip, _)| clip.text(output));
        let entries = clip.map_or(&[][..], |track| &track.entries);
        entries.iter().map(|(_, text)| text.as_str()).collect()
    }

    /// The last time before `at` and the next one from there on that an event happens.
    pub fn clip_span(
        &self,
        id: NodeId,
        own: &AnimSource,
        output: usize,
        at: f32,
        text: &str,
    ) -> Option<[f32; 2]> {
        if own.events.get(output.checked_sub(1)?)?.loops {
            return None;
        }
        let (clip, offset) = self.clip(id)?;
        let track = clip.text(output)?;
        let duration = clip.animation.duration;
        let mut time = own.bounded(offset, at, duration);
        let mut before = round(time, duration);
        time -= before;
        if time < 0.0 {
            time += duration;
            before -= duration;
        }
        if time >= duration || time.is_nan() {
            before += duration;
        }
        let mut last = at - 3.0 * duration;
        let (mut next, mut found) = (None, false);
        let entries = || track.entries.iter().filter(|(_, own)| own == text);
        let stamp = |time: f32| (time + before - offset) / own.speed;
        for (time, _) in entries() {
            let stamp = stamp(*time);
            if stamp >= at {
                next = next.or(Some(stamp));
            } else if stamp > last {
                (last, found) = (stamp, true);
            }
        }
        if !(next.is_some() && found) {
            for (time, _) in entries() {
                let after = (time + duration + before - offset) / own.speed;
                if after >= at {
                    next = next.or(Some(after));
                }
                let earlier = (time - duration + before - offset) / own.speed;
                if earlier < at && earlier > last {
                    last = earlier;
                }
            }
        }
        Some([last, next?])
    }

    fn always_events(&self) -> bool {
        let root = self.graph.root.and_then(|root| self.graph.nodes.get(&root));
        matches!(root.map(|root| &root.kind), Some(NodeKind::StateMachine(own)) if own.always_events)
    }
}
