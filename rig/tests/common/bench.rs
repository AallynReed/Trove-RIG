//! Made up poses and masks for both, and a count of what is the same.

use std::collections::BTreeMap;
use std::{ptr, slice};

use trove_rig::matrix::Matrix4;
use trove_rig::pose::{PosedBone, Side};
use trove_rig::skeleton::Lod;
use trove_rig::transform::{ORIENTATION, POSITION, SCALE_SHEAR, Transform};
use trove_rig::{Mask, Pose, Skeleton};

use super::original::{Original, call, pointer};

pub type Address = *const u8;
pub type In = *const f32;
pub type Out = *mut f32;
pub type Ints = *const i32;

pub const BONE: usize = 164;
pub const SIDES: [Side; 4] = [Side::Same, Side::Other, Side::Rest, Side::Gathered];

#[derive(Default)]
pub struct Check {
    pub counts: BTreeMap<&'static str, [usize; 2]>,
    pub place: String,
    /// Where the original has no certain result.
    pub rough: bool,
    pub only_close: usize,
}

impl Check {
    pub fn that(&mut self, what: &'static str, good: bool, detail: impl FnOnce() -> String) {
        let counts = self.counts.entry(what).or_default();
        counts[usize::from(!good)] += 1;
        if !good && counts[1] < 4 {
            println!("{what}, {}: {}", self.place, detail());
        }
    }

    pub fn floats(&mut self, what: &'static str, ours: &[f32], theirs: &[f32]) {
        let same = |(a, b): (&f32, &f32)| {
            (a + 0.0).to_bits() == (b + 0.0).to_bits() || a.is_nan() && b.is_nan()
        };
        let close = |(a, b): (&f32, &f32)| (a - b).abs() <= 1e-3 * a.abs().max(1.0);
        assert_eq!(ours.len(), theirs.len());
        let mut good = ours.iter().zip(theirs).all(same);
        if !good && self.rough && ours.iter().zip(theirs).all(close) {
            self.only_close += 1;
            good = true;
        }
        self.that(what, good, || {
            let pairs = ours.iter().zip(theirs).enumerate();
            let wrong: Vec<_> = pairs.filter(|(_, pair)| !same(*pair)).collect();
            format!("{wrong:?} of {}", ours.len())
        });
    }

    pub fn pose(&mut self, what: &'static str, ours: &Pose, theirs: &TheirPose) {
        for (i, own) in ours.bones().iter().enumerate() {
            let (weight, local) = theirs.bone(i);
            let [ours, theirs] =
                [(own.weight, own.local), (weight, local)].map(|(weight, local)| {
                    let mut all = vec![weight, local.parts as f32];
                    all.extend(local.position);
                    all.extend(local.orientation);
                    all.extend(local.scale_shear);
                    all
                });
            self.floats(what, &ours, &theirs);
        }
    }

    pub fn matrices(&mut self, what: &'static str, ours: &[Matrix4], theirs: *const Matrix4) {
        let theirs = unsafe { slice::from_raw_parts(theirs, ours.len()) };
        for (ours, theirs) in ours.iter().zip(theirs) {
            self.floats(what, ours, theirs);
        }
    }

    pub fn finish(self) {
        for (what, [good, bad]) in &self.counts {
            println!("{what}: {good} good, {bad} bad");
        }
        println!("{} good ones are only close", self.only_close);
        assert!(self.counts.values().all(|counts| counts[1] == 0));
    }
}

pub struct TheirPose<'a>(pub &'a Original, pub Address);

impl<'a> TheirPose<'a> {
    pub fn new(original: &'a Original, bones: usize) -> Self {
        Self(
            original,
            call!(original, "GrannyNewLocalPose", (bones as i32 => i32) -> Address),
        )
    }

    pub fn bone(&self, i: usize) -> (f32, Transform) {
        let at = call!(self.0, "GrannyGetLocalPoseTransform", (self.1 => Address, i as i32 => i32) -> *const Transform);
        unsafe {
            (
                at.byte_sub(8).cast::<f32>().read_unaligned(),
                at.read_unaligned(),
            )
        }
    }

    pub fn copy(&self, from: &Self) {
        call!(self.0, "GrannyCopyLocalPose", (from.1 => Address, self.1 => Address) -> ());
    }
}

impl Drop for TheirPose<'_> {
    fn drop(&mut self) {
        call!(self.0, "GrannyFreeLocalPose", (self.1 => Address) -> ());
    }
}

/// Memory where the original's faster functions want it.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct Aligned(pub Matrix4);

