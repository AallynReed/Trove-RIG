//! Measures which tracks matter.

use crate::animation::Animation;
use crate::error::{FileError, damaged};
use crate::matrix::IDENTITY4;
use crate::mesh::{Mesh, MeshBinding};
use crate::player::{Binding, Match, NEEDED};
use crate::pose::Pose;
use crate::scene::Scene;
use crate::skeleton::Skeleton;
use crate::world::WorldPose;

impl Scene {
    /// Gives the first model another mesh, of this size around a bone, for something that isn't there yet.
    pub fn add_stand_in(&mut self, shape: &Mesh, bone: &str, size: f32) -> Result<(), FileError> {
        let model = self.models.first_mut();
        let skeleton = model.as_ref().and_then(|model| model.skeleton);
        let place = skeleton.and_then(|i| self.skeletons[i].bone_named_like(bone));
        let (Some(model), Some(skeleton), Some(place)) = (model, skeleton, place) else {
            return damaged(format!("no bone {bone}"));
        };
        let mut bones = shape.bones.clone();
        bones.truncate(1);
        for own in &mut bones {
            own.name = self.skeletons[skeleton].bones[place].name.clone();
            own.least = own.least.map(|v| v * size);
            own.most = own.most.map(|v| v * size);
        }
        model.meshes.push(Some(self.meshes.len()));
        self.meshes.push(Mesh {
            name: shape.name.clone(),
            bones,
            ..Mesh::default()
        });
        Ok(())
    }

    /// Finds out for each track how far off the meshes of these models get without it, and says for how many groups
    /// of tracks there is a model with a mesh.
    pub fn measure_tracks(&mut self, models: &Self) -> usize {
        let mut found = 0;
        for animation in &mut self.animations {
            for model in &models.models {
                let (Some(group), Some(skeleton)) =
                    (animation.group_for_model(&model.name), model.skeleton)
                else {
                    continue;
                };
                let skeleton = &models.skeletons[skeleton];
                let meshes = model.meshes.iter().flatten().map(|&mesh| {
                    let mesh = &models.meshes[mesh];
                    (mesh, MeshBinding::new(mesh, skeleton, skeleton).0)
                });
                let meshes: Vec<_> = meshes.collect();
                if !meshes.is_empty() {
                    let errors = animation.lod_errors(group, skeleton, &meshes);
                    animation.groups[group].lod_errors = errors;
                    found += 1;
                }
            }
        }
        found
    }
}

impl Animation {
    /// How far the boxes around the bones of meshes get off at most if a track stays at its start, for each track of
    /// a group. Tracks without a bone can't be left out.
    ///
    /// They belong into `TrackGroup::lod_errors`.
    pub fn lod_errors(
        &self,
        group: usize,
        skeleton: &Skeleton,
        meshes: &[(&Mesh, MeshBinding)],
    ) -> Vec<f32> {
        let group = &self.groups[group];
        let mut errors = vec![NEEDED; group.tracks.len()];
        let bound = Binding::new(group, skeleton, Match::Name).bones;
        for track in bound.iter().flatten() {
            errors[track.track] = 0.0;
        }
        let boxes = meshes.iter().flat_map(|(mesh, binding)| {
            let bones = mesh.bones.iter().zip(&binding.to);
            bones.map(|(part, &to)| (to, part.least, part.most))
        });
        let mut boxes: Vec<_> = boxes.collect();
        boxes.sort_by_key(|own| own.0);
        boxes.dedup();
        let steps = self.duration / self.time_step + 0.5;
        if !(0.0..i32::MAX as f32).contains(&steps) {
            return errors;
        }
        let count = skeleton.bones.len();
        let mut pose = Pose::at_rest(skeleton);
        let [mut whole, mut without] = [(); 2].map(|()| WorldPose::new(count));
        for step in 0..=steps as usize {
            let moment = self.moment(step as f32 * self.time_step);
            for (bone, track) in pose.bones_mut().iter_mut().zip(&bound) {
                if let Some(track) = track {
                    bone.local = group.tracks[track.track].sample_from(&moment, &track.start);
                }
            }
            whole.build(skeleton, &pose, &IDENTITY4, 0..count);
            without.bones.copy_from_slice(&whole.bones);
            for (bone, track) in bound.iter().enumerate() {
                let Some(track) = track else { continue };
                if pose.bones()[bone].local == track.start {
                    continue;
                }
                let moved = std::mem::replace(&mut pose.bones_mut()[bone].local, track.start);
                without.build(skeleton, &pose, &IDENTITY4, bone..count);
                pose.bones_mut()[bone].local = moved;
                let error = &mut errors[track.track];
                let first = boxes.partition_point(|own| own.0 < bone);
                for &(to, least, most) in &boxes[first..] {
                    if whole.bones[to] == without.bones[to] {
                        continue;
                    }
                    for corner in 0..8 {
                        let v: [f32; 3] = std::array::from_fn(|i| {
                            let side = if corner >> i & 1 == 0 { &least } else { &most };
                            side[i]
                        });
                        let place = |pose: &WorldPose, i: usize| {
                            let m = &pose.bones[to];
                            v[1] * m[4 + i] + v[0] * m[i] + v[2] * m[8 + i] + m[12 + i]
                        };
                        let away = [0, 1, 2].map(|i| place(&whole, i) - place(&without, i));
                        let square = away[0] * away[0] + away[1] * away[1] + away[2] * away[2];
                        if *error * *error < square {
                            *error = square.sqrt();
                        }
                    }
                }
                without.bones[bone..].copy_from_slice(&whole.bones[bone..]);
            }
        }
        errors
    }
}
