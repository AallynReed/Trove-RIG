//! Poses: where each bone is, seen from its parent.

use std::ops::Range;

use crate::mask::Mask;
use crate::matrix::{self, IDENTITY3, Matrix4};
use crate::quaternion::{self, Quaternion};
use crate::skeleton::{BoneSet, Lod, Skeleton};
use crate::transform::{ORIENTATION, POSITION, SCALE_SHEAR, Transform, mix};
use crate::world::WorldPose;

/// Something with less weight than this changes nothing.
pub(crate) const LEAST: f32 = 0.001;
/// Something with more weight than this replaces the other.
const MOST: f32 = 0.999;

/// A pose can be blended from any number of others: `begin`, then `add` for each bone of each, then `finish`.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    bones: Vec<PosedBone>,
    /// A bone that gathers less weight than this gets its rest pose for what is missing.
    pub least_weight: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PosedBone {
    pub weight: f32,
    pub local: Transform,
    /// Whether anything was added since `begin`.
    gathered: bool,
}

/// A quaternion and its negative turn the same way. This says which one goes into a blend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Same,
    Other,
    /// The one closer to the rest pose.
    Rest,
    /// The one closer to what the bone has already.
    Gathered,
}

impl Pose {
    /// Every bone right where its parent is.
    pub fn new(bones: usize) -> Self {
        let bone = PosedBone {
            weight: 0.0,
            local: Transform::IDENTITY,
            gathered: false,
        };
        Self {
            bones: vec![bone; bones],
            least_weight: 0.2,
        }
    }

    pub fn at_rest(skeleton: &Skeleton) -> Self {
        let mut pose = Self::new(skeleton.bones.len());
        pose.rest(skeleton, 0..skeleton.bones.len());
        pose
    }

    pub fn len(&self) -> usize {
        self.bones.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bones.is_empty()
    }

    pub fn bones(&self) -> &[PosedBone] {
        &self.bones
    }

    pub fn bones_mut(&mut self) -> &mut [PosedBone] {
        &mut self.bones
    }

    pub fn rest(&mut self, skeleton: &Skeleton, bones: Range<usize>) {
        for i in bones {
            self.bones[i] = PosedBone::rest(&skeleton.bones[i].local);
        }
    }

    pub fn copy(&mut self, from: &Self, bones: Range<usize>) {
        self.bones[bones.clone()].copy_from_slice(&from.bones[bones]);
    }

    pub fn scale_weights(&mut self, by: f32) {
        for bone in &mut self.bones {
            bone.weight *= by;
        }
    }

    pub fn begin(&mut self) {
        for bone in &mut self.bones {
            bone.gathered = false;
        }
    }

    /// Adds to one bone. `rest` is where that bone rests.
    pub fn add(&mut self, bone: usize, weight: f32, side: Side, rest: &Transform, new: &Transform) {
        self.bones[bone].add(weight, side, rest, new);
    }

    pub fn finish(&mut self, skeleton: &Skeleton) {
        self.finish_lod(
            skeleton,
            self.bones.len(),
            &Lod {
                error: 0.0,
                ..Lod::default()
            },
        );
    }

    /// Bones from `needed` on go to their rest pose, others the more the less they matter.
    pub fn finish_lod(&mut self, skeleton: &Skeleton, needed: usize, lod: &Lod) {
        self.finish_with(skeleton, |i| i, needed, lod);
    }

    /// For a pose that only has the bones of a set.
    pub fn finish_set(&mut self, skeleton: &Skeleton, set: &BoneSet) {
        let all = self.bones.len();
        self.finish_with(
            skeleton,
            |i| set.bones()[i],
            all,
            &Lod {
                error: 0.0,
                ..Lod::default()
            },
        );
    }

