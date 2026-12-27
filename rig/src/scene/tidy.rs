//! Leaving out what a game has no use for, and giving things other names.

use super::{Part, Scene};
use crate::animation::{TextTrack, TrackGroup, vector_key};
use crate::curve::fit::turn_tolerance;
use crate::error::{FileError, damaged};
use crate::quaternion;
use crate::skeleton::Skeleton;
use crate::transform::Transform;

/// One of the things that a file lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Element {
    pub part: Part,
    pub place: usize,
}

impl Scene {
    fn groups_mut(&mut self) -> impl Iterator<Item = &mut TrackGroup> {
        let groups = self.animations.iter_mut().flat_map(|a| &mut a.groups);
        groups.chain(&mut self.track_groups)
    }

    pub fn remove_text_tracks(&mut self) {
        self.groups_mut().for_each(|group| group.texts.clear());
    }

    pub fn remove_vector_tracks(&mut self) {
        self.groups_mut().for_each(|group| group.vectors.clear());
    }

    /// Removes what tools add for themselves, such as where the scene came from and which triangles touch.
    pub fn remove_tool_data(&mut self) {
        self.exporter = None;
        self.extra = None;
        if let Some(tool) = &mut self.tool {
            tool.extra = None;
        }
        let bones = self.skeletons.iter_mut().flat_map(|s| &mut s.bones);
        bones.for_each(|bone| bone.extra = None);
        for vertices in &mut self.vertices {
            vertices.names.clear();
            vertices.annotations.clear();
        }
        for topology in &mut self.topologies {
            topology.twins.clear();
            topology.triangles.clear();
            topology.neighbors.clear();
            topology.bones.clear();
            topology.triangle_bones.clear();
            topology.annotations.clear();
        }
        self.meshes.iter_mut().for_each(|mesh| mesh.extra = None);
        self.groups_mut().for_each(|group| group.extra = None);
    }

    /// Stores indices with 16 bits where that is enough, and says for how many meshes it isn't.
    pub fn shorten_indices(&mut self) -> usize {
        let mut long = 0;
        for mesh in &self.meshes {
            let count = mesh.vertices.map_or(0, |i| self.vertices[i].rows.len());
            let Some(topology) = mesh.topology.map(|i| &mut self.topologies[i]) else {
                continue;
            };
            topology.wide &= count > 1 << 16;
            long += usize::from(topology.wide);
        }
        long
    }

    /// Fails if there is no such thing, or if it has no name.
    pub fn rename(&mut self, element: Element, name: &str) -> Result<(), FileError> {
        let Element { part, place } = element;
        let found = match part {
            Part::Textures => self.textures.get_mut(place).map(|t| &mut t.file_name),
            Part::Materials => self.materials.get_mut(place).map(|m| &mut m.name),
            Part::Skeletons => self.skeletons.get_mut(place).map(|s| &mut s.name),
            Part::Meshes => self.meshes.get_mut(place).map(|m| &mut m.name),
            Part::Models => self.models.get_mut(place).map(|m| &mut m.name),
            Part::Animations => self.animations.get_mut(place).map(|a| &mut a.name),
            Part::TrackGroups => self.groups_mut().nth(place).map(|g| &mut g.name),
            Part::Source => Some(&mut self.source),
            _ => None,
        };
        let Some(found) = found else {
            return damaged("there is nothing with a name there");
        };
        *found = name.to_string();
        Ok(())
    }

    /// Changes the names of models, skeletons, bones, meshes and the tracks that move them, so that they still fit.
    pub fn change_names(&mut self, change: impl Fn(&str) -> String) {
        let mut keys = Vec::new();
        for (a, animation) in self.animations.iter().enumerate() {
            for (g, group) in animation.groups.iter().enumerate() {
                for (v, vector) in group.vectors.iter().enumerate() {
                    let owner = self.skeletons.iter().enumerate().find_map(|(s, skeleton)| {
                        let own =
                            |&bone: &usize| vector_key(skeleton, bone, &vector.name) == vector.key;
                        Some((s, (0..skeleton.bones.len()).find(own)?))
                    });
                    keys.extend(owner.map(|owner| ([a, g, v], owner)));
                }
            }
        }

        let apply = |name: &mut String| *name = change(name);
        for model in &mut self.models {
            apply(&mut model.name);
        }
        for skeleton in &mut self.skeletons {
            apply(&mut skeleton.name);
            skeleton.bones.iter_mut().for_each(|b| apply(&mut b.name));
        }
        for mesh in &mut self.meshes {
            apply(&mut mesh.name);
            mesh.bones.iter_mut().for_each(|b| apply(&mut b.name));
        }
        for ([a, g, v], (skeleton, bone)) in keys {
            let vector = &mut self.animations[a].groups[g].vectors[v];
            vector.key = vector_key(&self.skeletons[skeleton], bone, &vector.name);
        }
        for group in self.groups_mut() {
            apply(&mut group.name);
            group.tracks.iter_mut().for_each(|t| apply(&mut t.name));
            group.sort();
        }
    }

