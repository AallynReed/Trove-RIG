//! Where something is, seen from something else: scaled and sheared, then turned, then moved.

use crate::matrix::{self, IDENTITY3, Matrix3, Matrix4};
use crate::quaternion::{self, Quaternion};

pub const POSITION: u32 = 1;
pub const ORIENTATION: u32 = 2;
pub const SCALE_SHEAR: u32 = 4;
const ALL: u32 = POSITION | ORIENTATION | SCALE_SHEAR;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    /// Which of the three matter. The others can still hold numbers close to nothing.
    pub parts: u32,
    pub position: [f32; 3],
    pub orientation: Quaternion,
    pub scale_shear: Matrix3,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// How a change of axes and units acts on things: moves by `offset`, multiplies by `matrix`, whose inverse is `back`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Similarity {
    pub offset: [f32; 3],
    pub matrix: Matrix3,
    pub back: Matrix3,
}

impl Transform {
    pub const IDENTITY: Self = Self {
        parts: 0,
        position: [0.0; 3],
        orientation: quaternion::IDENTITY,
        scale_shear: IDENTITY3,
    };

    /// For sums.
    pub const ZERO: Self = Self {
        parts: 0,
        position: [0.0; 3],
        orientation: [0.0; 4],
        scale_shear: [0.0; 9],
    };

    pub fn new(position: [f32; 3], orientation: Quaternion, scale_shear: Matrix3) -> Self {
        Self {
            parts: ALL,
            position,
            orientation,
            scale_shear,
        }
    }

    pub fn has(&self, part: u32) -> bool {
        self.parts & part != 0
    }

    /// Leaves out the parts that do next to nothing.
    pub fn find_parts(&mut self) {
        let far = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f32>();
        let mut parts = 0;
        for (part, small) in [
            (POSITION, far(&self.position, &[0.0; 3]) < 0.001),
            (
                ORIENTATION,
                far(&self.orientation, &quaternion::IDENTITY) < 0.0001,
            ),
            (SCALE_SHEAR, far(&self.scale_shear, &IDENTITY3) < 0.001),
        ] {
            if !small {
                parts |= part;
            }
        }
        self.parts = parts;
    }

    /// Negative if this mirrors things.
    pub fn determinant(&self) -> f32 {
        matrix::determinant3(&self.scale_shear)
    }

    pub fn apply_to_vector(&self, v: &[f32; 3]) -> [f32; 3] {
        quaternion::rotate(&self.orientation, &matrix::apply3(&self.scale_shear, v))
    }

    /// With the transposed matrix, which takes normals the other way.
    pub fn apply_transposed_to_vector(&self, v: &[f32; 3]) -> [f32; 3] {
        let turned = quaternion::rotate(&quaternion::conjugate(self.orientation), v);
        matrix::apply3(&matrix::transpose3(&self.scale_shear), &turned)
    }

    pub fn apply_to_point(&self, v: &[f32; 3]) -> [f32; 3] {
        add(&self.position, &self.apply_to_vector(v))
    }

    /// First `inner`, then this one, as a bone and its parent.
    pub fn multiply(&self, inner: &Self) -> Self {
        let outer_turn = quaternion::to_matrix(&self.orientation);
        let inner_turn = quaternion::to_matrix(&inner.orientation);
        let (mut position, mut scale_shear) = (inner.position, IDENTITY3);
        if self.has(SCALE_SHEAR) || inner.has(SCALE_SHEAR) {
            let mut scale = inner_turn;
            if inner.has(SCALE_SHEAR) {
                scale = matrix::multiply3(&inner_turn, &inner.scale_shear);
            }
            if self.has(SCALE_SHEAR) {
                scale = matrix::multiply3(&self.scale_shear, &scale);
            }
            scale_shear = matrix::multiply3(&matrix::transpose3(&inner_turn), &scale);
            position = matrix::apply3(&self.scale_shear, &position);
        }
        Self {
            parts: self.parts | inner.parts,
            position: add(&matrix::apply3(&outer_turn, &position), &self.position),
            orientation: quaternion::multiply(&self.orientation, &inner.orientation),
            scale_shear,
        }
    }

