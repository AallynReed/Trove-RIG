//! Bones and how they hang together.

use std::mem;

use crate::build::Fill;
use crate::error::{FileError, damaged};
use crate::extra::Extra;
use crate::matrix::{self, Matrix4};
use crate::names;
use crate::transform::Transform;
use crate::tree::Object;

/// What the errors of the bones are: none, a guess from how long the bones are, or measured on a mesh.
pub const NO_LOD: i32 = 0;
pub const ESTIMATED: i32 = 1;
pub const MEASURED: i32 = 2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skeleton {
    pub name: String,
    pub bones: Vec<Bone>,
    /// One of [`NO_LOD`], [`ESTIMATED`] and [`MEASURED`].
    pub lod_type: i32,
    pub extra: Option<Extra>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bone {
    pub name: String,
    /// Always a bone before this one.
    pub parent: Option<usize>,
    /// Where it rests, seen from its parent.
    pub local: Transform,
    /// Undoes where it rests in the model.
    pub inverse_world: Matrix4,
    /// How far off things get without this bone.
    pub lod_error: f32,
    pub extra: Option<Extra>,
}

/// The error that is allowed for something small or far away. Bones with an error between `fading * error` and `error`
/// go over to their rest pose, those below stay in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lod {
    pub error: f32,
    pub fading: f32,
}

impl Default for Lod {
    fn default() -> Self {
        Self {
            error: 0.0,
            fading: 0.8,
        }
    }
}

impl Lod {
    /// How much of the rest pose something with this error gets. Can be below 0 and above 1.
    pub fn rest(&self, error: f32) -> f32 {
        if self.error <= 0.0 || self.error.is_nan() {
            return 0.0;
        }
        (self.error - error) * (1.0 / (self.error - self.fading * self.error))
    }

    pub(crate) fn least(&self) -> f32 {
        if self.error > 0.0 {
            self.fading * self.error
        } else {
            0.0
        }
    }
}

impl Skeleton {
    pub fn read(object: &Object) -> Result<Self, FileError> {
        let name = object.text("Name")?.unwrap_or_default();
        let mut bones = Vec::new();
        for bone in object.list("Bones")?.iter() {
            let bone = Bone::read(&bone?)?;
            if bone.parent.is_some_and(|parent| parent >= bones.len()) {
                return damaged(format!("{} in {name} comes before its parent", bone.name));
            }
            bones.push(bone);
        }
        let lod_type = object.integer("LODType")?;
        Ok(Self {
            name,
            bones,
            lod_type,
            extra: Extra::read(object, "ExtendedData")?,
        })
    }

    pub(crate) fn write(&self, fill: &mut Fill) {
        fill.text("Name", &self.name)
            .integer("LODType", self.lod_type)
            .each("Bones", &self.bones, |fill, bone| {
                fill.text("Name", &bone.name)
                    .integer(
                        "ParentIndex",
                        bone.parent.map_or(-1, |parent| parent as i32),
                    )
                    .transform("Transform", &bone.local)
                    .floats("InverseWorldTransform", &bone.inverse_world)
                    .floats("LODError", &[bone.lod_error])
                    .extra("ExtendedData", &bone.extra);
            })
            .extra("ExtendedData", &self.extra);
    }

    /// Puts parents before their children and bones that matter more before those that matter less. Estimates how far
    /// off things get without a bone, for those that have no error or one below 0. Gives the new place of each bone.
    /// Fails if a parent doesn't exist or bones are their own ancestors.
    pub fn arrange(&mut self) -> Result<Vec<usize>, FileError> {
        let mut order = self.parents_first()?;
        if self.lod_type != MEASURED {
            self.bones.iter_mut().for_each(|bone| bone.lod_error = -1.0);
        }
        self.estimate_errors();
        let error = |bone: &usize| self.bones[*bone].lod_error + 0.0;
        order.sort_by(|a, b| error(b).total_cmp(&error(a)));
        if self.lod_type != MEASURED && order.first().is_none_or(|bone| error(bone) == 0.0) {
            self.lod_type = NO_LOD;
        }
        let mut places = vec![0; order.len()];
        for (place, &bone) in order.iter().enumerate() {
            places[bone] = place;
        }
        let mut bones: Vec<_> = mem::take(&mut self.bones)
            .into_iter()
            .zip(&places)
            .collect();
        bones.sort_by_key(|(_, place)| **place);
        self.bones = bones.into_iter().map(|(bone, _)| bone).collect();
        for bone in &mut self.bones {
            bone.parent = bone.parent.map(|parent| places[parent]);
        }
        Ok(places)
    }

    /// Bones without a parent, then the others, each after its parent.
    fn parents_first(&self) -> Result<Vec<usize>, FileError> {
        let count = self.bones.len();
        let parent = |bone: usize| self.bones[bone].parent;
        let (roots, others): (Vec<_>, Vec<_>) = (0..count).partition(|&i| parent(i).is_none());
        let mut done = vec![false; count];
        let mut order = Vec::with_capacity(count);
        for bone in roots.into_iter().chain(others) {
            let mut path: Vec<usize> = Vec::new();
            let mut next = Some(bone);
            while let Some(bone) = next.filter(|&bone| bone >= count || !done[bone]) {
                if bone >= count || path.len() == count {
                    let name = &self.bones[path[0]].name;
                    return damaged(format!("the parents of {name} lead nowhere"));
                }
                path.push(bone);
                next = parent(bone);
            }
            for bone in path.into_iter().rev() {
                done[bone] = true;
                order.push(bone);
            }
        }
        Ok(order)
    }

