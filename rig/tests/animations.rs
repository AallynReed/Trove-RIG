//! Playing animations next to the original.

#![cfg(windows)]

mod common;

use std::ffi::{CString, c_char};
use std::sync::Arc;
use std::{fs, ptr};

use common::bench::{
    Address, BONE, Bench, Check, In, Ints, Out, TheirPose, pointer_at, some_transform,
};
use common::both::numbered;
use common::original::{Original, call};
use common::random;
use trove_rig::animation::{Animation, Motion, PeriodicLoop, vector_key};
use trove_rig::control::{Control, Ease};
use trove_rig::convert::convert;
use trove_rig::mask::NamedMask;
use trove_rig::matrix::{self, Matrix4};
use trove_rig::mirror::{Axis, Mirror};
use trove_rig::player::{Match, Playing, Source, move_first_bone, move_model};
use trove_rig::retarget::Retarget;
use trove_rig::skeleton::{BoneSet, Lod};
use trove_rig::transform::Transform;
use trove_rig::{Curve, File, Layer, Limits, Mask, Player, Pose, Skeleton, Tree, Types, WorldPose};

const AXES: [Axis; 4] = [Axis::X, Axis::Y, Axis::Z, Axis::All];

/// Memory that the original points to.
#[derive(Default)]
struct Kept {
    bytes: Vec<Vec<u64>>,
    texts: Vec<CString>,
}

impl Kept {
    fn copy(&mut self, from: Address, size: usize) -> *mut u8 {
        let mut words = vec![0u64; size.div_ceil(8)];
        unsafe { ptr::copy_nonoverlapping(from, words.as_mut_ptr().cast(), size) };
        self.bytes.push(words);
        self.bytes.last_mut().unwrap().as_mut_ptr().cast()
    }

    fn keep<T: Copy>(&mut self, items: &[T]) -> *mut u8 {
        self.copy(items.as_ptr().cast(), size_of_val(items))
    }

    fn model(&mut self, name: *const c_char, skeleton: Address) -> *mut u8 {
        let model = self.keep(&[0u64; 14]);
        put(model, 0, name);
        put(model, 8, skeleton);
        model
    }
}

fn put<T>(at: *const u8, by: usize, value: T) {
    unsafe { at.cast_mut().add(by).cast::<T>().write_unaligned(value) };
}

/// In short curves the original compares a knot with one that it has not set yet, and may move it a little.
fn uses_unset_knots(layer: &Layer) -> bool {
    let Source::Animation(playing) = &layer.source else {
        return false;
    };
    let time = layer.control.clamped_time();
    let unset = |curve: &Curve| {
        let next = curve.find_knot(time);
        !curve.is_keyframed() && next < curve.degree() && next + curve.degree() + 1 > curve.len()
    };
    let tracks = &playing.animation.groups[playing.group].tracks;
    tracks
        .iter()
        .any(|track| track.curves().into_iter().any(unset))
}

/// Something with hardly any size can't be mirrored in the original.
fn flat(skeleton: &Skeleton, pose: &Pose) -> bool {
    let mut world = WorldPose::new(skeleton.bones.len());
    world.build(skeleton, pose, &matrix::IDENTITY4, 0..skeleton.bones.len());
    let size = |m: &Matrix4| {
        matrix::determinant3(&[m[0], m[1], m[2], m[4], m[5], m[6], m[8], m[9], m[10]])
    };
    world.bones.iter().any(|bone| size(bone).abs() < 1e-6)
}

fn mirrors_flat(layer: &Layer, skeleton: &Skeleton) -> bool {
    let mut layer = layer.clone();
    let Source::Animation(playing) = &mut layer.source else {
        return false;
    };
    if playing.mirror.take().is_none() {
        return false;
    }
    layer.control.weight = 1.0;
    (layer.control.ease_in, layer.control.ease_out) = (None, None);
    let mut pose = Pose::new(skeleton.bones.len());
    Player {
        layers: vec![layer],
    }
    .pose(
        skeleton,
        &mut pose,
        &Lod {
            error: 0.0,
            ..Lod::default()
        },
    );
    flat(skeleton, &pose)
}

/// The original forgets to set the parts of what fades to its start.
fn fades(layer: &Layer, error: f32) -> bool {
    match &layer.source {
        Source::Animation(playing) => {
            let mut errors = playing
                .binding
                .bones
                .iter()
                .flatten()
                .map(|bound| bound.lod_error);
            errors.any(|own| own > error * 0.79 && own <= error * 1.01 && error > 0.0)
        }
        _ => false,
    }
}

/// Both sides of a group and the model it moves.
struct Scene<'a> {
    animation: &'a Arc<Animation>,
    group: usize,
    skeleton: &'a Skeleton,
    theirs: Address,
    their_skeleton: Address,
    model: *mut u8,
    name: CString,
}

