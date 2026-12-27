//! Rotations as four numbers: x, y, z and w.

use crate::matrix::Matrix3;

pub type Quaternion = [f32; 4];

pub const IDENTITY: Quaternion = [0.0, 0.0, 0.0, 1.0];

pub fn dot(a: &Quaternion, b: &Quaternion) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
}

/// A turn around an axis of length 1.
pub fn around(axis: &[f32; 3], angle: f32) -> Quaternion {
    let (sin, cos) = (angle * 0.5).sin_cos();
    [sin * axis[0], sin * axis[1], sin * axis[2], cos]
}

/// The turn from `a` to `b`: its axis, as long as the angle.
pub fn turn_between(a: &Quaternion, b: &Quaternion) -> [f32; 3] {
    let [x, y, z, w] = multiply(&conjugate(*a), b);
    let sin = (y * y + x * x + z * z).sqrt();
    let mut angle = f64::from(sin).atan2(f64::from(w)) as f32 * 2.0;
    if sin != 0.0 {
        angle /= sin;
    }
    [x * angle, y * angle, z * angle]
}

/// First `b`, then `a`.
pub fn multiply(a: &Quaternion, b: &Quaternion) -> Quaternion {
    let [ax, ay, az, aw] = *a;
    let [bx, by, bz, bw] = *b;
    [
        (bz * ay - by * az) + bx * aw + ax * bw,
        (bx * az - ax * bz) + by * aw + ay * bw,
        (ax * by - bx * ay) + bz * aw + az * bw,
        bw * aw - (ax * bx + by * ay + az * bz),
    ]
}

/// The turn back, for a length of 1.
pub fn conjugate([x, y, z, w]: Quaternion) -> Quaternion {
    [-x, -y, -z, w]
}

/// Turns a vector. The length of `q` has to be 1.
pub fn rotate(&[x, y, z, w]: &Quaternion, &[a, b, c]: &[f32; 3]) -> [f32; 3] {
    let (a2, b2) = (a * 2.0, b * 2.0);
    [
        (1.0 - (z * z + y * y) * 2.0) * a + (y * x - w * z) * b2 + (w * y + z * x) * c * 2.0,
        (1.0 - (z * z + x * x) * 2.0) * b + (w * z + y * x) * a2 + (z * y - w * x) * c * 2.0,
        (z * x - w * y) * a2 + (z * y + w * x) * b2 + (1.0 - (y * y + x * x) * 2.0) * c,
    ]
}

/// The length of `q` has to be 1.
pub fn to_matrix(&[x, y, z, w]: &Quaternion) -> Matrix3 {
    [
        1.0 - (z * z + y * y) * 2.0,
        (y * x - w * z) * 2.0,
        (w * y + z * x) * 2.0,
        (w * z + y * x) * 2.0,
        1.0 - (z * z + x * x) * 2.0,
        (z * y - w * x) * 2.0,
        (z * x - w * y) * 2.0,
        (w * x + z * y) * 2.0,
        1.0 - (y * y + x * x) * 2.0,
    ]
}

/// For a matrix that only turns.
pub fn from_matrix(m: &Matrix3) -> Quaternion {
    let sum = m[0] + m[4] + m[8];
    if sum > 0.0 {
        let root = (sum + 1.0).sqrt();
        let scale = 0.5 / root;
        return [
            (m[7] - m[5]) * scale,
            (m[2] - m[6]) * scale,
            (m[3] - m[1]) * scale,
            root * 0.5,
        ];
    }
    let mut i = usize::from(m[0] < m[4]);
    if m[i * 4] < m[8] {
        i = 2;
    }
    let (j, k) = ((i + 1) % 3, (i + 2) % 3);
    let root = (m[i * 4] - (m[j * 4] + m[k * 4]) + 1.0).sqrt();
    let scale = 0.5 / root;
    let mut q = [0.0; 4];
    q[i] = root * 0.5;
    q[j] = (m[i * 3 + j] + m[j * 3 + i]) * scale;
    q[k] = (m[k * 3 + i] + m[i * 3 + k]) * scale;
    q[3] = (m[k * 3 + j] - m[j * 3 + k]) * scale;
    q
}

/// A quaternion and its negative turn the same way. This picks the ones closer to those before them.
pub fn make_continuous(all: &mut [Quaternion]) {
    let mut last = [0.0; 4];
    for q in all {
        if q[1] * last[1] + q[0] * last[0] + q[2] * last[2] + q[3] * last[3] < 0.0 {
            *q = q.map(|v| -v);
        }
        last = *q;
    }
}
