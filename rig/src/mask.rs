//! How much each bone takes part.

use crate::animation::TrackGroup;
use crate::error::FileError;
use crate::skeleton::Skeleton;
use crate::tree::{Kind, Object};

/// References deeper than this are not searched for weights.
const MAX_DEPTH: usize = 16;

/// A weight for every bone, or for every track of an animation.
#[derive(Clone, Debug, PartialEq)]
pub struct Mask {
    /// For everything past the end.
    pub default: f32,
    pub weights: Vec<f32>,
}

/// Weights by name, for any skeleton or animation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NamedMask {
    pub default: f32,
    pub weights: Vec<(String, f32)>,
}

/// How many bones brought their own weights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    All,
    Some,
    None,
}

impl Mask {
    pub fn new(count: usize, default: f32) -> Self {
        Self {
            default,
            weights: vec![default; count],
        }
    }

    /// Takes the weights from the skeleton's file, where they are called `name` in the extended data of the bones. With
    /// `inherit`, a bone without one gets that of its parent.
    pub fn read(
        skeleton: &Object,
        name: &str,
        default: f32,
        inherit: bool,
    ) -> Result<(Self, Found), FileError> {
        let mut mask = Self::new(0, default);
        let mut found = 0;
        for bone in skeleton.list("Bones")?.iter() {
            let bone = bone?;
            let own = match bone.object("ExtendedData")? {
                Some(data) => search(&data, name, 0)?,
                None => None,
            };
            found += usize::from(own.is_some());
            let parent = usize::try_from(bone.integer("ParentIndex")?).ok();
            let inherited = parent.filter(|_| inherit).map(|parent| mask.get(parent));
            mask.weights.push(own.or(inherited).unwrap_or(default));
        }
        let found = match found {
            0 => Found::None,
            all if all == mask.weights.len() => Found::All,
            _ => Found::Some,
        };
        Ok((mask, found))
    }

    /// Bones with a track get one of three weights, for tracks that do nothing, hold still, or move.
    pub fn set_from_tracks(&mut self, skeleton: &Skeleton, group: &TrackGroup, weights: [f32; 3]) {
        for track in &group.tracks {
            if let Some(bone) = skeleton.bone_named(&track.name) {
                let kind = usize::from(!track.is_identity()) + usize::from(track.is_animated());
                self.weights[bone] = weights[kind];
            }
        }
    }

    pub fn get(&self, index: usize) -> f32 {
        *self.weights.get(index).unwrap_or(&self.default)
    }

    pub fn invert(&mut self) {
        for weight in &mut self.weights {
            *weight = 1.0 - *weight;
        }
    }

    fn set(&mut self, index: usize, weight: f32) {
        if let Some(own) = self.weights.get_mut(index) {
            *own = weight;
        }
    }

    /// For a bone and everything it hangs from.
    pub fn set_upwards(&mut self, skeleton: &Skeleton, bone: usize, weight: f32) {
        for bone in skeleton.upwards(bone, None) {
            self.set(bone, weight);
        }
    }

    /// For a bone and everything that hangs from it.
    pub fn set_downwards(&mut self, skeleton: &Skeleton, bone: usize, weight: f32) {
        let mut below = vec![false; skeleton.bones.len()];
        below[bone] = true;
        for (i, bone) in skeleton.bones.iter().enumerate() {
            if bone.parent.is_some_and(|parent| below[parent]) {
                below[i] = true;
            }
            if below[i] {
                self.set(i, weight);
            }
        }
    }
}

impl NamedMask {
    pub fn get(&self, name: &str) -> f32 {
        let own = self.weights.iter().find(|(own, _)| own == name);
        own.map_or(self.default, |(_, weight)| *weight)
    }

    /// For the bones of a skeleton or the tracks of an animation.
    pub fn bind<'a>(&self, names: impl IntoIterator<Item = &'a str>) -> Mask {
        Mask {
            default: self.default,
            weights: names.into_iter().map(|name| self.get(name)).collect(),
        }
    }
}

fn search(data: &Object, name: &str, depth: usize) -> Result<Option<f32>, FileError> {
    if let Some(weight) = data.number(name)? {
        return Ok(Some(weight));
    }
    if depth == MAX_DEPTH {
        return Ok(None);
    }
    for field in &data.structure().fields {
        let Some(own) = &field.name else { continue };
        if !matches!(field.kind, Kind::Reference | Kind::Variant) {
            continue;
        }
        if let Some(inner) = data.object(own)?
            && let Some(weight) = search(&inner, name, depth + 1)?
        {
            return Ok(Some(weight));
        }
    }
    Ok(None)
}