trait Playback {
    fn transform(&mut self, what: &'static str, ours: &Transform, theirs: &Transform);
    fn control(&mut self, control: &mut Control, theirs: Address);
    fn same_control(&mut self, control: &Control, theirs: Address);
    fn find(&mut self, scene: &Scene);
    fn layer(
        &mut self,
        scene: &Scene,
        lod_scale: Option<f32>,
        instance: Address,
        kept: &mut Kept,
        poses: &mut Vec<Address>,
    ) -> (Layer, Address);
    fn play(&mut self, scene: &Scene);
}

impl Playback for Bench<'_> {
    fn transform(&mut self, what: &'static str, ours: &Transform, theirs: &Transform) {
        let [ours, theirs] = [ours, theirs].map(|t| {
            let mut all = vec![t.parts as f32];
            all.extend(t.position);
            all.extend(t.orientation);
            all.extend(t.scale_shear);
            all
        });
        self.check.floats(what, &ours, &theirs);
    }

    fn control(&mut self, control: &mut Control, theirs: Address) {
        let original = self.original;
        let random = &mut self.random;
        if random() < 0.8 {
            let speed = [1.0, 1.0, 0.5, 2.0 * random(), -1.0][(random() * 5.0) as usize];
            control.set_speed(speed);
            call!(original, "GrannySetControlSpeed", (theirs => Address, speed => f32) -> ());
        }
        let loops = [0, 1, 2, 5][(random() * 4.0) as usize];
        control.loops = loops;
        call!(original, "GrannySetControlLoopCount", (theirs => Address, loops => i32) -> ());
        if random() < 0.2 {
            control.clamped = !control.clamped;
            call!(original, "GrannySetControlForceClampedLooping", (theirs => Address, control.clamped => bool) -> ());
        }
        if random() < 0.6 {
            control.weight = random();
            call!(original, "GrannySetControlWeight", (theirs => Address, control.weight => f32) -> ());
        }
        if random() < 0.3 {
            let (start, end) = (control.clock() - random(), control.clock() + random());
            let v: [f32; 4] = std::array::from_fn(|_| random());
            control.ease_in = Some(Ease::new(start, end, v));
            call!(original, "GrannySetControlEaseIn", (theirs => Address, true => bool) -> ());
            call!(original, "GrannySetControlEaseInCurve", (
                theirs => Address, start => f32, end => f32, v[0] => f32, v[1] => f32, v[2] => f32, v[3] => f32
            ) -> ());
        }
        if random() < 0.3 {
            let start = control.clock() + random() * 2.0 - 1.0;
            let end = start + random();
            let v: [f32; 4] = std::array::from_fn(|_| random());
            control.ease_out = Some(Ease::new(start, end, v));
            call!(original, "GrannySetControlEaseOut", (theirs => Address, true => bool) -> ());
            call!(original, "GrannySetControlEaseOutCurve", (
                theirs => Address, start => f32, end => f32, v[0] => f32, v[1] => f32, v[2] => f32, v[3] => f32
            ) -> ());
        }
    }

    fn same_control(&mut self, control: &Control, theirs: Address) {
        let original = self.original;
        let ours = [
            control.clock(),
            control.time(),
            control.clamped_time(),
            control.duration(),
            control.round_duration(),
            control.whole_duration(),
            control.duration_left(),
            control.speed(),
            control.ease(),
            control.effective_weight(),
            control.round as f32,
            f32::from(u8::from(control.goes_on()[0])),
            f32::from(u8::from(control.goes_on()[1])),
            f32::from(u8::from(control.is_complete())),
            f32::from(u8::from(control.has_effect())),
        ];
        let (mut before, mut after) = (0i32, 0i32);
        call!(original, "GrannyGetControlLoopState", (theirs => Address, &mut before => *mut i32, &mut after => *mut i32) -> ());
        let theirs = [
            call!(original, "GrannyGetControlClock", (theirs => Address) -> f32),
            call!(original, "GrannyGetControlRawLocalClock", (theirs => Address) -> f32),
            call!(original, "GrannyGetControlClampedLocalClock", (theirs => Address) -> f32),
            call!(original, "GrannyGetControlLocalDuration", (theirs => Address) -> f32),
            call!(original, "GrannyGetControlCycleDuration", (theirs => Address) -> f32),
            call!(original, "GrannyGetControlDuration", (theirs => Address) -> f32),
            call!(original, "GrannyGetControlDurationLeft", (theirs => Address) -> f32),
            call!(original, "GrannyGetControlSpeed", (theirs => Address) -> f32),
            call!(original, "GrannyGetControlEaseCurveMultiplier", (theirs => Address) -> f32),
            call!(original, "GrannyGetControlEffectiveWeight", (theirs => Address) -> f32),
            call!(original, "GrannyGetControlLoopIndex", (theirs => Address) -> i32) as f32,
            before as f32,
            after as f32,
            f32::from(u8::from(
                call!(original, "GrannyControlIsComplete", (theirs => Address) -> bool),
            )),
            f32::from(u8::from(
                call!(original, "GrannyControlHasEffect", (theirs => Address) -> bool),
            )),
        ];
        self.check.floats("controls", &ours, &theirs);
    }

