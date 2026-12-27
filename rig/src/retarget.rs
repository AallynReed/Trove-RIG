//! Lets a model use the movements of another one with bones of the same names but other sizes.

use crate::matrix;
use crate::pose::Pose;
use crate::quaternion;
use crate::skeleton::Skeleton;
use crate::transform::{ORIENTATION, POSITION, SCALE_SHEAR, Transform};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Retarget {
    /// For each bone of the target, the bone that moves it and what to do with that movement. Bones that nothing
    /// moves have their rest pose here.
    pub bones: Vec<(Option<usize>, Transform)>,
}

impl Retarget {
    pub fn new(from: &Skeleton, to: &Skeleton) -> Self {
        let bones = to.bones.iter().map(|bone| {
            let source = from.bone_named(&bone.name);
            let back = source.and_then(|source| from.bones[source].local.inverse());
            match back {
                Some(back) => (source, bone.local.multiply(&back)),
                None => (None, bone.local),
            }
        });
        Self {
            bones: bones.collect(),
        }
    }

    /// Fills `out`, a pose of the target.
    pub fn pose(&self, from: &Pose, out: &mut Pose) {
        for (bone, (source, change)) in out.bones_mut().iter_mut().zip(&self.bones) {
            match source {
                Some(source) => {
                    let source = &from.bones()[*source];
                    bone.weight = source.weight;
                    bone.local = rebase(&source.local, change);
                }
                None => {
                    bone.weight = 1.0;
                    bone.local = *change;
                }
            }
        }
    }
}

/// Moves and turns something by `change`. What scales it stays along its own axes.
pub(crate) fn rebase(local: &Transform, change: &Transform) -> Transform {
    let mut position = local.position;
    if change.has(SCALE_SHEAR) {
        position = matrix::apply3(&change.scale_shear, &position);
    }
    if change.has(ORIENTATION) {
        position = quaternion::rotate(&change.orientation, &position);
    }
    let position = std::array::from_fn(|i| position[i] + change.position[i]);
    let orientation = quaternion::multiply(&change.orientation, &local.orientation);
    if !local.has(SCALE_SHEAR) && !change.has(SCALE_SHEAR) {
        return Transform {
            parts: POSITION | ORIENTATION,
            position,
            orientation,
            ..Transform::IDENTITY
        };
    }
    let back = Transform {
        parts: ORIENTATION | SCALE_SHEAR,
        orientation: quaternion::conjugate(change.orientation),
        scale_shear: local.scale_shear,
        ..Transform::IDENTITY
    };
    Transform::new(position, orientation, change.multiply(&back).scale_shear)
}
