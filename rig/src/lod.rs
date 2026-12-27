//! Measures which tracks matter.

use crate::animation::Animation;
use crate::matrix::IDENTITY4;
use crate::mesh::{Mesh, MeshBinding};
use crate::player::{Binding, Match, NEEDED};
use crate::pose::Pose;
use crate::skeleton::Skeleton;
use crate::world::WorldPose;

impl Animation {
    /// How far the boxes around the bones of a mesh get off if a track stays at its start, for each track of a group.
    /// Tracks without a bone can't be left out.
    ///
    /// For more meshes the largest errors count. They belong into `TrackGroup::lod_errors`.
    pub fn lod_errors(
        &self,
        group: usize,
        skeleton: &Skeleton,
        mesh: &Mesh,
        binding: &MeshBinding,
    ) -> Vec<f32> {
        let group = &self.groups[group];
        let mut errors = vec![NEEDED; group.tracks.len()];
        let bound = Binding::new(group, skeleton, Match::Name).bones;
        for track in bound.iter().flatten() {
            errors[track.track] = 0.0;
        }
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
                let moved = std::mem::replace(&mut pose.bones_mut()[bone].local, track.start);
                without.build(skeleton, &pose, &IDENTITY4, bone..count);
                pose.bones_mut()[bone].local = moved;
                let error = &mut errors[track.track];
                for (part, &to) in mesh.bones.iter().zip(&binding.to) {
                    if to < bone {
                        continue;
                    }
                    for corner in 0..8 {
                        let v: [f32; 3] = std::array::from_fn(|i| {
                            let side = if corner >> i & 1 == 0 {
                                &part.least
                            } else {
                                &part.most
                            };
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