    /// The names in the group.
    fn find(&mut self, scene: &Scene) {
        let original = self.original;
        let group = &scene.animation.groups[scene.group];
        let theirs = pointer_at(pointer_at(scene.theirs, 24), scene.group * 8);
        for track in &group.tracks {
            let name = CString::new(track.name.as_str()).unwrap();
            let mut at = 0i32;
            assert!(
                call!(original, "GrannyFindTrackByName", (theirs => Address, name.as_ptr() => *const c_char, &mut at => *mut i32) -> bool)
            );
            // A sorted group can have another track of that name before the one that is found.
            let same = group
                .track(&track.name)
                .is_some_and(|own| group.tracks[own].name == group.tracks[at as usize].name);
            self.check
                .that("track by name", same, || format!("{} is {at}", track.name));
        }
        for (i, track) in group.texts.iter().enumerate() {
            let name = CString::new(track.name.as_str()).unwrap();
            let mut at = 0i32;
            call!(original, "GrannyFindTextTrackByName", (theirs => Address, name.as_ptr() => *const c_char, &mut at => *mut i32) -> bool);
            self.check.that(
                "text track by name",
                group.text(&track.name) == Some(at as usize),
                || format!("{} is {i}, not {at}", track.name),
            );
        }
        for track in &group.vectors {
            let name = CString::new(track.name.as_str()).unwrap();
            let mut at = 0i32;
            call!(original, "GrannyFindVectorTrack", (theirs => Address, name.as_ptr() => *const c_char, track.key => u32, &mut at => *mut i32) -> bool);
            self.check.that(
                "vector track",
                group.vector(&track.name, track.key) == Some(at as usize),
                || format!("{}, {at}", track.name),
            );
        }
        for (i, track) in group.tracks.iter().enumerate() {
            let theirs = pointer_at(theirs, 24).wrapping_add(i * 60);
            let sorts = [
                call!(original, "GrannyTransformTrackIsIdentity", (theirs => Address) -> bool),
                call!(original, "GrannyTransformTrackIsAnimated", (theirs => Address) -> bool),
                call!(original, "GrannyTransformTrackHasKeyframedCurves", (theirs => Address) -> bool),
            ];
            let own = [
                track.is_identity(),
                track.is_animated(),
                track.is_keyframed(),
            ];
            self.check.that("sorts of tracks", own == sorts, || {
                format!("{own:?}, not {sorts:?}")
            });
            let mut start = Transform::IDENTITY;
            call!(original, "GrannySampleTrackUUULocalAtTime0", (theirs => Address, &mut start => *mut Transform) -> ());
            self.transform("start of a track", &track.start(), &start);
            call!(original, "GrannyGetTrackInitialTransform", (theirs => Address, &mut start => *mut Transform) -> ());
            let mut own = track.first_controls();
            own.find_parts();
            // Which leaves the others unset in the original.
            if track.curves().iter().all(|curve| !curve.is_identity()) {
                self.transform("first controls", &own, &start);
            }
        }
        if !group.tracks.is_empty() {
            let pick = self.pick(group.tracks.len());
            let mut named = NamedMask {
                default: 0.3,
                weights: vec![(group.tracks[pick].name.clone(), 0.7)],
            };
            named.weights.push(("Not here".to_owned(), 0.1));
            let unbound =
                call!(original, "GrannyNewUnboundTrackMask", (0.3 => f32, 2 => i32) -> Address);
            let texts: Vec<_> = named
                .weights
                .iter()
                .map(|(name, _)| CString::new(name.as_str()).unwrap())
                .collect();
            for (i, (text, (_, weight))) in texts.iter().zip(&named.weights).enumerate() {
                put(pointer_at(unbound, 8), i * 12, text.as_ptr());
                put(pointer_at(unbound, 8), i * 12 + 8, *weight);
            }
            let mask = call!(original, "GrannyNewTrackMask", (0.0 => f32, group.tracks.len() as i32 => i32) -> Address);
            call!(original, "GrannyBindTrackmaskToTrackGroup", (unbound => Address, theirs => Address, mask => Address) -> ());
            let own = named.bind(group.tracks.iter().map(|track| track.name.as_str()));
            self.mask("mask for tracks", &own, mask);
            call!(original, "GrannyFreeTrackMask", (mask => Address) -> ());
            for i in 0..2 {
                put(pointer_at(unbound, 8), i * 12, ptr::null::<u8>());
            }
            call!(original, "GrannyFreeUnboundTrackMask", (unbound => Address) -> ());
        }
        let mut placement = [0.0f32; 16];
        call!(original, "GrannyGetTrackGroupInitialPlacement4x4", (theirs => Address, placement.as_mut_ptr() => Out) -> ());
        self.check
            .floats("placement", &group.placement.matrix4(), &placement);
        let bone = self.pick(scene.skeleton.bones.len());
        let key = call!(original, "GrannyVectorTrackKeyForBone", (
            scene.their_skeleton => Address, bone as i32 => i32, scene.name.as_ptr() => *const c_char
        ) -> u32);
        let own = vector_key(scene.skeleton, bone, scene.name.to_str().unwrap());
        self.check.that("key of a vector track", own == key, || {
            format!("{own:x}, not {key:x}")
        });
        for morphs in [false, true] {
            let mut at = 0i32;
            let own = if morphs {
                call!(original, "GrannyFindMorphTrackGroupForMesh", (scene.theirs => Address, scene.name.as_ptr() => *const c_char, &mut at => *mut i32) -> bool);
                scene.animation.group_for_morphs(&group.name)
            } else {
                call!(original, "GrannyFindTrackGroupForModel", (scene.theirs => Address, scene.name.as_ptr() => *const c_char, &mut at => *mut i32) -> bool);
                scene.animation.group_for_model(&group.name)
            };
            self.check.that(
                "group by name",
                own.map_or(-1, |own| own as i32) == at,
                || format!("{own:?}, not {at}"),
            );
        }
        let mut weights = Mask::new(scene.skeleton.bones.len(), 0.5);
        weights.set_from_tracks(scene.skeleton, group, [0.1, 0.2, 0.3]);
        let mask = call!(original, "GrannyNewTrackMask", (0.5 => f32, weights.weights.len() as i32 => i32) -> Address);
        call!(original, "GrannySetSkeletonTrackMaskFromTrackGroup", (
            mask => Address, scene.their_skeleton => Address, theirs => Address, 0.1 => f32, 0.2 => f32, 0.3 => f32
        ) -> ());
        self.mask("mask from tracks", &weights, mask);
        call!(original, "GrannyFreeTrackMask", (mask => Address) -> ());
    }