    /// `None` if this makes everything flat.
    pub fn inverse(&self) -> Option<Self> {
        let orientation = quaternion::conjugate(self.orientation);
        let turn = quaternion::to_matrix(&orientation);
        let scale = matrix::multiply3(&matrix::invert3(&self.scale_shear)?, &turn);
        let scale_shear = matrix::multiply3(&matrix::transpose3(&turn), &scale);
        let position = matrix::apply3(&scale_shear, &self.position.map(|v| -v));
        let mut inverse = Self::new(matrix::apply3(&turn, &position), orientation, scale_shear);
        inverse.find_parts();
        Some(inverse)
    }

    /// Between this one at 0 and `other` at 1.
    pub fn blend(&self, other: &Self, t: f32) -> Self {
        let far = quaternion::dot(&self.orientation, &other.orientation) < 0.0;
        self.blend_signed(other, t, [false, far])
    }

    /// The same, but both orientations go in on the side of `near`.
    pub fn blend_near(&self, other: &Self, t: f32, near: &Quaternion) -> Self {
        let far = |q| quaternion::dot(near, q) < 0.0;
        self.blend_signed(other, t, [far(&self.orientation), far(&other.orientation)])
    }

    fn blend_signed(&self, other: &Self, t: f32, negative: [bool; 2]) -> Self {
        let mut new = Self {
            parts: self.parts | other.parts,
            ..Self::IDENTITY
        };
        let sign = |t: f32, negative: bool| if negative { -t } else { t };
        if new.has(POSITION) {
            new.position = mix(1.0 - t, &self.position, t, &other.position);
        }
        if new.has(ORIENTATION) {
            let (from, to) = (sign(1.0 - t, negative[0]), sign(t, negative[1]));
            let mixed = mix(from, &self.orientation, to, &other.orientation);
            let scale = 1.0 / quaternion::dot(&mixed, &mixed).sqrt();
            new.orientation = mixed.map(|v| v * scale);
        }
        if new.has(SCALE_SHEAR) {
            new.scale_shear = mix(1.0 - t, &self.scale_shear, t, &other.scale_shear);
        }
        new
    }

    /// The turn together with scale and shear.
    pub fn matrix3(&self) -> Matrix3 {
        matrix::multiply3(&quaternion::to_matrix(&self.orientation), &self.scale_shear)
    }

    pub fn matrix4(&self) -> Matrix4 {
        let mut m = quaternion::to_matrix(&self.orientation);
        if self.has(SCALE_SHEAR) {
            m = matrix::multiply3(&m, &self.scale_shear);
        }
        let [x, y, z] = self.position;
        [
            m[0], m[3], m[6], 0.0, m[1], m[4], m[7], 0.0, m[2], m[5], m[8], 0.0, x, y, z, 1.0,
        ]
    }

    pub fn change(&mut self, by: &Similarity) {
        self.position = by.position(&self.position);
        self.orientation = by.orientation(&self.orientation);
        self.scale_shear = by.scale_shear(&self.scale_shear);
        self.find_parts();
    }
}

impl Similarity {
    pub fn position(&self, v: &[f32; 3]) -> [f32; 3] {
        add(&self.offset, &matrix::apply3(&self.matrix, v))
    }

    /// Keeps the length.
    pub fn orientation(&self, q: &Quaternion) -> Quaternion {
        let length = quaternion::dot(q, q).sqrt();
        let scale = 1.0 / length;
        let turn = quaternion::to_matrix(&q.map(|v| scale * v));
        quaternion::from_matrix(&self.scale_shear(&turn)).map(|v| length * v)
    }

    pub fn scale_shear(&self, m: &Matrix3) -> Matrix3 {
        matrix::multiply3(&matrix::multiply3(&self.matrix, m), &self.back)
    }

    pub fn matrix4(&self, m: &Matrix4) -> Matrix4 {
        let [x, y, z] = self.position(&[m[12], m[13], m[14]]);
        let i = self.scale_shear(&[m[0], m[4], m[8], m[1], m[5], m[9], m[2], m[6], m[10]]);
        [
            i[0], i[3], i[6], m[3], i[1], i[4], i[7], m[7], i[2], i[5], i[8], m[11], x, y, z, m[15],
        ]
    }
}

fn add(a: &[f32; 3], b: &[f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(crate) fn mix<const N: usize>(s: f32, a: &[f32; N], t: f32, b: &[f32; N]) -> [f32; N] {
    std::array::from_fn(|i| s * a[i] + t * b[i])
}