    fn finish_with(
        &mut self,
        skeleton: &Skeleton,
        of: impl Fn(usize) -> usize,
        needed: usize,
        lod: &Lod,
    ) {
        for (i, posed) in self.bones.iter_mut().enumerate() {
            let bone = &skeleton.bones[of(i)];
            if !posed.gathered || i >= needed {
                *posed = PosedBone::rest(&bone.local);
                continue;
            }
            if posed.weight < self.least_weight {
                let missing = self.least_weight - posed.weight;
                posed.add(missing, Side::Gathered, &bone.local, &bone.local);
            }
            let rest = if skeleton.lod_type == 0 {
                0.0
            } else {
                lod.rest(bone.lod_error)
            };
            if rest >= 0.99 {
                *posed = PosedBone::rest(&bone.local);
            } else if rest > 0.0 {
                let weight = posed.weight / (1.0 - rest) * rest;
                posed.add(weight, Side::Rest, &bone.local, &bone.local);
            }
            let local = &mut posed.local;
            if posed.weight != 1.0 {
                let scale = 1.0 / posed.weight;
                local.position = local.position.map(|v| scale * v);
                local.scale_shear = local.scale_shear.map(|v| scale * v);
            }
            local.orientation = nearly_unit(local.orientation);
        }
    }

    /// Moves this pose towards another. Nothing happens when `t` is not between 0 and 1.
    ///
    /// With `near`, both orientations go in on the side of that skeleton's rest pose.
    pub fn blend(&mut self, other: &Self, t: f32, near: Option<&Skeleton>, bones: Range<usize>) {
        if t <= LEAST || !(0.0..=1.0).contains(&t) {
            return;
        }
        if t >= MOST {
            return self.copy(other, bones);
        }
        for i in bones {
            let (own, other) = (&mut self.bones[i], &other.bones[i]);
            let t = t * other.weight;
            own.local = match near {
                Some(skeleton) => {
                    let near = &skeleton.bones[i].local.orientation;
                    own.local.blend_near(&other.local, t, near)
                }
                None => own.local.blend(&other.local, t),
            };
        }
    }

    /// Moves each bone towards another pose by its weight in the mask, stretched to go from `low` to `high`. Without a
    /// mask, all go by `high`.
    pub fn blend_masked(&mut self, other: &Self, low: f32, high: f32, mask: Option<&Mask>) {
        self.blend_masked_with(other, low, high, mask, |i| i);
    }

    /// The same for poses that only have the bones of a set.
    pub fn blend_masked_set(
        &mut self,
        other: &Self,
        low: f32,
        high: f32,
        mask: Option<&Mask>,
        set: &BoneSet,
    ) {
        self.blend_masked_with(other, low, high, mask, |i| set.bones()[i]);
    }

    fn blend_masked_with(
        &mut self,
        other: &Self,
        low: f32,
        high: f32,
        mut mask: Option<&Mask>,
        of: impl Fn(usize) -> usize,
    ) {
        let low = if mask.is_some() { low } else { high };
        if (high - low).abs() < LEAST {
            mask = None;
            if low < LEAST {
                return;
            }
            if low > MOST {
                return self.clone_from(other);
            }
        }
        for (i, (own, other)) in self.bones.iter_mut().zip(&other.bones).enumerate() {
            let t = mask.map_or(high, |mask| mask.get(of(i)) * (high - low) + low);
            if t >= MOST {
                *own = *other;
            } else if t > LEAST {
                own.shift(&other.local, t);
            }
        }
    }

    /// Adds what changes from `base` to `pose`. Nothing happens when `weight` is not between 0 and 1, or to a bone that
    /// `base` makes flat.
    pub fn add_difference(
        &mut self,
        pose: &Self,
        base: &Self,
        weight: f32,
        mask: Option<&Mask>,
        bones: Range<usize>,
    ) {
        if !(0.0..=1.0).contains(&weight) {
            return;
        }
        for i in bones {
            let t = mask.map_or(weight, |mask| mask.get(i) * weight);
            if t <= LEAST || t.is_nan() {
                continue;
            }
            let Some(back) = base.bones[i].local.inverse() else {
                continue;
            };
            let mut change = back.multiply(&pose.bones[i].local);
            if t < MOST {
                change = Transform::IDENTITY.blend(&change, t);
            }
            let own = &mut self.bones[i].local;
            *own = own.multiply(&change);
        }
    }

