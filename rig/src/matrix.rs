//! Matrices of 3x3 and 4x4 numbers.

/// Row after row, for column vectors.
pub type Matrix3 = [f32; 9];
/// Row after row, for row vectors: the translation is at the end.
pub type Matrix4 = [f32; 16];

pub const IDENTITY3: Matrix3 = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
pub const IDENTITY4: Matrix4 = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// A matrix taken apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Polar {
    pub rotation: Matrix3,
    /// Scale and shear, applied before the rotation. A mirrored matrix has its mirroring here.
    pub stretch: Matrix3,
    /// Whether the rotation came as close as asked.
    pub settled: bool,
}

pub fn transpose3(m: &Matrix3) -> Matrix3 {
    [m[0], m[3], m[6], m[1], m[4], m[7], m[2], m[5], m[8]]
}

pub fn multiply3(a: &Matrix3, b: &Matrix3) -> Matrix3 {
    std::array::from_fn(|i| {
        let (row, column) = (i / 3 * 3, i % 3);
        a[row] * b[column] + a[row + 1] * b[column + 3] + a[row + 2] * b[column + 6]
    })
}

pub fn apply3(m: &Matrix3, v: &[f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| m[i * 3] * v[0] + m[i * 3 + 1] * v[1] + m[i * 3 + 2] * v[2])
}

pub fn determinant3(m: &Matrix3) -> f32 {
    (m[4] * m[8] - m[5] * m[7]) * m[0] - (m[3] * m[8] - m[6] * m[5]) * m[1]
        + (m[3] * m[7] - m[6] * m[4]) * m[2]
}

/// `None` if the matrix makes everything flat.
pub fn invert3(m: &Matrix3) -> Option<Matrix3> {
    let determinant = determinant3(m);
    if determinant == 0.0 {
        return None;
    }
    let scale = 1.0 / determinant;
    Some([
        (m[4] * m[8] - m[5] * m[7]) * scale,
        -((m[1] * m[8] - m[7] * m[2]) * scale),
        (m[1] * m[5] - m[4] * m[2]) * scale,
        -((m[8] * m[3] - m[6] * m[5]) * scale),
        (m[8] * m[0] - m[6] * m[2]) * scale,
        -((m[5] * m[0] - m[2] * m[3]) * scale),
        (m[7] * m[3] - m[6] * m[4]) * scale,
        -((m[7] * m[0] - m[6] * m[1]) * scale),
        (m[4] * m[0] - m[1] * m[3]) * scale,
    ])
}

/// Splits a matrix into a rotation and what is done before it. `None` if the matrix makes everything flat.
pub fn polar(m: &Matrix3, tolerance: f32) -> Option<Polar> {
    const MIRROR: Matrix3 = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0];
    let mut rotation = match determinant3(m) < 0.0 {
        true => multiply3(m, &MIRROR),
        false => *m,
    };
    let mut settled = false;
    for _ in 0..1000 {
        let other = transpose3(&invert3(&rotation)?);
        let next: Matrix3 = std::array::from_fn(|i| (rotation[i] + other[i]) * 0.5);
        let change: f32 = next.iter().zip(rotation).map(|(a, b)| (a - b).abs()).sum();
        rotation = next;
        if change < tolerance {
            settled = true;
            break;
        }
    }
    Some(Polar {
        stretch: multiply3(&transpose3(&rotation), m),
        rotation,
        settled,
    })
}

/// First `a`, then `b`.
pub fn multiply4(a: &Matrix4, b: &Matrix4) -> Matrix4 {
    std::array::from_fn(|i| {
        let (row, column) = (i / 4 * 4, i % 4);
        a[row + 3] * b[column + 12]
            + a[row + 2] * b[column + 8]
            + a[row + 1] * b[column + 4]
            + a[row] * b[column]
    })
}

/// The same, when the last column of `a` is 0, 0, 0, 1.
pub fn multiply4x3(a: &Matrix4, b: &Matrix4) -> Matrix4 {
    std::array::from_fn(|i| {
        let (row, column) = (i / 4 * 4, i % 4);
        let mut sum = a[row + 2] * b[column + 8];
        if row == 12 {
            sum += b[column + 12];
        }
        sum + a[row + 1] * b[column + 4] + a[row] * b[column]
    })
}

/// The first three columns, one after another, the way shaders often want them.
pub fn columns(m: &Matrix4) -> [f32; 12] {
    std::array::from_fn(|i| m[i % 4 * 4 + i / 4])
}

/// For a matrix with 0, 0, 0, 1 in its last column. `None` if it makes everything flat.
pub fn invert4x3(m: &Matrix4) -> Option<Matrix4> {
    let turned = [m[0], m[4], m[8], m[1], m[5], m[9], m[2], m[6], m[10]];
    let i = transpose3(&invert3(&turned)?);
    let back = |a: f32, b: f32, c: f32| -(b * m[13] + a * m[12] + c * m[14]);
    Some([
        i[0],
        i[1],
        i[2],
        0.0,
        i[3],
        i[4],
        i[5],
        0.0,
        i[6],
        i[7],
        i[8],
        0.0,
        back(i[0], i[3], i[6]),
        back(i[1], i[4], i[7]),
        back(i[2], i[5], i[8]),
        1.0,
    ])
}