    fn layer(
        &mut self,
        scene: &Scene,
        lod_scale: Option<f32>,
        instance: Address,
        kept: &mut Kept,
        masks: &mut Vec<Address>,
    ) -> (Layer, Address) {
        let original = self.original;
        let (skeleton, group) = (scene.skeleton, &scene.animation.groups[scene.group]);
        let count = skeleton.bones.len();
        let clock = (self.random)() * 10.0;
        if (self.random)() < 0.1 {
            let (pose, theirs) = self.some_pose(skeleton, scene.their_skeleton, None);
            let duration = (self.random)() * 3.0 + 0.1;
            let (mask, their_mask) = self.some_mask(count);
            masks.push(their_mask);
            let some = (self.random)() < 0.5;
            let control = call!(original, "GrannyPlayControlledPose", (
                clock => f32, duration => f32, theirs.1 => Address, instance => Address,
                if some { their_mask } else { ptr::null() } => Address
            ) -> Address);
            // Freed by nobody. There are only a few of them.
            std::mem::forget(theirs);
            let source = Source::Pose {
                pose: Arc::new(pose),
                mask: some.then(|| Arc::new(mask)),
            };
            return (
                Layer {
                    control: Control::new(clock, duration),
                    source,
                },
                control,
            );
        }
        if (self.random)() < 0.3
            && lod_scale == Some(1.0)
            && scene.animation.group_for_model(&group.name) == Some(scene.group)
        {
            let control = call!(original, "GrannyPlayControlledAnimation", (clock => f32, scene.theirs => Address, instance => Address) -> Address);
            assert!(!control.is_null());
            let layer = Layer::play(clock, scene.animation.clone(), &group.name, skeleton).unwrap();
            return (layer, control);
        }
        let builder = call!(original, "GrannyBeginControlledAnimation", (clock => f32, scene.theirs => Address) -> Address);
        let index = scene.group as i32;
        call!(original, "GrannySetTrackGroupTarget", (builder => Address, index => i32, instance => Address) -> ());
        let mut rule = Match::Name;
        let places: Vec<Option<usize>>;
        match self.pick(5) {
            0 => {
                let tracks = group.tracks.len();
                let mut left: Vec<_> = (0..count).collect();
                let mut pick = || (self.random)();
                let list = (0..tracks).map(|_| {
                    (pick() < 0.8 && !left.is_empty())
                        .then(|| left.swap_remove((pick() * left.len() as f32) as usize))
                });
                places = list.collect();
                let list: Vec<_> = places
                    .iter()
                    .map(|place| place.map_or(-1, |place| place as i32))
                    .collect();
                let list = kept.keep(&list);
                rule = Match::Bones(&places);
                call!(original, "GrannySetTrackMatchMapping", (builder => Address, index => i32, list.cast() => Ints, tracks as i32 => i32) -> ());
            }
            1 => {
                let [track, bone] = [c"B*", c"?*"];
                rule = Match::Patterns {
                    track: "B*",
                    bone: "?*",
                };
                call!(original, "GrannySetTrackMatchRule", (builder => Address, index => i32, track.as_ptr() => *const c_char, bone.as_ptr() => *const c_char) -> ());
            }
            _ => {}
        }
        let mut playing = Playing::new(scene.animation.clone(), scene.group, skeleton, rule);
        if (self.random)() < 0.4 {
            let (mask, theirs) = self.some_mask(group.tracks.len());
            playing.track_mask = Some(Arc::new(mask));
            call!(original, "GrannySetTrackGroupTrackMask", (builder => Address, index => i32, theirs => Address) -> ());
            masks.push(theirs);
        }
        if (self.random)() < 0.4 {
            let (mask, theirs) = self.some_mask(count);
            playing.bone_mask = Some(Arc::new(mask));
            call!(original, "GrannySetTrackGroupModelMask", (builder => Address, index => i32, theirs => Address) -> ());
            masks.push(theirs);
        }
        if (self.random)() < 0.5 {
            let motion = self.pick(3);
            playing.motion = [Motion::None, Motion::Steady, Motion::FirstBone][motion];
            call!(original, "GrannySetTrackGroupAccumulation", (builder => Address, index => i32, motion as i32 => i32) -> ());
        }
        if let Some(scale) = lod_scale {
            playing.binding.use_lod_errors(group, scale);
            call!(original, "GrannySetTrackGroupLOD", (builder => Address, index => i32, true => bool, scale => f32) -> ());
        }
        if (self.random)() < 0.3 {
            let mut from = skeleton.clone();
            let theirs = kept.copy(scene.their_skeleton, 48);
            let bones = kept.copy(pointer_at(scene.their_skeleton, 12), count * BONE);
            put(theirs, 12, bones);
            for (i, bone) in from.bones.iter_mut().enumerate() {
                bone.local = some_transform(&mut self.random);
                put(bones, i * BONE + 12, bone.local);
                if (self.random)() < 0.1 {
                    bone.name.push_str(" elsewhere");
                    kept.texts.push(CString::new(bone.name.as_str()).unwrap());
                    put(bones, i * BONE, kept.texts.last().unwrap().as_ptr());
                }
            }
            let model = kept.model(scene.name.as_ptr(), theirs);
            playing.retarget = Some(Arc::new(Retarget::new(&from, skeleton)));
            call!(original, "GrannySetTrackGroupBasisTransform", (
                builder => Address, index => i32, model.cast_const() => Address, scene.model.cast_const() => Address
            ) -> ());
            if (self.random)() < 0.2 {
                let retargeter = call!(original, "GrannyAcquireRetargeter", (model.cast_const() => Address, scene.model.cast_const() => Address) -> Address);
                let (pose, other) = self.some_pose(&from, theirs, None);
                let (mut own, out) = (Pose::new(count), TheirPose::new(original, count));
                playing.retarget.as_ref().unwrap().pose(&pose, &mut own);
                call!(original, "GrannyRetargetPose", (other.1 => Address, out.1 => Address, 0 => i32, count as i32 => i32, retargeter => Address) -> bool);
                self.check.pose("retargeted", &own, &out);
                call!(original, "GrannyReleaseRetargeter", (retargeter => Address) -> ());
            }
        }
        if (self.random)() < 0.3 {
            let (mirror, theirs) = some_mirror(self, scene);
            playing.mirror = Some(Arc::new(mirror));
            call!(original, "GrannySetTrackGroupMirrorSpecification", (builder => Address, index => i32, theirs => Address) -> ());
        }
        let control =
            call!(original, "GrannyEndControlledAnimation", (builder => Address) -> Address);
        assert!(!control.is_null());
        (Layer::new(clock, playing), control)
    }

