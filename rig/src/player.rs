//! Plays animations on a model, any number of them at once.

use std::sync::Arc;

use crate::animation::{
    Animation, CLAMPS_LOOPS, HAS_LOOPS, Motion, NEAR_GATHERED, Track, TrackGroup,
};
use crate::control::Control;
use crate::curve::Moment;
use crate::mask::Mask;
use crate::matrix::{self, Matrix4};
use crate::mirror::Mirror;
use crate::names;
use crate::pose::{LEAST, Pose, Side};
use crate::quaternion;
use crate::retarget::{Retarget, rebase};
use crate::skeleton::{BoneSet, Lod, Skeleton};
use crate::transform::Transform;
use crate::world::WorldPose;

/// The error of a track that can't be left out.
pub(crate) const NEEDED: f32 = f32::from_bits(0x7f0f_ffff);

/// Which track moves which bone.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub bones: Vec<Option<BoundTrack>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoundTrack {
    pub track: usize,
    /// How far off things get without this track. It goes over to its start then.
    pub lod_error: f32,
    pub start: Transform,
    side: Side,
}

/// How to find the track for a bone.
#[derive(Clone, Copy, Debug)]
pub enum Match<'a> {
    Name,
    /// What `*` and `?` stand for has to be the same in both.
    Patterns {
        bone: &'a str,
        track: &'a str,
    },
    /// The bone for each track.
    Bones(&'a [Option<usize>]),
}

impl Binding {
    pub fn new(group: &TrackGroup, skeleton: &Skeleton, rule: Match) -> Self {
        let bones = skeleton.bones.iter().enumerate().map(|(i, bone)| {
            let track = match rule {
                Match::Name => group.track(&bone.name),
                Match::Patterns {
                    bone: pattern,
                    track,
                } => names::captured(&bone.name, Some(pattern))
                    .and_then(|name| group.track_by_pattern(&name, Some(track))),
                Match::Bones(bones) => bones.iter().rposition(|&bone| bone == Some(i)),
            }?;
            Some(BoundTrack::new(track, &group.tracks[track], &bone.local))
        });
        Self {
            bones: bones.collect(),
        }
    }

    /// Takes over the errors that are known for the tracks.
    pub fn use_lod_errors(&mut self, group: &TrackGroup, scale: f32) {
        for bound in self.bones.iter_mut().flatten() {
            if let Some(error) = group.lod_errors.get(bound.track) {
                bound.lod_error = scale * error;
            }
        }
    }
}

impl BoundTrack {
    fn new(index: usize, track: &Track, rest: &Transform) -> Self {
        let near_gathered = track.flags & NEAR_GATHERED != 0;
        let side = if near_gathered {
            Side::Gathered
        } else if track.is_keyframed() {
            Side::Same
        } else {
            let [first, last] = track.orientation_ends();
            if quaternion::dot(&first, &last) < 0.0 {
                Side::Rest
            } else if quaternion::dot(&first, &rest.orientation) < 0.0 {
                Side::Other
            } else {
                Side::Same
            }
        };
        Self {
            track: index,
            lod_error: if track.is_animated() { NEEDED } else { 0.0 },
            start: track.start(),
            side,
        }
    }
}

/// Something that plays, and the time in it.
#[derive(Clone, Debug)]
pub struct Layer {
    pub control: Control,
    pub source: Source,
}

#[derive(Clone, Debug)]
pub enum Source {
    Animation(Playing),
    /// A pose that holds still.
    Pose {
        pose: Arc<Pose>,
        mask: Option<Arc<Mask>>,
    },
}

#[derive(Clone, Debug)]
pub struct Playing {
    pub animation: Arc<Animation>,
    pub group: usize,
    pub binding: Binding,
    /// How much of each track is used.
    pub track_mask: Option<Arc<Mask>>,
    /// How much of the animation each bone gets.
    pub bone_mask: Option<Arc<Mask>>,
    pub motion: Motion,
    pub retarget: Option<Arc<Retarget>>,
    pub mirror: Option<Arc<Mirror>>,
}

impl Playing {
    pub fn new(animation: Arc<Animation>, group: usize, skeleton: &Skeleton, rule: Match) -> Self {
        let tracks = &animation.groups[group];
        let binding = Binding::new(tracks, skeleton, rule);
        let motion = tracks.motion();
        Self {
            animation,
            group,
            binding,
            track_mask: None,
            bone_mask: None,
            motion,
            retarget: None,
            mirror: None,
        }
    }

    fn group(&self) -> &TrackGroup {
        &self.animation.groups[self.group]
    }

    /// `None` if nothing in the animation moves this bone.
    fn weight(&self, bone: usize, weight: f32) -> Option<(f32, &BoundTrack)> {
        let bound = self.binding.bones[bone].as_ref()?;
        let track = self
            .track_mask
            .as_ref()
            .map_or(1.0, |mask| mask.get(bound.track));
        let bone = self.bone_mask.as_ref().map_or(1.0, |mask| mask.get(bone));
        let weight = track * weight * bone;
        (weight > LEAST).then_some((weight, bound))
    }

