//! Swaps left and right.

use crate::mask::Mask;
use crate::matrix;
use crate::pose::Pose;
use crate::quaternion;
use crate::skeleton::{Skeleton, chain_up};
use crate::transform::{SCALE_SHEAR, Transform};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
    All,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mirror {
    pub axis: Axis,
    /// For each bone the one on the other side, which can be itself, and the axis of the bone that has to be flipped to
    /// make its mirrored axes ones that a rotation can give.
    pub bones: Vec<(usize, Axis)>,
}

impl Mirror {
    /// Bones stay on their side.
    pub fn new(bones: usize, axis: Axis) -> Self {
        Self {
            axis,
            bones: (0..bones).map(|bone| (bone, axis)).collect(),
        }
    }

    /// `other` gives the name of the bone on the other side. `None` if there is no such bone for one of them.
    pub fn for_skeleton(
        skeleton: &Skeleton,
        axis: Axis,
        other: impl Fn(&str) -> Option<String>,
    ) -> Option<Self> {
        let model = in_model(skeleton, |i| skeleton.bones[i].local);
        let sides = skeleton
            .bones
            .iter()
            .map(|bone| skeleton.bone_named_like(&other(&bone.name)?));
        let sides: Vec<usize> = sides.collect::<Option<_>>()?;
        let axes = |bone: usize| matrix::transpose3(&model[bone].matrix3());
        let bones = sides.iter().enumerate().map(|(bone, &other)| {
            let (mut own, other_axes) = (axes(bone), axes(other));
            for (i, v) in own.iter_mut().enumerate() {
                if axis == Axis::All || i % 3 == axis as usize {
                    *v = -*v;
                }
            }
            let turned = |i: usize| {
                (0..3)
                    .map(|j| own[i * 3 + j] * other_axes[i * 3 + j])
                    .sum::<f32>()
                    < 0.0
            };
            let flip = match [turned(0), turned(1), turned(2)] {
                [false, false, _] => Axis::Z,
                [false, true, _] => Axis::Y,
                [true, true, true] => Axis::All,
                [true, ..] => Axis::X,
            };
            (other, flip)
        });
        let bones = bones.collect();
        Some(Self { axis, bones })
    }

    pub fn pose(&self, skeleton: &Skeleton, pose: &mut Pose) {
        let mut locals: Vec<_> = pose.bones().iter().map(|bone| bone.local).collect();
        self.transforms(skeleton, &mut locals, None);
        for (bone, local) in pose.bones_mut().iter_mut().zip(locals) {
            bone.local = local;
        }
    }

    /// Only does bones with any weight in the mask, and those above them.
    pub fn transforms(&self, skeleton: &Skeleton, locals: &mut [Transform], mask: Option<&Mask>) {
        let mut model = in_model(skeleton, |i| locals[i]);
        let mut wanted = vec![mask.is_none(); model.len()];
        for bone in (0..model.len()).filter(|&bone| mask.is_some_and(|mask| mask.get(bone) != 0.0))
        {
            for bone in skeleton.upwards(bone, None) {
                wanted[bone] = true;
            }
        }
        for bone in 0..model.len() {
            let (other, flip) = self.bones[bone];
            if other < bone {
                continue;
            }
            let mut turn = |bone: usize, flip| model[bone] = self.turn(&model[bone], flip);
            if wanted[other] {
                turn(bone, flip);
            }
            if other != bone && wanted[bone] {
                turn(other, self.bones[other].1);
            }
            model.swap(bone, other);
        }
        for bone in (0..model.len()).filter(|&bone| wanted[bone]) {
            locals[bone] = match skeleton.bones[bone].parent {
                None => model[bone],
                Some(parent) => match model[parent].inverse() {
                    Some(back) => back.multiply(&model[bone]),
                    None => continue,
                },
            };
        }
    }

    fn turn(&self, transform: &Transform, flip: Axis) -> Transform {
        let mut turned = flipper(self.axis).multiply(transform);
        let position = std::mem::take(&mut turned.position);
        let mut new = turned.multiply(&flipper(flip));
        new.position = position;
        if let Some(polar) = matrix::polar(&new.scale_shear, 1e-5) {
            let rest = quaternion::from_matrix(&polar.rotation);
            new.orientation = quaternion::multiply(&new.orientation, &rest);
            new.scale_shear = polar.stretch;
        }
        new.find_parts();
        new
    }
}

fn in_model(skeleton: &Skeleton, local: impl Fn(usize) -> Transform) -> Vec<Transform> {
    let mut all: Vec<_> = (0..skeleton.bones.len()).map(local).collect();
    chain_up(&mut all, |i| skeleton.bones[i].parent);
    all
}

fn flipper(axis: Axis) -> Transform {
    let mut flip = Transform {
        parts: SCALE_SHEAR,
        ..Transform::IDENTITY
    };
    for (i, at) in [Axis::X, Axis::Y, Axis::Z].into_iter().enumerate() {
        if axis == at || axis == Axis::All {
            flip.scale_shear[i * 4] = -1.0;
        }
    }
    flip
}