    fn play(&mut self, scene: &Scene) {
        let (original, skeleton) = (self.original, scene.skeleton);
        let count = skeleton.bones.len();
        let whole = count as i32;
        let (mut kept, mut masks) = (Kept::default(), Vec::new());
        let instance = call!(original, "GrannyInstantiateModel", (scene.model.cast_const() => Address) -> Address);
        let (mut player, mut controls) = (Player::default(), Vec::new());
        // Layers with the same tracks share these in the original.
        let lod_scale = [None, Some(1.0), Some((self.random)() * 2.0)][self.pick(3)];
        let place = self.check.place.clone();
        for _ in 0..[1, 1, 2, 3][self.pick(4)] {
            let (mut layer, theirs) = self.layer(scene, lod_scale, instance, &mut kept, &mut masks);
            self.control(&mut layer.control, theirs);
            // The original puts what is new first.
            player.layers.insert(0, layer);
            controls.insert(0, theirs);
        }
        for layer in &player.layers {
            let kind = match &layer.source {
                Source::Pose { mask, .. } => format!(", pose with mask {}", mask.is_some()),
                Source::Animation(playing) => format!(
                    ", {:?}, masks {} {}, retarget {}, mirror {}",
                    playing.motion,
                    playing.track_mask.is_some(),
                    playing.bone_mask.is_some(),
                    playing.retarget.is_some(),
                    playing.mirror.is_some()
                ),
            };
            self.check.place.push_str(&kind);
            self.check.place.push_str(&format!(" lod {lod_scale:?}"));
        }
        let out = call!(original, "GrannyNewWorldPose", (whole => i32) -> Address);
        let matrices =
            call!(original, "GrannyGetWorldPose4x4Array", (out => Address) -> *const Matrix4);
        let mut clock = 5.0;
        for _ in 0..3 {
            let step = (self.random)() * 2.0;
            clock += step;
            player.set_clock(clock);
            call!(original, "GrannySetModelClock", (instance => Address, clock => f32) -> ());
            for (layer, &theirs) in player.layers.iter().zip(&controls) {
                self.same_control(&layer.control, theirs);
            }
            // A small difference can become a large one when mirroring turns a bone to the edge of its other side.
            let mirrors = |layer: &Layer| matches!(&layer.source, Source::Animation(own) if own.mirror.is_some());
            let unsure = |layer: &Layer| {
                mirrors(layer) && uses_unset_knots(layer) || mirrors_flat(layer, skeleton)
            };
            if player.layers.iter().any(unsure) {
                continue;
            }
            let mut error = [0.0, 0.0, (self.random)() * 12.0][self.pick(3)];
            while player.layers.iter().any(|layer| fades(layer, error)) {
                error = [0.0, (self.random)() * 12.0][self.pick(2)];
            }
            let lod = Lod {
                error,
                ..Lod::default()
            };
            self.check.rough = player.layers.iter().any(uses_unset_knots);
            let (mut pose, theirs) = (Pose::new(count), TheirPose::new(original, count));
            player.pose(skeleton, &mut pose, &lod);
            call!(original, "GrannySampleModelAnimationsLOD", (
                instance => Address, 0 => i32, whole => i32, theirs.1 => Address, error => f32
            ) -> ());
            let what = if error == 0.0 {
                "animated"
            } else {
                "animated with fewer details"
            };
            self.check.pose(what, &pose, &theirs);

            for (layer, &control) in player.layers.iter().zip(&controls) {
                let single = Player {
                    layers: vec![layer.clone()],
                };
                let theirs = TheirPose::new(original, count);
                call!(original, "GrannySampleSingleModelAnimation", (
                    instance => Address, control => Address, 0 => i32, whole => i32, theirs.1 => Address
                ) -> ());
                let mut own = Pose::new(count);
                single.pose(skeleton, &mut own, &Lod { error: 0.0, ..lod });
                self.check.pose("one layer", &own, &theirs);
            }

            let root = self.some_root();
            let mut world = WorldPose::new(count);
            player.world(skeleton, &root.0, &lod, &mut pose, &mut world);
            call!(original, "GrannySampleModelAnimationsAcceleratedLOD", (
                instance => Address, whole => i32, root.0.as_ptr() => In, theirs.1 => Address, out => Address, error => f32
            ) -> ());
            // Going there directly, the original forgets masks and details for a first bone that moves the model.
            let forgets = |layer: &Layer| match &layer.source {
                Source::Animation(playing) => {
                    let masks = playing.track_mask.is_some() || playing.bone_mask.is_some();
                    let first = playing.binding.bones[0].as_ref();
                    let fewer = first.is_some_and(|bound| bound.lod_error <= error);
                    playing.motion == Motion::FirstBone && (masks || fewer)
                }
                _ => false,
            };
            if !player.layers.iter().any(forgets) {
                self.check
                    .matrices("animated world", &world.bones, matrices);
            }

            if let [layer] = &player.layers[..]
                && let Source::Animation(playing) = &layer.source
                && playing.retarget.is_none()
                && playing.mirror.is_none()
                && playing.motion != Motion::FirstBone
                && layer.control.effective_weight() >= 0.2
            {
                // This way the original does set the parts.
                let error = [1.1, 3.3, 9.0][self.pick(3)];
                let lod = Lod {
                    error,
                    ..Lod::default()
                };
                player.world(skeleton, &root.0, &lod, &mut pose, &mut world);
                call!(original, "GrannySampleModelAnimationsAcceleratedLOD", (
                    instance => Address, whole => i32, root.0.as_ptr() => In, theirs.1 => Address, out => Address, error => f32
                ) -> ());
                self.check.matrices("fading world", &world.bones, matrices);
            }

            let mut set = BoneSet::new(count);
            for _ in 0..3 {
                let bone = self.pick(count);
                set.add(skeleton, bone);
            }
            let list: Vec<_> = set.bones().iter().map(|&bone| bone as i32).collect();
            let theirs = TheirPose::new(original, list.len());
            call!(original, "GrannySampleModelAnimationsLODSparse", (
                instance => Address, 0 => i32, list.len() as i32 => i32, theirs.1 => Address, 0.0 => f32, list.as_ptr() => Ints
            ) -> ());
            self.check
                .pose("animated set", &player.pose_set(skeleton, &set), &theirs);

            let backwards = (self.random)() < 0.3;
            let own = player.movement(step, backwards);
            let mut movement = [[0.0f32; 3]; 2];
            let [position, turn] = &mut movement;
            call!(original, "GrannyGetRootMotionVectors", (
                instance => Address, step => f32, position.as_mut_ptr() => Out, turn.as_mut_ptr() => Out, backwards => bool
            ) -> ());
            self.check
                .floats("movement", own.as_flattened(), movement.as_flattened());
            let mut moved = [0.0f32; 16];
            call!(original, "GrannyUpdateModelMatrix", (
                instance => Address, step => f32, root.0.as_ptr() => In, moved.as_mut_ptr() => Out, backwards => bool
            ) -> ());
            self.check
                .floats("model after movement", &move_model(&root.0, &own), &moved);
            call!(original, "GrannyApplyRootMotionVectorsToMatrix", (
                root.0.as_ptr() => In, movement[0].as_ptr() => In, movement[1].as_ptr() => In, moved.as_mut_ptr() => Out
            ) -> ());
            self.check
                .floats("moved model", &move_model(&root.0, &movement), &moved);
            if movement[1] != [0.0; 3] {
                let (mut own, other) = self.some_pose(skeleton, scene.their_skeleton, None);
                move_first_bone(&mut own, &movement);
                call!(original, "GrannyApplyRootMotionVectorsToLocalPose", (
                    other.1 => Address, movement[0].as_ptr() => In, movement[1].as_ptr() => In
                ) -> ());
                self.check.pose("moved first bone", &own, &other);
            }
        }
        for control in controls {
            call!(original, "GrannyFreeControl", (control => Address) -> ());
        }
        call!(original, "GrannyFreeModelInstance", (instance => Address) -> ());
        call!(original, "GrannyFreeWorldPose", (out => Address) -> ());
        for mask in masks {
            call!(original, "GrannyFreeTrackMask", (mask => Address) -> ());
        }
        call!(original, "GrannyFlushAllUnusedAnimationBindings", () -> ());
        self.check.place = place;
        self.check.rough = false;
    }
}