    fn sample(&self, bone: usize, bound: &BoundTrack, at: &Moment, lod: &Lod) -> Transform {
        let error = bound.lod_error;
        let mut new = if error <= lod.least() {
            bound.start
        } else {
            let new = self.group().tracks[bound.track].sample_from(at, &bound.start);
            match error <= lod.error {
                true => new.blend(&bound.start, lod.rest(error)),
                false => new,
            }
        };
        if self.motion == Motion::FirstBone && bone == 0 {
            new.position = [0.0; 3];
            new.orientation = quaternion::IDENTITY;
        }
        new
    }

    fn rebased(&self, bone: usize, local: Transform) -> Transform {
        match &self.retarget {
            Some(retarget) => rebase(&local, &retarget.bones[bone].1),
            None => local,
        }
    }

    fn mirrored(
        &self,
        mirror: &Mirror,
        skeleton: &Skeleton,
        at: &Moment,
        weight: f32,
        lod: &Lod,
    ) -> Vec<Transform> {
        let locals =
            skeleton
                .bones
                .iter()
                .enumerate()
                .map(|(i, bone)| match self.weight(i, weight) {
                    Some((_, bound)) => self.sample(i, bound, at, lod),
                    None => bone.local,
                });
        let mut locals: Vec<_> = locals.collect();
        mirror.transforms(skeleton, &mut locals, self.bone_mask.as_deref());
        locals
    }

    /// Adds this to the first `bones` of a pose. `of` says which bone of the skeleton each is.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add(
        &self,
        skeleton: &Skeleton,
        pose: &mut Pose,
        weight: f32,
        at: &Moment,
        bones: usize,
        of: impl Fn(usize) -> usize,
        lod: &Lod,
    ) {
        let mirror = self.mirror.as_ref();
        let mirrored = mirror.map(|mirror| self.mirrored(mirror, skeleton, at, weight, lod));
        for i in 0..bones {
            let bone = of(i);
            let Some((weight, bound)) = self.weight(bone, weight) else {
                continue;
            };
            let (local, side) = match &mirrored {
                Some(locals) => (locals[bone], Side::Rest),
                None => (self.sample(bone, bound, at, lod), bound.side),
            };
            let local = self.rebased(bone, local);
            pose.add(i, weight, side, &skeleton.bones[bone].local, &local);
        }
    }

    /// How the model moves and turns between two times, by so much weight.
    pub(crate) fn movement(&self, from: f32, to: f32, duration: f32, weight: f32) -> [[f32; 3]; 2] {
        let group = self.group();
        let Some(bound) = self.binding.bones.first().and_then(Option::as_ref) else {
            return [[0.0; 3]; 2];
        };
        match self.motion {
            Motion::None => [[0.0; 3]; 2],
            Motion::Steady => match &group.periodic_loop {
                Some(circle) => [circle.movement(to - from), circle.turn(to - from)]
                    .map(|v| v.map(|v| v * weight)),
                None => {
                    let rounds = (to - from) * weight / duration;
                    [group.loop_translation.map(|v| rounds * v), [0.0; 3]]
                }
            },
            Motion::FirstBone => {
                let track = &group.tracks[bound.track];
                let sample = |time: f32| {
                    let round = |time: f32| {
                        let rounds = 1.0 / duration * time;
                        rounds as i32 - i32::from(rounds < 0.0)
                    };
                    let round = round(time);
                    let time = (time - round as f32 * duration).max(0.0).min(duration);
                    let mut at = self.animation.moment(time);
                    at.duration = duration;
                    (round, track.sample_place(&at))
                };
                let (last_round, (to, to_turn)) = sample(to);
                let (first_round, (from, from_turn)) = sample(from);
                let mut change = [
                    std::array::from_fn(|i| to[i] - from[i]),
                    quaternion::turn_between(&from_turn, &to_turn),
                ];
                if last_round != first_round {
                    let rounds = (last_round - first_round) as f32;
                    let whole = track.whole_change();
                    for (change, whole) in change.iter_mut().flatten().zip(whole.iter().flatten()) {
                        *change += rounds * whole;
                    }
                }
                if !track.orientation.is_identity() {
                    let first = track.first_controls().orientation;
                    change = change.map(|v| quaternion::rotate(&first, &v));
                }
                change[0] = quaternion::rotate(&quaternion::conjugate(from_turn), &change[0]);
                change.map(|v| v.map(|v| v * weight))
            }
        }
    }
}