pub fn some_transform(random: &mut impl FnMut() -> f32) -> Transform {
    let mut row = |scale: f32| (random() * 2.0 - 1.0) * scale;
    let mut new = Transform::IDENTITY;
    new.parts = (row(4.0) + 4.0) as u32;
    if new.has(POSITION) {
        new.position = std::array::from_fn(|_| row(10.0));
    }
    if new.has(ORIENTATION) {
        let q: [f32; 4] = std::array::from_fn(|_| row(1.0));
        let length = q.iter().map(|v| v * v).sum::<f32>().sqrt();
        new.orientation = q.map(|v| v / length);
    }
    if new.has(SCALE_SHEAR) {
        for (i, v) in new.scale_shear.iter_mut().enumerate() {
            *v = f32::from(u8::from(i % 4 == 0)) + row(0.3);
        }
    }
    new
}

pub struct Bench<'a> {
    pub original: &'a Original,
    pub check: Check,
    pub random: Box<dyn FnMut() -> f32>,
}

impl<'a> Bench<'a> {
    /// The same made up pose twice. Opposite rotations can cancel out, which leaves no pose to go on with.
    pub fn some_pose(
        &mut self,
        skeleton: &Skeleton,
        theirs: Address,
        lod: Option<(usize, Lod)>,
    ) -> (Pose, TheirPose<'a>) {
        loop {
            let (own, other) = self.try_pose(skeleton, theirs, lod);
            self.check.pose("gathered", &own, &other);
            let whole = |bone: &PosedBone| bone.local.orientation[0].is_finite();
            if own.bones().iter().all(whole) {
                return (own, other);
            }
        }
    }

    pub fn try_pose(
        &mut self,
        skeleton: &Skeleton,
        theirs: Address,
        lod: Option<(usize, Lod)>,
    ) -> (Pose, TheirPose<'a>) {
        let count = skeleton.bones.len();
        let (mut own, other) = (Pose::new(count), TheirPose::new(self.original, count));
        let (original, random) = (self.original, &mut self.random);
        own.begin();
        call!(original, "GrannyBeginLocalPoseAccumulation", (
            other.1 => Address, 0 => i32, count as i32 => i32, ptr::null() => Ints
        ) -> ());
        for (bone, own_bone) in skeleton.bones.iter().enumerate() {
            for _ in 0..(random() * 4.0) as usize {
                let (new, side) = (some_transform(random), SIDES[(random() * 4.0) as usize]);
                let weight = if random() < 0.2 { 1.0 } else { random() * 0.5 };
                own.add(bone, weight, side, &own_bone.local, &new);
                call!(original, "GrannyAccumulateLocalTransform", (
                    other.1 => Address, bone as i32 => i32, bone as i32 => i32, weight => f32, theirs => Address,
                    side as i32 => i32, &new => *const Transform
                ) -> ());
            }
        }
        match lod {
            None => {
                own.finish(skeleton);
                call!(original, "GrannyEndLocalPoseAccumulation", (
                    other.1 => Address, 0 => i32, count as i32 => i32, theirs => Address, ptr::null() => Ints
                ) -> ());
            }
            Some((needed, lod)) => {
                own.finish_lod(skeleton, needed, &lod);
                call!(original, "GrannyEndLocalPoseAccumulationLOD", (
                    other.1 => Address, 0 => i32, count as i32 => i32, 0 => i32, needed as i32 => i32,
                    theirs => Address, lod.error => f32, ptr::null() => Ints
                ) -> ());
            }
        }
        (own, other)
    }

    pub fn some_mask(&mut self, count: usize) -> (Mask, Address) {
        let (original, random) = (self.original, &mut self.random);
        let default = random();
        let mut own = Mask::new(count, default);
        let other =
            call!(original, "GrannyNewTrackMask", (default => f32, count as i32 => i32) -> Address);
        for (i, own) in own.weights.iter_mut().enumerate() {
            if random() < 0.7 {
                let weight = (random() * 1.2 - 0.1).clamp(0.0, 1.0);
                *own = weight;
                call!(original, "GrannySetTrackMaskBoneWeight", (other => Address, i as i32 => i32, weight => f32) -> ());
            }
        }
        (own, other)
    }

    pub fn mask(&mut self, what: &'static str, ours: &Mask, theirs: Address) {
        let weight = |i: usize| call!(self.original, "GrannyGetTrackMaskBoneWeight", (theirs => Address, i as i32 => i32) -> f32);
        let count = ours.weights.len() + 1;
        let theirs: Vec<_> = (0..count).map(weight).collect();
        let ours: Vec<_> = (0..count).map(|i| ours.get(i)).collect();
        self.check.floats(what, &ours, &theirs);
    }

    pub fn some_root(&mut self) -> Aligned {
        let mut root = some_transform(&mut self.random);
        root.parts = 7;
        Aligned(root.matrix4())
    }

    pub fn pick(&mut self, count: usize) -> usize {
        ((self.random)() * count as f32) as usize
    }
}

pub fn pointer_at(at: Address, by: usize) -> Address {
    unsafe { pointer(at.wrapping_add(by)) }
}