    fn estimate_errors(&mut self) {
        // How far each bone's children reach, seen from it.
        let mut reach = vec![-1.0f32; self.bones.len()];
        for bone in &self.bones {
            let mut offset = bone.local.position;
            let mut next = bone.parent;
            while let Some(above) = next {
                let [x, y, z] = offset;
                reach[above] = reach[above].max((y * y + x * x + z * z).sqrt());
                offset = self.bones[above].local.apply_to_vector(&offset);
                next = self.bones[above].parent;
            }
        }
        self.lod_type = ESTIMATED;
        for (bone, reach) in self.bones.iter_mut().zip(reach) {
            if bone.lod_error >= 0.0 {
                self.lod_type = MEASURED;
            } else {
                bone.lod_error = reach;
            }
        }
        for i in 0..self.bones.len() {
            if self.bones[i].lod_error < 0.0 {
                match self.bones[i].parent {
                    Some(parent) => self.bones[i].lod_error = self.bones[parent].lod_error * 0.5,
                    None => self.lod_type = NO_LOD,
                }
            }
            let mut below = i;
            while let Some(above) = self.bones[below].parent {
                let error = self.bones[below].lod_error;
                if error > self.bones[above].lod_error {
                    self.bones[above].lod_error = error;
                }
                below = above;
            }
        }
    }

    /// Finds the inverse of where each bone rests in the model from where it rests next to its parent. Parents have
    /// to come first. Bones that make everything flat keep what they have, and their places are given.
    pub fn find_inverses(&mut self) -> Vec<usize> {
        let mut world: Vec<_> = self.bones.iter().map(|bone| bone.local).collect();
        chain_up(&mut world, |i| self.bones[i].parent);
        let mut flat = Vec::new();
        for (i, (bone, world)) in self.bones.iter_mut().zip(world).enumerate() {
            match matrix::invert4x3(&world.matrix4()) {
                Some(inverse) => bone.inverse_world = inverse,
                None => flat.push(i),
            }
        }
        flat
    }

    pub fn bone_named(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|bone| bone.name == name)
    }

    /// Small and capital letters are the same here.
    pub fn bone_named_like(&self, name: &str) -> Option<usize> {
        self.bones
            .iter()
            .position(|bone| bone.name.eq_ignore_ascii_case(name))
    }

    /// The first bone whose name fits a pattern where the pattern's `*` and `?` stand for `name`.
    pub fn bone_by_pattern(&self, name: &str, pattern: Option<&str>) -> Option<usize> {
        let fits =
            |bone: &Bone| names::captured(&bone.name, pattern).is_some_and(|found| found == name);
        self.bones.iter().position(fits)
    }

    /// Bones are in the order of their errors, so those that can be left out come last.
    pub fn bones_needed(&self, lod: &Lod) -> usize {
        if self.lod_type == 0 || lod.error == 0.0 {
            return self.bones.len();
        }
        let needless = self
            .bones
            .iter()
            .position(|bone| bone.lod_error < lod.least());
        needless.unwrap_or(self.bones.len())
    }

    /// A bone, its parent, and so on, up to `last` or to one without a parent.
    pub fn upwards(&self, first: usize, last: Option<usize>) -> impl Iterator<Item = usize> {
        let next = move |&bone: &usize| {
            if Some(bone) == last {
                return None;
            }
            self.bones[bone].parent
        };
        std::iter::successors(Some(first), next)
    }
}

impl Bone {
    fn read(object: &Object) -> Result<Self, FileError> {
        let name = object.text("Name")?.unwrap_or_default();
        let parent = match object.integer("ParentIndex")? {
            -1 => None,
            parent => match usize::try_from(parent) {
                Ok(parent) => Some(parent),
                Err(_) => return damaged(format!("{name} has parent {parent}")),
            },
        };
        Ok(Self {
            name,
            parent,
            local: object.transform("Transform")?,
            inverse_world: object.floats("InverseWorldTransform")?,
            lod_error: object.floats::<1>("LODError")?[0],
            extra: Extra::read(object, "ExtendedData")?,
        })
    }
}

/// Turns transforms seen from their parents into transforms seen from the model. Parents have to come first.
pub fn chain_up(transforms: &mut [Transform], parent: impl Fn(usize) -> Option<usize>) {
    for i in 0..transforms.len() {
        if let Some(parent) = parent(i) {
            transforms[i] = transforms[parent].multiply(&transforms[i]);
        }
    }
}

/// Some bones of a skeleton, always together with their parents.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoneSet {
    bones: Vec<usize>,
    places: Vec<Option<usize>>,
}

impl BoneSet {
    /// None of so many bones.
    pub fn new(bones: usize) -> Self {
        Self {
            bones: Vec::new(),
            places: vec![None; bones],
        }
    }

    /// Later bones come first.
    pub fn add(&mut self, skeleton: &Skeleton, bone: usize) {
        for bone in skeleton.upwards(bone, None) {
            if self.places[bone].is_some() {
                break;
            }
            let at = self.bones.partition_point(|&other| other >= bone);
            self.bones.insert(at, bone);
            for (place, &bone) in self.bones.iter().enumerate().skip(at) {
                self.places[bone] = Some(place);
            }
        }
    }

    pub fn bones(&self) -> &[usize] {
        &self.bones
    }

    /// Where a bone is among those in the set.
    pub fn place(&self, bone: usize) -> Option<usize> {
        *self.places.get(bone)?
    }
}