impl Layer {
    /// Starts an animation at the time `clock`. `None` if it has nothing for a model of that name.
    pub fn play(
        clock: f32,
        animation: Arc<Animation>,
        model: &str,
        skeleton: &Skeleton,
    ) -> Option<Self> {
        let group = animation.group_for_model(model)?;
        let mut playing = Playing::new(animation, group, skeleton, Match::Name);
        playing
            .binding
            .use_lod_errors(&playing.animation.groups[group], 1.0);
        Some(Self::new(clock, playing))
    }

    pub fn new(clock: f32, playing: Playing) -> Self {
        let animation = &playing.animation;
        let mut control = Control::new(clock, animation.duration);
        if animation.flags & HAS_LOOPS != 0 {
            control.loops = animation.loops;
        }
        control.clamped = animation.flags & CLAMPS_LOOPS != 0;
        Self {
            control,
            source: Source::Animation(playing),
        }
    }

    /// Adds this to a pose, which has only the bones of `set` if there is one.
    fn add(
        &self,
        skeleton: &Skeleton,
        pose: &mut Pose,
        bones: usize,
        set: Option<&BoneSet>,
        lod: &Lod,
    ) {
        let weight = self.control.effective_weight();
        if weight.is_nan() || weight <= LEAST {
            return;
        }
        let of = |i: usize| set.map_or(i, |set| set.bones()[i]);
        match &self.source {
            Source::Animation(playing) => {
                let at = self.moment(&playing.animation);
                playing.add(skeleton, pose, weight, &at, bones, of, lod);
            }
            Source::Pose { pose: from, mask } => {
                for i in 0..bones {
                    let bone = of(i);
                    let Some(from) = from.bones().get(bone) else {
                        continue;
                    };
                    let weight = weight * mask.as_ref().map_or(1.0, |mask| mask.get(bone));
                    if weight > LEAST {
                        pose.add(
                            i,
                            weight,
                            Side::Rest,
                            &skeleton.bones[bone].local,
                            &from.local,
                        );
                    }
                }
            }
        }
    }

    fn moment(&self, animation: &Animation) -> Moment {
        let mut at = animation.moment(self.control.clamped_time());
        at.duration = self.control.duration();
        [at.loops_before, at.loops_after] = self.control.goes_on();
        at
    }

    /// The whole pose, whatever the weight is. `None` if that takes more than going through the tracks.
    fn alone(&self, skeleton: &Skeleton, lod: &Lod) -> Option<Vec<Transform>> {
        let rest = skeleton.bones.iter().map(|bone| bone.local);
        match &self.source {
            Source::Animation(playing) => {
                if playing.retarget.is_some() || playing.mirror.is_some() {
                    return None;
                }
                let at = self.moment(&playing.animation);
                let used = |bone: usize| {
                    let bound = playing.binding.bones[bone].as_ref()?;
                    let some = |mask: &Option<Arc<Mask>>, i| {
                        mask.as_ref().is_none_or(|mask| mask.get(i) >= LEAST)
                    };
                    (some(&playing.track_mask, bound.track) && some(&playing.bone_mask, bone))
                        .then_some(bound)
                };
                let sample = |(bone, rest)| match used(bone) {
                    Some(bound) => playing.sample(bone, bound, &at, lod),
                    None => rest,
                };
                Some(rest.enumerate().map(sample).collect())
            }
            Source::Pose { pose, .. } => {
                let bones = pose.bones().iter().map(|bone| Some(bone.local));
                let bones = bones.chain(std::iter::repeat(None));
                Some(
                    rest.zip(bones)
                        .map(|(rest, own)| own.unwrap_or(rest))
                        .collect(),
                )
            }
        }
    }

    /// Adds how this moved the model in the last `passed` of the clock, and returns its weight.
    fn add_movement(&self, passed: f32, backwards: bool, sum: &mut [[f32; 3]; 2]) -> f32 {
        let weight = self.control.effective_weight();
        let duration = self.control.duration();
        let Source::Animation(playing) = &self.source else {
            return 0.0;
        };
        let moves = playing.motion != Motion::None
            && playing.binding.bones.first().is_some_and(Option::is_some);
        if !moves || weight <= LEAST || duration <= 1e-5 {
            return 0.0;
        }
        let now = self.control.time();
        let before = now - passed * self.control.speed();
        let [mut from, mut to] = if now < before {
            [now, before]
        } else {
            [before, now]
        };
        let [goes_on_before, goes_on_after] = self.control.goes_on();
        if !goes_on_before {
            if to < 0.0 {
                return 0.0;
            }
            from = from.max(0.0);
        }
        if !goes_on_after {
            if duration < from {
                return 0.0;
            }
            to = to.min(duration);
        }
        let backwards = backwards != (now < before);
        let signed = if backwards { -weight } else { weight };
        let change = playing.movement(from, to, duration, signed);
        for (sum, change) in sum.iter_mut().flatten().zip(change.iter().flatten()) {
            *sum += change;
        }
        weight
    }
}

