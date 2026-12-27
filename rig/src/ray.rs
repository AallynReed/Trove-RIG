//! What a ray hits, for picking things on screen.

use crate::matrix::Matrix4;

type Vector = [f32; 3];

/// Hits are given as how many times `along` they are away from `from`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub from: Vector,
    pub along: Vector,
}

/// A side of a box that a ray goes through.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Side {
    pub at: f32,
    /// Points out of the box.
    pub normal: Vector,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TriangleHit {
    pub at: f32,
    /// How far along the edges from the first corner to the second and to the third.
    pub part: [f32; 2],
    pub from_behind: bool,
}

fn dot(a: &Vector, b: &Vector) -> f32 {
    a[1] * b[1] + a[0] * b[0] + a[2] * b[2]
}

fn minus(a: &Vector, b: &Vector) -> Vector {
    [0, 1, 2].map(|i| a[i] - b[i])
}

fn cross(a: &Vector, b: &Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

impl Ray {
    pub fn point(&self, at: f32) -> Vector {
        [0, 1, 2].map(|i| self.from[i] + self.along[i] * at)
    }

    /// The plane is where `normal` times the point plus `offset` is 0. Less than 0 is behind the ray's start.
    pub fn plane(&self, normal: &Vector, offset: f32) -> Option<f32> {
        let speed = dot(normal, &self.along);
        (speed != 0.0).then(|| -((dot(normal, &self.from) + offset) / speed))
    }

    /// Where it goes in and out. `along` has to be 1 long. Less than 0 is behind the ray's start.
    pub fn sphere(&self, center: &Vector, radius: f32) -> Option<[f32; 2]> {
        let to = minus(center, &self.from);
        let middle = dot(&to, &self.along);
        let left = (middle * middle - dot(&to, &to)) + radius * radius;
        (left >= 0.0).then(|| [middle - left.sqrt(), middle + left.sqrt()])
    }

    /// Where it goes in and out of a box that is placed by a matrix, unless that is all behind its start.
    pub fn cuboid(&self, place: &Matrix4, least: &Vector, most: &Vector) -> Option<[Side; 2]> {
        let mut near = Side {
            at: f32::MIN,
            normal: [0.0; 3],
        };
        let mut far = Side {
            at: f32::MAX,
            normal: [0.0; 3],
        };
        let from = minus(&self.from, &[place[12], place[13], place[14]]);
        for i in 0..3 {
            let axis = [place[i * 4], place[i * 4 + 1], place[i * 4 + 2]];
            let square = dot(&axis, &axis);
            for (normal, offset) in [
                (axis, -(square * most[i])),
                (axis.map(|v| -v), square * least[i]),
            ] {
                let speed = dot(&normal, &self.along);
                let over = dot(&normal, &from) + offset;
                let at = -(over / speed);
                if speed == 0.0 {
                    if over > 0.0 {
                        return None;
                    }
                } else if speed > 0.0 {
                    if at < far.at {
                        far = Side { at, normal };
                    }
                } else if at > near.at {
                    near = Side { at, normal };
                }
            }
        }
        (far.at >= near.at && (near.at >= 0.0 || far.at >= 0.0)).then_some([near, far])
    }

    /// Edges don't count. Less than 0 is behind the ray's start.
    pub fn triangle(&self, corners: &[Vector; 3]) -> Option<TriangleHit> {
        let [a, b, c] = corners;
        let (first, second) = (minus(b, a), minus(c, a));
        let side = cross(&self.along, &second);
        let size = dot(&side, &first);
        if size == 0.0 {
            return None;
        }
        let (from, scale) = (minus(&self.from, a), 1.0 / size);
        let other = cross(&from, &first);
        let part = [dot(&from, &side) * scale, dot(&other, &self.along) * scale];
        let inside = part[0] > 0.0 && part[0] < 1.0 && part[1] > 0.0 && part[1] + part[0] < 1.0;
        inside.then(|| TriangleHit {
            at: dot(&other, &second) * scale,
            part,
            from_behind: size < 0.0,
        })
    }
}