unsafe extern "system" fn other_side(
    name: *const c_char,
    out: *mut c_char,
    size: i32,
    _: Address,
) -> bool {
    let name = unsafe { std::ffi::CStr::from_ptr(name) }.to_str().unwrap();
    let name = CString::new(swap_sides(name)).unwrap();
    let bytes = name.as_bytes_with_nul();
    assert!(bytes.len() <= size as usize);
    unsafe { ptr::copy_nonoverlapping(bytes.as_ptr().cast(), out, bytes.len()) };
    true
}

fn swap_sides(name: &str) -> String {
    let name = name
        .replace(" L ", " \0 ")
        .replace(" R ", " L ")
        .replace(" \0 ", " R ");
    match name.strip_suffix("_L") {
        Some(start) => format!("{start}_R"),
        None => match name.strip_suffix("_R") {
            Some(start) => format!("{start}_L"),
            None => name,
        },
    }
}

fn some_mirror(bench: &mut Bench, scene: &Scene) -> (Mirror, Address) {
    let original = bench.original;
    let (skeleton, count) = (scene.skeleton, scene.skeleton.bones.len());
    let axis = bench.pick(3);
    let theirs = call!(original, "GrannyNewMirrorSpecification", (count as i32 => i32, axis as i32 => i32) -> Address);
    let mut own = Mirror::new(count, AXES[axis]);
    if (bench.random)() < 0.8 {
        let good = call!(original, "GrannyBuildMirroringIndices", (
            theirs => Address, scene.their_skeleton => Address, other_side as *const () as Address => Address, ptr::null() => Address
        ) -> bool);
        let other = Mirror::for_skeleton(skeleton, AXES[axis], |name| Some(swap_sides(name)));
        bench
            .check
            .that("sides found", other.is_some() == good, || format!("{good}"));
        if let Some(other) = other {
            own = other;
        } else {
            // It stopped somewhere on the way.
            let sides = pointer_at(theirs, 8);
            for i in 0..count {
                put(sides, i * 2, i as u16);
            }
        }
    }
    let (sides, flips) = (pointer_at(theirs, 8), pointer_at(theirs, 16));
    for (i, (other, flip)) in own.bones.iter().enumerate() {
        let their_side = unsafe { sides.add(i * 2).cast::<u16>().read_unaligned() };
        let their_flip = AXES[usize::from(unsafe { *flips.add(i) })];
        let good = (*other, *flip) == (usize::from(their_side), their_flip);
        bench.check.that("sides", good, || {
            format!("{other} {flip:?}, not {their_side} {their_flip:?}")
        });
    }
    let (mut pose, other) = bench.some_pose(skeleton, scene.their_skeleton, None);
    let flat = flat(skeleton, &pose);
    own.pose(skeleton, &mut pose);
    call!(original, "GrannyMirrorLocalPose", (theirs => Address, scene.their_skeleton => Address, other.1 => Address) -> bool);
    if !flat {
        bench.check.pose("mirrored", &pose, &other);
    }
    (own, theirs)
}