/// Everything that plays on one model.
#[derive(Clone, Debug, Default)]
pub struct Player {
    pub layers: Vec<Layer>,
}

impl Player {
    pub fn set_clock(&mut self, clock: f32) {
        for layer in &mut self.layers {
            layer.control.set_clock(clock);
        }
    }

    pub fn remove_complete(&mut self) {
        self.layers.retain(|layer| !layer.control.is_complete());
    }

    fn working(&self) -> impl Iterator<Item = &Layer> {
        self.layers
            .iter()
            .filter(|layer| layer.control.has_effect())
    }

    /// Adds everything to a pose that has begun.
    pub fn add(&self, skeleton: &Skeleton, pose: &mut Pose, lod: &Lod) {
        self.add_some(skeleton, pose, pose.len(), lod);
    }

    fn add_some(&self, skeleton: &Skeleton, pose: &mut Pose, bones: usize, lod: &Lod) {
        for layer in self.working() {
            layer.add(skeleton, pose, bones, None, lod);
        }
    }

    pub fn pose(&self, skeleton: &Skeleton, pose: &mut Pose, lod: &Lod) {
        pose.begin();
        self.add(skeleton, pose, lod);
        pose.finish_lod(skeleton, pose.len(), lod);
    }

    /// The pose of only the bones in a set.
    pub fn pose_set(&self, skeleton: &Skeleton, set: &BoneSet) -> Pose {
        let bones = set.bones().len();
        let mut pose = Pose::new(bones);
        for layer in self.working() {
            layer.add(skeleton, &mut pose, bones, Some(set), &Lod::default());
        }
        pose.finish_set(skeleton, set);
        pose
    }

    /// Goes right to the matrices, with less work if only one thing plays. `scratch` has room for the pose, but doesn't
    /// always get it.
    pub fn world(
        &self,
        skeleton: &Skeleton,
        root: &Matrix4,
        lod: &Lod,
        scratch: &mut Pose,
        out: &mut WorldPose,
    ) {
        let all = 0..skeleton.bones.len();
        let mut working = self.working();
        let Some(first) = working.next() else {
            return out.rest(skeleton, root, all);
        };
        if working.next().is_none()
            && first.control.effective_weight() >= scratch.least_weight
            && let Some(locals) = first.alone(skeleton, lod)
        {
            return out.build_from(skeleton, &locals, root);
        }
        let needed = skeleton.bones_needed(lod);
        scratch.begin();
        self.add_some(skeleton, scratch, needed, lod);
        scratch.finish_lod(skeleton, needed, lod);
        out.build_lod(skeleton, scratch, root, all, needed);
    }

    /// How the model moved and turned while the last `passed` of the clock went by, seen from itself. The turn is an
    /// axis as long as the angle.
    pub fn movement(&self, passed: f32, backwards: bool) -> [[f32; 3]; 2] {
        let mut sum = [[0.0; 3]; 2];
        let weights = self
            .working()
            .map(|layer| layer.add_movement(passed, backwards, &mut sum));
        let weight: f32 = weights.sum();
        if weight > LEAST {
            sum = sum.map(|v| v.map(|v| 1.0 / weight * v));
        }
        sum
    }
}

/// Moves a model by what `Player::movement` returns.
pub fn move_model(model: &Matrix4, [position, turn]: &[[f32; 3]; 2]) -> Matrix4 {
    let mut change = matrix::IDENTITY4;
    let angle = length(turn);
    if angle > 0.0 {
        let [x, y, z] = turn.map(|v| 1.0 / angle * v);
        let (sin, cos) = angle.sin_cos();
        let rest = 1.0 - cos;
        let (xy, xz, yz) = (y * x * rest, z * x * rest, z * y * rest);
        let own = |v: f32| (1.0 - v * v) * cos + v * v;
        change[..3].copy_from_slice(&[own(x), z * sin + xy, xz - y * sin]);
        change[4..7].copy_from_slice(&[xy - z * sin, own(y), x * sin + yz]);
        change[8..11].copy_from_slice(&[y * sin + xz, yz - x * sin, own(z)]);
    }
    change[12..15].copy_from_slice(position);
    matrix::multiply4x3(&change, model)
}

/// The same, but moves the first bone of a pose.
pub fn move_first_bone(pose: &mut Pose, [position, turn]: &[[f32; 3]; 2]) {
    let Some(bone) = pose.bones_mut().first_mut() else {
        return;
    };
    let local = &mut bone.local;
    local.position = std::array::from_fn(|i| local.position[i] + position[i]);
    let angle = length(turn);
    if angle > 0.0 {
        let turn = quaternion::around(&turn.map(|v| 1.0 / angle * v), angle);
        local.orientation = quaternion::multiply(&turn, &local.orientation);
    }
}

fn length(v: &[f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}
