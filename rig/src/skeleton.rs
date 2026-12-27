//! Bones and how they hang together.

use crate::error::{FileError, damaged};
use crate::matrix::Matrix4;
use crate::names;
use crate::transform::Transform;
use crate::tree::Object;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skeleton {
    pub name: String,
    pub bones: Vec<Bone>,
    /// Zero if the bones have no error to measure them by.
    pub lod_type: i32,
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
        })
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