    /// Where a bone is in the world.
    pub fn world_matrix(
        &self,
        skeleton: &Skeleton,
        bone: usize,
        root: Option<&Matrix4>,
    ) -> Matrix4 {
        self.world_matrix_with(skeleton, bone, root, |i| i)
    }

    /// The same for a pose that only has the bones of a set. The bone has to be in it.
    pub fn world_matrix_set(
        &self,
        skeleton: &Skeleton,
        bone: usize,
        root: Option<&Matrix4>,
        set: &BoneSet,
    ) -> Matrix4 {
        self.world_matrix_with(skeleton, bone, root, |i| {
            set.place(i).expect("the set has all parents")
        })
    }

    fn world_matrix_with(
        &self,
        skeleton: &Skeleton,
        bone: usize,
        root: Option<&Matrix4>,
        of: impl Fn(usize) -> usize,
    ) -> Matrix4 {
        let mut world = matrix::IDENTITY4;
        for bone in skeleton.upwards(bone, None) {
            world = matrix::multiply4x3(&world, &self.bones[of(bone)].local.matrix4());
        }
        match root {
            Some(root) => matrix::multiply4x3(&world, root),
            None => world,
        }
    }

    /// Where the model has to be for a bone to end up at `target`. `None` if the pose makes the bone flat.
    pub fn attachment(
        &self,
        skeleton: &Skeleton,
        bone: usize,
        target: Option<&Matrix4>,
    ) -> Option<Matrix4> {
        let back = matrix::invert4x3(&self.world_matrix(skeleton, bone, None))?;
        Some(match target {
            Some(target) => matrix::multiply4x3(&back, target),
            None => back,
        })
    }

    /// Takes the pose from matrices. False if some bones couldn't be done because they or their parents are flat.
    pub fn from_world(
        &mut self,
        skeleton: &Skeleton,
        world: &WorldPose,
        root: &Matrix4,
        bones: Range<usize>,
    ) -> bool {
        self.set_from_world(skeleton, world, root, bones, |local| {
            let m = [
                local[0], local[4], local[8], local[1], local[5], local[9], local[2], local[6],
                local[10],
            ];
            let parts = matrix::polar(&m, 1e-5)?;
            let orientation = unit(quaternion::from_matrix(&parts.rotation));
            let mut new = Transform::new(
                [local[12], local[13], local[14]],
                orientation,
                parts.stretch,
            );
            new.find_parts();
            Some(new)
        })
    }

    /// The same for matrices without scale and shear.
    pub fn from_rigid_world(
        &mut self,
        skeleton: &Skeleton,
        world: &WorldPose,
        root: &Matrix4,
        bones: Range<usize>,
    ) -> bool {
        self.set_from_world(skeleton, world, root, bones, |local| {
            let m = [
                local[0], local[4], local[8], local[1], local[5], local[9], local[2], local[6],
                local[10],
            ];
            Some(Transform {
                parts: POSITION | ORIENTATION,
                position: [local[12], local[13], local[14]],
                orientation: unit(quaternion::from_matrix(&m)),
                scale_shear: IDENTITY3,
            })
        })
    }