#[test]
#[ignore = "needs GRANNY_DLL and GRANNY_FILES"]
fn plays_like_the_original() {
    let original = Original::load();
    let types = Types::standard();
    let info = types.named("FileInfo").unwrap();
    let target = original.exported_type("GrannyFileInfoType");
    let mut bench = Bench {
        original: &original,
        check: Check::default(),
        random: Box::new(random(9)),
    };
    let (mut played, mut alone) = (0, 0);
    for path in common::files() {
        let data = fs::read(&path).unwrap();
        let file = File::read(&data, Limits::default()).unwrap();
        let tree = Tree::with_budget(&file, usize::MAX);
        if path.extension().unwrap() != "gr2" || numbered(&tree) {
            continue;
        }
        let ours = convert(&tree, &types, info).unwrap();
        let ours = Tree::with_budget(&ours, usize::MAX);
        let root = ours.root().unwrap();
        let animations = root.list("Animations").unwrap();
        if animations.is_empty() {
            continue;
        }
        let loaded = original.read(&data).unwrap();
        let theirs = original.convert_tree(loaded.root(), target);
        let place =
            |name: &str| pointer_at(theirs.object, types.find(info, name, 8).unwrap().1 + 4);
        let skeletons = root.list("Skeletons").unwrap();
        let mut skeletons: Vec<_> = skeletons
            .iter()
            .map(|skeleton| Skeleton::read(&skeleton.unwrap()).unwrap())
            .collect();
        for (i, skeleton) in skeletons.iter_mut().enumerate() {
            // Errors for the bones, which few files have.
            let theirs = pointer_at(place("Skeletons"), i * 8);
            let mut error = 10.0;
            let detailed = (bench.random)() < 0.5;
            skeleton.lod_type = detailed.into();
            put(theirs, 20, skeleton.lod_type);
            for (i, bone) in skeleton.bones.iter_mut().enumerate() {
                error *= 1.0 - (bench.random)() * 0.2;
                bone.lod_error = error;
                put(pointer_at(theirs, 12), i * BONE + 144, error);
            }
        }
        for (i, object) in animations.iter().enumerate() {
            let mut animation = Animation::read(&object.unwrap()).unwrap();
            let theirs = pointer_at(place("Animations"), i * 8);
            let mut kept = Kept::default();
            for (g, group) in animation.groups.iter_mut().enumerate() {
                let theirs = pointer_at(pointer_at(theirs, 24), g * 8);
                if (bench.random)() < 0.7 {
                    group.lod_errors = group
                        .tracks
                        .iter()
                        .map(|_| [0.0, 1.0, 3.0, 8.0][bench.pick(4)])
                        .collect();
                    put(theirs, 32, group.lod_errors.len() as i32);
                    put(theirs, 36, kept.keep(&group.lod_errors));
                }
                group.loop_translation = std::array::from_fn(|_| (bench.random)() * 5.0);
                put(theirs, 128, group.loop_translation);
                if (bench.random)() < 0.3 {
                    let mut v = [0.0f32; 12];
                    v.fill_with(&mut bench.random);
                    group.periodic_loop = Some(PeriodicLoop {
                        radius: v[0],
                        angle: v[1],
                        climb: v[2],
                        x: [v[3], v[4], v[5]],
                        y: [v[6], v[7], v[8]],
                        axis: [v[9], v[10], v[11]],
                    });
                    put(theirs, 140, kept.keep(&v));
                }
            }
            let animation = Arc::new(animation);
            for (g, group) in animation.groups.iter().enumerate() {
                let fits = |skeleton: &Skeleton| {
                    group
                        .tracks
                        .iter()
                        .filter(|track| skeleton.bone_named(&track.name).is_some())
                        .count()
                };
                let best = (0..skeletons.len())
                    .filter(|&s| fits(&skeletons[s]) > 0)
                    .max_by_key(|&s| fits(&skeletons[s]));
                let Some(s) = best else {
                    alone += 1;
                    continue;
                };
                bench.check.place = format!("{}, animation {i}, group {g}", path.display());
                let their_skeleton = pointer_at(place("Skeletons"), s * 8);
                let name = CString::new(group.name.as_str()).unwrap();
                let model = kept.model(name.as_ptr(), their_skeleton);
                let scene = Scene {
                    animation: &animation,
                    group: g,
                    skeleton: &skeletons[s],
                    theirs,
                    their_skeleton,
                    model,
                    name,
                };
                bench.find(&scene);
                for _ in 0..4 {
                    bench.play(&scene);
                }
                played += 1;
            }
        }
        original.free(theirs.object);
    }
    println!("{played} groups, {alone} without a skeleton");
    bench.check.finish();
}

