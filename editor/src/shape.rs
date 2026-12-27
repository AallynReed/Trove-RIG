//! The meshes of a model, moved by its bones.

use std::sync::Arc;

use trove_rig::matrix::{self, Matrix4};
use trove_rig::mesh::Mesh;
use trove_rig::{Rows, Skeleton};

use crate::gpu::Vertex;
use crate::project::{Document, Project, Rig};

/// The most bones that move a vertex.
const BONES: usize = 4;

#[derive(Default)]
pub struct Shape {
    parts: Vec<Part>,
    pub indices: Arc<Vec<u32>>,
}

struct Part {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    /// The place of each bone in the skeleton, if it has it.
    bones: Vec<Option<usize>>,
    pulls: Vec<[(u32, f32); BONES]>,
}

impl Shape {
    pub fn of(project: &Project, rig: Rig) -> Self {
        let (Some(document), Some(skeleton)) =
            (project.documents.get(rig.document), project.skeleton(rig))
        else {
            return Self::default();
        };
        let mut indices = Vec::new();
        let mut parts: Vec<Part> = Vec::new();
        for (_, mesh) in document.meshes_of(rig.skeleton) {
            let first: usize = parts.iter().map(|part| part.positions.len()).sum();
            let Some((part, own)) = Part::of(document, mesh, skeleton) else {
                continue;
            };
            indices.extend(own.iter().map(|index| index + first as u32));
            parts.push(part);
        }
        Self {
            parts,
            indices: Arc::new(indices),
        }
    }

    /// `world` is where each bone of the skeleton is.
    pub fn posed(&self, skeleton: &Skeleton, world: &[Matrix4], color: [u8; 4]) -> Vec<Vertex> {
        let bones = skeleton.bones.iter().zip(world);
        let bones = bones.map(|(bone, world)| matrix::multiply4x3(&bone.inverse_world, world));
        let bones: Vec<_> = bones.collect();
        let mut out = Vec::new();
        for part in &self.parts {
            let moves = part.bones.iter().map(|bone| bone.map(|bone| bones[bone]));
            let moves: Vec<_> = moves.collect();
            for ((position, normal), pulls) in
                part.positions.iter().zip(&part.normals).zip(&part.pulls)
            {
                let mut place = [0.0; 3];
                let mut direction = [0.0; 3];
                let mut total = 0.0;
                for &(bone, weight) in pulls.iter().filter(|(_, weight)| *weight > 0.0) {
                    let Some(Some(m)) = moves.get(bone as usize) else {
                        continue;
                    };
                    total += weight;
                    for i in 0..3 {
                        let turned = |v: &[f32; 3]| v[0] * m[i] + v[1] * m[4 + i] + v[2] * m[8 + i];
                        place[i] += weight * (turned(position) + m[12 + i]);
                        direction[i] += weight * turned(normal);
                    }
                }
                if total <= 0.0 {
                    (place, direction, total) = (*position, *normal, 1.0);
                }
                out.push(Vertex {
                    place: place.map(|v| v / total),
                    normal: direction,
                    color,
                });
            }
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
}

impl Part {
    fn of(document: &Document, mesh: &Mesh, skeleton: &Skeleton) -> Option<(Self, Vec<u32>)> {
        let scene = document.scene();
        let rows = &scene.vertices.get(mesh.vertices?)?.rows;
        let topology = scene.topologies.get(mesh.topology?)?;
        let positions = rows.floats::<3>("Position")?;
        let count = positions.len();
        let whole = |corners: &&[i32; 3]| corners.iter().all(|&i| (i as usize) < count && i >= 0);
        let triangles = topology.indices.as_chunks::<3>().0.iter().filter(whole);
        let indices: Vec<u32> = triangles.flatten().map(|&i| i as u32).collect();
        let normals = rows
            .floats::<3>("Normal")
            .unwrap_or_else(|| flat_normals(&positions, &indices));

        let single = [(0, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)];
        let pulls = match pulls(rows) {
            Some(pulls) if !mesh.is_rigid() => pulls,
            _ => vec![single; count],
        };
        let bones = mesh
            .bones
            .iter()
            .map(|bone| skeleton.bone_named(&bone.name));
        let part = Self {
            positions,
            normals,
            bones: bones.collect(),
            pulls,
        };
        Some((part, indices))
    }
}

fn pulls(rows: &Rows) -> Option<Vec<[(u32, f32); BONES]>> {
    let weights = rows.floats::<BONES>("BoneWeights")?;
    let bones = rows.integers::<BONES>("BoneIndices")?;
    let pairs = weights.iter().zip(&bones);
    let pulls = pairs.map(|(weights, bones)| {
        std::array::from_fn(|i| (bones[i].max(0) as u32, weights[i].max(0.0)))
    });
    Some(pulls.collect())
}

fn flat_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut normals = vec![[0.0; 3]; positions.len()];
    for corners in indices.as_chunks::<3>().0 {
        let [a, b, c] = corners.map(|i| positions[i as usize]);
        let across = cross(&minus(&b, &a), &minus(&c, &a));
        for i in corners {
            for (sum, part) in normals[*i as usize].iter_mut().zip(across) {
                *sum += part;
            }
        }
    }
    normals
}

pub fn minus(a: &[f32; 3], b: &[f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn plus(a: &[f32; 3], b: &[f32; 3], times: f32) -> [f32; 3] {
    [
        a[0] + b[0] * times,
        a[1] + b[1] * times,
        a[2] + b[2] * times,
    ]
}

pub fn dot(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: &[f32; 3], b: &[f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn length(v: &[f32; 3]) -> f32 {
    dot(v, v).sqrt()
}

pub fn unit(v: &[f32; 3]) -> [f32; 3] {
    let length = length(v);
    if length > 0.0 {
        v.map(|v| v / length)
    } else {
        *v
    }
}
