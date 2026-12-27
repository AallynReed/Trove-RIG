//! Poses as matrices, for drawing.

use std::ops::Range;

use crate::matrix::{self, Matrix4};
use crate::pose::Pose;
use crate::skeleton::{BoneSet, Skeleton};
use crate::transform::{ORIENTATION, POSITION, SCALE_SHEAR, Transform};

/// Where each bone is in the world.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorldPose {
    pub bones: Vec<Matrix4>,
}

impl WorldPose {
    pub fn new(bones: usize) -> Self {
        Self {
            bones: vec![matrix::IDENTITY4; bones],
        }
    }

    /// `root` is where the model is.
    pub fn build(&mut self, skeleton: &Skeleton, pose: &Pose, root: &Matrix4, bones: Range<usize>) {
        self.build_lod(skeleton, pose, root, bones, pose.len());
    }

    /// Bones from `needed` on take their rest pose.
    pub fn build_lod(
        &mut self,
        skeleton: &Skeleton,
        pose: &Pose,
        root: &Matrix4,
        bones: Range<usize>,
        needed: usize,
    ) {
        for i in bones {
            let local = match i < needed {
                true => &pose.bones()[i].local,
                false => &skeleton.bones[i].local,
            };
            self.place(skeleton, i, local, root);
        }
    }

    /// For a pose that only has the bones of a set. The others rest.
    pub fn build_set(
        &mut self,
        skeleton: &Skeleton,
        pose: &Pose,
        set: &BoneSet,
        root: &Matrix4,
        bones: Range<usize>,
    ) {
        for i in bones {
            let local = match set.place(i) {
                Some(place) => &pose.bones()[place].local,
                None => &skeleton.bones[i].local,
            };
            self.place(skeleton, i, local, root);
        }
    }

    pub(crate) fn build_from(&mut self, skeleton: &Skeleton, locals: &[Transform], root: &Matrix4) {
        for (i, local) in locals.iter().enumerate() {
            self.place(skeleton, i, local, root);
        }
    }

    pub fn rest(&mut self, skeleton: &Skeleton, root: &Matrix4, bones: Range<usize>) {
        for i in bones {
            self.place(skeleton, i, &skeleton.bones[i].local, root);
        }
    }

    /// Does only a few bones, last one first, as `Skeleton::upwards` lists them.
    pub fn update_chain(
        &mut self,
        skeleton: &Skeleton,
        pose: &Pose,
        root: &Matrix4,
        chain: &[usize],
    ) {
        for &i in chain.iter().rev() {
            self.place(skeleton, i, &pose.bones()[i].local, root);
        }
    }

    /// Does a bone and everything that hangs from it.
    pub fn update_below(&mut self, skeleton: &Skeleton, pose: &Pose, root: &Matrix4, bone: usize) {
        let mut done = vec![false; skeleton.bones.len()];
        for i in bone..skeleton.bones.len() {
            if i == bone || skeleton.bones[i].parent.is_some_and(|parent| done[parent]) {
                self.place(skeleton, i, &pose.bones()[i].local, root);
                done[i] = true;
            }
        }
    }

    fn place(&mut self, skeleton: &Skeleton, i: usize, local: &Transform, root: &Matrix4) {
        let parent = skeleton.bones[i]
            .parent
            .map_or(root, |parent| &self.bones[parent]);
        self.bones[i] = below(parent, local);
    }

    /// What moves a vertex from where the model was built to where this bone takes it.
    pub fn skin_matrix(&self, skeleton: &Skeleton, bone: usize) -> Matrix4 {
        matrix::multiply4x3(&skeleton.bones[bone].inverse_world, &self.bones[bone])
    }
}

fn below(parent: &Matrix4, local: &Transform) -> Matrix4 {
    if local.has(ORIENTATION | SCALE_SHEAR) {
        return matrix::multiply4x3(&local.matrix4(), parent);
    }
    let mut world = *parent;
    if local.has(POSITION) {
        let [x, y, z] = local.position;
        for i in 0..3 {
            world[12 + i] = x * parent[i] + y * parent[4 + i] + z * parent[8 + i] + parent[12 + i];
        }
    }
    world
}