    fn set_from_world(
        &mut self,
        skeleton: &Skeleton,
        world: &WorldPose,
        root: &Matrix4,
        bones: Range<usize>,
        take_apart: impl Fn(&Matrix4) -> Option<Transform>,
    ) -> bool {
        let mut all = true;
        for i in bones {
            let parent = skeleton.bones[i]
                .parent
                .map_or(root, |parent| &world.bones[parent]);
            let local = matrix::invert4x3(parent)
                .and_then(|back| take_apart(&matrix::multiply4x3(&world.bones[i], &back)));
            let whole = |t: &Transform| {
                let mut all = t
                    .position
                    .iter()
                    .chain(&t.orientation)
                    .chain(&t.scale_shear);
                all.all(|v| v.is_finite())
            };
            match local.filter(whole) {
                Some(local) => self.bones[i].local = local,
                None => all = false,
            }
        }
        all
    }

    /// Makes a whole pose from one with the bones of a set. Others get their rest pose.
    pub fn expand(&self, skeleton: &Skeleton, set: &BoneSet, out: &mut Self) {
        for (i, (bone, out)) in skeleton.bones.iter().zip(&mut out.bones).enumerate() {
            out.local = set
                .place(i)
                .map_or(bone.local, |place| self.bones[place].local);
        }
    }
}

impl PosedBone {
    fn rest(rest: &Transform) -> Self {
        Self {
            weight: 1.0,
            local: *rest,
            gathered: false,
        }
    }

    fn add(&mut self, weight: f32, side: Side, rest: &Transform, new: &Transform) {
        let other = match side {
            Side::Same => false,
            Side::Other => true,
            Side::Gathered if self.gathered => {
                quaternion::dot(&self.local.orientation, &new.orientation) < 0.0
            }
            Side::Rest | Side::Gathered => {
                quaternion::dot(&rest.orientation, &new.orientation) < 0.0
            }
        };
        let signed = if other { -weight } else { weight };
        if !self.gathered {
            *self = Self {
                weight,
                local: Transform {
                    parts: new.parts,
                    position: new.position.map(|v| weight * v),
                    orientation: new.orientation.map(|v| signed * v),
                    scale_shear: new.scale_shear.map(|v| weight * v),
                },
                gathered: true,
            };
            return;
        }
        self.weight += weight;
        let own = &mut self.local;
        own.parts |= new.parts;
        own.position = plus(weight, &new.position, &own.position);
        own.orientation = plus(signed, &new.orientation, &own.orientation);
        own.scale_shear = plus(weight, &new.scale_shear, &own.scale_shear);
    }

    /// Unlike `Transform::blend`, a part that neither has stays as it is.
    fn shift(&mut self, other: &Transform, t: f32) {
        let own = &mut self.local;
        own.parts |= other.parts;
        let from = 1.0 - t;
        if own.has(POSITION) {
            own.position = mix(from, &own.position, t, &other.position);
        }
        if own.has(ORIENTATION) {
            let far = quaternion::dot(&own.orientation, &other.orientation) < 0.0;
            let to = if far { -t } else { t };
            own.orientation = unit_or_zero(mix(from, &own.orientation, to, &other.orientation));
        }
        if own.has(SCALE_SHEAR) {
            own.scale_shear = mix(from, &own.scale_shear, t, &other.scale_shear);
        }
    }
}

fn plus<const N: usize>(t: f32, new: &[f32; N], own: &[f32; N]) -> [f32; N] {
    std::array::from_fn(|i| t * new[i] + own[i])
}

fn unit(q: Quaternion) -> Quaternion {
    let scale = 1.0 / quaternion::dot(&q, &q).sqrt();
    q.map(|v| v * scale)
}

fn unit_or_zero(q: Quaternion) -> Quaternion {
    match quaternion::dot(&q, &q).sqrt() {
        length if length > 1e-5 => q.map(|v| 1.0 / length * v),
        _ => [0.0; 4],
    }
}

/// Close to a length of 1, two steps towards it are enough.
fn nearly_unit(q: Quaternion) -> Quaternion {
    let square = quaternion::dot(&q, &q);
    if !(0.9..=1.1).contains(&square) {
        return unit(q);
    }
    let step = 3.0 - square;
    let scale = (12.0 - step * step * square) * 0.0625 * step;
    q.map(|v| v * scale)
}
