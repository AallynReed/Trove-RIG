//! Tangents that follow the texture coordinates.

use std::collections::BTreeSet;

use super::builder::MeshBuilder;
use super::{dot, normalized};

/// Which way the texture goes along a surface, and the surface's normal.
#[derive(Clone, Copy, Default)]
struct Frame {
    u: [f32; 3],
    v: [f32; 3],
    normal: [f32; 3],
}

fn cross(a: &[f32; 3], b: &[f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Adds a direction, or its opposite if that is closer.
fn add_along(sum: &mut [f32; 3], v: &[f32; 3]) {
    let sign = if dot(sum, v) >= 0.0 { 1.0 } else { -1.0 };
    *sum = std::array::from_fn(|i| sign * v[i] + sum[i]);
}

impl Frame {
    fn normalized(&self) -> Self {
        Self {
            u: normalized(self.u),
            v: normalized(self.v),
            normal: normalized(self.normal),
        }
    }

    /// More than 0 if the texture isn't mirrored, less if it is, and 0 if there is no telling.
    fn winding(&self) -> f32 {
        let across = cross(&self.u, &self.v);
        across[1] * self.normal[1] + across[0] * self.normal[0] + across[2] * self.normal[2]
    }

    fn is_mirrored(&self, other: &Self) -> bool {
        let (own, other) = (self.winding(), other.winding());
        own != 0.0 && other != 0.0 && (own >= 0.0) != (other >= 0.0)
    }

    fn is_close(&self, other: &Self, cosine: f32) -> bool {
        let close = |own: &[f32; 3], other: &[f32; 3]| {
            let length = dot(own, own).sqrt();
            if length <= 1e-5 {
                return true;
            }
            let scale = 1.0 / length;
            let other = normalized(*other);
            let turned = other[1] * own[1] * scale + other[0] * own[0] * scale;
            cosine < turned + other[2] * own[2] * scale
        };
        close(&self.u, &other.u) && close(&self.v, &other.v)
    }
}

/// What tangents are made from.
struct Point {
    position: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
}

fn triangle_frame([a, b, c]: [&Point; 3]) -> Frame {
    let side = |to: &Point| -> [f32; 3] { std::array::from_fn(|i| to.position[i] - a.position[i]) };
    let (first, second) = (side(b), side(c));
    let normal = normalized(cross(&first, &second));
    let [u1, v1] = [0, 1].map(|i| b.uv[i] - a.uv[i]);
    let [u2, v2] = [0, 1].map(|i| c.uv[i] - a.uv[i]);
    let area = v2 * u1 - u2 * v1;
    if area == 0.0 {
        return Frame {
            normal,
            ..Default::default()
        };
    }
    let scale = 1.0 / area;
    let mix = |a: f32, b: f32| normalized(std::array::from_fn(|i| a * second[i] + b * first[i]));
    Frame {
        u: mix(scale * v1, -(scale * v2)),
        v: mix(scale * u1, -(scale * u2)),
        normal,
    }
}

impl MeshBuilder {
    /// Finds the tangents of all vertices from positions, normals and texture coordinates.
    /// Like the original's, they point to where the first texture coordinate gets smaller.
    ///
    /// Vertices become two where the tangents on both sides are further apart than `cosine`, unless there is none.
    /// `merge` is the same for directions that are evened out over seams of the texture.
    pub fn find_tangents(&mut self, split: Option<f32>, merge: f32) {
        let zeros = vec![[0.0f32; 3]; self.rows.len()];
        for name in ["Tangent", "Binormal", "TangentBinormalCross"] {
            self.rows.set_floats(name, &zeros);
        }
        let points = self.tangent_points();
        let frames: Vec<_> = self
            .corners
            .iter()
            .map(|corners| triangle_frame(corners.map(|v| &points[v])))
            .collect();
        let mut sums = vec![Frame::default(); points.len()];
        self.sum_frames(&frames, &mut sums, split);

        let points = self.tangent_points();
        let normals = |frames: &mut [Frame]| {
            for (frame, point) in frames.iter_mut().zip(&points) {
                frame.normal = point.normal;
            }
        };
        normals(&mut sums);
        sums.iter_mut()
            .for_each(|frame| *frame = frame.normalized());
        let mut sums = self.even_out(&points, &sums, merge);
        sums.iter_mut()
            .for_each(|frame| *frame = frame.normalized());
        normals(&mut sums);
        for frame in &mut sums {
            let (u, normal) = (frame.u, frame.normal);
            // This also decides what is mirrored.
            if frame.winding() >= 0.0 {
                frame.v = cross(&u, &normal);
                frame.u = cross(&normal, &frame.v);
            } else {
                frame.v = cross(&normal, &u);
                frame.u = cross(&frame.v, &normal);
            }
            *frame = frame.normalized();
        }
        let part = |of: fn(&Frame) -> [f32; 3]| sums.iter().map(of).collect::<Vec<_>>();
        self.rows.set_floats("Tangent", &part(|frame| frame.u));
        self.rows.set_floats("Binormal", &part(|frame| frame.v));
        let normals = part(|frame| frame.normal);
        self.rows.set_floats("TangentBinormalCross", &normals);
    }

    fn tangent_points(&self) -> Vec<Point> {
        let count = self.rows.len();
        let directions = |name| {
            let found = self.rows.floats::<3>(name);
            found.unwrap_or_else(|| vec![[0.0; 3]; count])
        };
        let uvs = self.rows.floats::<2>("TextureCoordinates0");
        let uvs = uvs.unwrap_or_else(|| vec![[0.0; 2]; count]);
        let both = directions("Position").into_iter().zip(directions("Normal"));
        both.zip(uvs)
            .map(|((position, normal), uv)| Point {
                position,
                normal,
                uv,
            })
            .collect()
    }

    fn sum_frames(&mut self, frames: &[Frame], sums: &mut Vec<Frame>, split: Option<f32>) {
        let step = self.rows.step();
        let mut places = vec![BTreeSet::new(); sums.len()];
        for (place, &vertex) in self.corners.as_flattened().iter().enumerate() {
            places[vertex].insert(place);
        }
        for (triangle, frame) in frames.iter().enumerate() {
            for corner in 0..3 {
                let own = self.corners[triangle][corner];
                let bytes = |v: usize| &self.rows.data[v * step..][..step];
                let mut vertex = own;
                let mut other = own;
                loop {
                    if bytes(other) == bytes(own) && !sums[other].is_mirrored(frame) {
                        vertex = other;
                        break;
                    }
                    match self.twins[other] {
                        Some(next) if next != own => other = next,
                        _ => break,
                    }
                }
                if let Some(cosine) = split
                    && (sums[vertex].is_mirrored(frame) || !sums[vertex].is_close(frame, cosine))
                {
                    vertex = self.copy(own);
                    self.twins[vertex] = self.twins[own];
                    self.twins[own] = Some(vertex);
                    sums.push(Frame::default());
                    places.push(BTreeSet::new());
                }
                if vertex != own {
                    let place = triangle * 3 + corner;
                    self.corners[triangle][corner] = vertex;
                    places[own].remove(&place);
                    places[vertex].insert(place);
                    self.used_by[vertex] = Some(triangle);
                    if self.used_by[own] == Some(triangle) {
                        self.used_by[own] = places[own].first().map(|place| place / 3);
                    }
                }
                let sum = &mut sums[vertex];
                let add = |sum: &mut [f32; 3], v: &[f32; 3]| (0..3).for_each(|i| sum[i] += v[i]);
                add(&mut sum.normal, &frame.normal);
                add(&mut sum.u, &frame.u);
                add(&mut sum.v, &frame.v);
            }
        }
    }

    /// Brings tangents of vertices in the same place together if they have the same normal.
    fn even_out(&self, points: &[Point], frames: &[Frame], cosine: f32) -> Vec<Frame> {
        let around = |start: usize| {
            let next = move |&vertex: &usize| self.twins[vertex].filter(|&next| next != start);
            std::iter::successors(Some(start), next)
        };
        let sum = |vertex: usize| {
            let (own, mut sum) = (&frames[vertex], Frame::default());
            let close: Vec<_> = around(vertex)
                .filter(|&other| {
                    let normals = points[vertex].normal.iter().zip(&points[other].normal);
                    let apart = normals.fold(0.0, |sum, (a, b)| sum + (a - b).abs());
                    let other = &frames[other];
                    let least = dot(&own.u, &other.u).abs().min(dot(&own.v, &other.v).abs());
                    apart < 1e-5 && cosine < least
                })
                .collect();
            // The original adds them up once for each vertex in the same place.
            for _ in around(vertex) {
                for &other in &close {
                    add_along(&mut sum.u, &frames[other].u);
                    add_along(&mut sum.v, &frames[other].v);
                    add_along(&mut sum.normal, &frames[other].normal);
                }
            }
            sum
        };
        (0..frames.len()).map(sum).collect()
    }
}