    /// Removes tracks that only hold a bone where it rests anyway. Gives the names of groups without a model.
    pub fn remove_resting_tracks(&mut self, models: &Self) -> Vec<String> {
        let mut unknown = Vec::new();
        for group in self.animations.iter_mut().flat_map(|a| &mut a.groups) {
            let mut own = models.models.iter();
            let own = own.find(|model| model.name.eq_ignore_ascii_case(&group.name));
            match own.and_then(|model| model.skeleton) {
                Some(skeleton) => group.remove_resting(&models.skeletons[skeleton]),
                None => unknown.push(group.name.clone()),
            }
        }
        unknown
    }
}

/// Whether two places are as good as the same.
fn close(a: &Transform, b: &Transform) -> bool {
    let distance = |a: &[f32], b: &[f32]| {
        let squares = a.iter().zip(b).map(|(a, b)| (a - b) * (a - b));
        squares.sum::<f32>().sqrt()
    };
    let turn = 1.0 - quaternion::dot(&a.orientation, &b.orientation).abs();
    distance(&a.position, &b.position) < 0.01
        && turn * turn < turn_tolerance(0.1)
        && distance(&a.scale_shear, &b.scale_shear) < 0.001
}

impl TrackGroup {
    fn remove_resting(&mut self, skeleton: &Skeleton) {
        let rests = |track: &crate::animation::Track| {
            let bone = skeleton.bone_named_like(&track.name);
            !track.is_animated()
                && !track.is_keyframed()
                && bone.is_some_and(|bone| close(&skeleton.bones[bone].local, &track.start()))
        };
        let keep: Vec<_> = self.tracks.iter().map(|track| !rests(track)).collect();
        let mut kept = keep.iter();
        self.tracks.retain(|_| *kept.next().unwrap_or(&true));
        let mut kept = keep.iter();
        self.lod_errors.retain(|_| *kept.next().unwrap_or(&true));
    }

    /// Adds a note at some time, in a new track if there is none with this name.
    pub fn add_note(&mut self, track: &str, time: f32, text: &str) {
        let place = self.text(track).unwrap_or_else(|| {
            self.texts.push(TextTrack {
                name: track.to_string(),
                entries: Vec::new(),
            });
            self.texts.len() - 1
        });
        let entries = &mut self.texts[place].entries;
        let next = entries.partition_point(|entry| entry.0 <= time);
        entries.insert(next, (time, text.to_string()));
    }

    /// Turns the vector tracks with these names into one of notes, `_hi` where one gets to the threshold and `_lo` where
    /// it falls below. Gives how many there were.
    pub fn notes_from_vectors(
        &mut self,
        names: &[&str],
        threshold: f32,
        into: &str,
        duration: f32,
        time_step: f32,
    ) -> Result<usize, FileError> {
        if !(time_step > 0.0 && duration / time_step < 1e7) {
            return damaged("its time step is no use");
        }
        let named = |name: &str| names.iter().any(|n| n.eq_ignore_ascii_case(name));
        let (chosen, rest): (Vec<_>, Vec<_>) = self.vectors.drain(..).partition(|v| named(&v.name));
        self.vectors = rest;
        let mut entries = Vec::new();
        for track in &chosen {
            let curve = &track.values;
            if curve.is_constant() || curve.is_identity() || curve.dimension() != 1 {
                continue;
            }
            let above = |time: f32| {
                let mut value = [0.0];
                curve.sample(&crate::Moment::new(time, duration, time_step), &mut value);
                value[0] >= threshold
            };
            let mut last = above(duration);
            let mut time = 0.0;
            while time <= duration {
                let now = above(time);
                if now != last {
                    let which = if now { "hi" } else { "lo" };
                    entries.push((time, format!("{}_{which}", track.name)));
                }
                last = now;
                time += time_step;
            }
        }
        entries.sort_by(|a, b| a.0.total_cmp(&b.0));
        if !chosen.is_empty() {
            self.texts.push(TextTrack {
                name: into.to_string(),
                entries,
            });
        }
        Ok(chosen.len())
    }
}