#[test]
#[ignore = "needs GRANNY_DLL"]
fn keeps_time_like_the_original() {
    let original = Original::load();
    let mut bench = Bench {
        original: &original,
        check: Check::default(),
        random: Box::new(random(3)),
    };
    for round in 0..50_000 {
        bench.check.place = format!("control {round}");
        let (clock, duration) = ((bench.random)() * 10.0, (bench.random)() * 3.0 + 0.01);
        let mut own = Control::new(clock, duration);
        let theirs =
            call!(&original, "GrannyCreateControl", (clock => f32, duration => f32) -> Address);
        bench.control(&mut own, theirs);
        for _ in 0..12 {
            let v = (bench.random)();
            match bench.pick(12) {
                0 => {
                    own.complete_at(own.clock() + v);
                    call!(&original, "GrannyCompleteControlAt", (theirs => Address, own.clock() + v => f32) -> ());
                    if v < 0.5 {
                        own.end_follows_speed = true;
                        call!(&original, "GrannySetControlLocalCompletion", (theirs => Address, true => bool) -> ());
                    }
                }
                1 => {
                    own.ease_follows_speed = v < 0.5;
                    call!(&original, "GrannySetControlLocalEase", (theirs => Address, v < 0.5 => bool) -> ());
                }
                2 => {
                    let end = own.fade_in(v, v < 0.5);
                    let other = call!(&original, "GrannyEaseControlIn", (theirs => Address, v => f32, v < 0.5 => bool) -> f32);
                    bench.check.floats("fading", &[end], &[other]);
                }
                3 => {
                    let end = own.fade_out(v);
                    let other = call!(&original, "GrannyEaseControlOut", (theirs => Address, v => f32) -> f32);
                    bench.check.floats("fading", &[end], &[other]);
                }
                4 => {
                    own.active = v < 0.7;
                    call!(&original, "GrannySetControlActive", (theirs => Address, v < 0.7 => bool) -> ());
                }
                5 => {
                    own.shift_clock(v - 0.5);
                    call!(&original, "GrannyRecenterControlClocks", (theirs => Address, v - 0.5 => f32) -> ());
                }
                6 => {
                    let (now, then) = (own.clock(), own.clock() + v * 5.0);
                    own.aim(now, then, v * duration, 1);
                    call!(&original, "GrannySetControlTargetState", (theirs => Address, now => f32, then => f32, v * duration => f32, 1 => i32) -> ());
                }
                7 => {
                    own.set_time(v * duration);
                    call!(&original, "GrannySetControlRawLocalClock", (theirs => Address, v * duration => f32) -> ());
                }
                8 => bench.control(&mut own, theirs),
                _ => {
                    let clock = own.clock() + v * 4.0 - 0.5;
                    own.set_clock(clock);
                    call!(&original, "GrannySetControlClock", (theirs => Address, clock => f32) -> ());
                }
            }
            bench.same_control(&own, theirs);
        }
        call!(&original, "GrannyFreeControl", (theirs => Address) -> ());
    }
    bench.check.finish();
}
