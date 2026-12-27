//! Values between the knots of a curve.

/// The highest degree a curve can have.
pub const MAX_DEGREE: usize = 3;

/// How much each of the last `degree + 1` controls counts at `t`. `knots` has the `degree` knots before `t` and as
/// many after it; a curve of degree 0 needs none.
pub(super) fn weights(degree: usize, knots: &[f32], t: f32) -> [f32; 4] {
    // Where two knots are the same, the original divides by zero. Here the curve stays where it was.
    let part = |from: usize, to: usize| match knots[to] - knots[from] {
        0.0 => 0.0,
        length => (t - knots[from]) / length,
    };
    match degree {
        0 => [1.0, 0.0, 0.0, 0.0],
        1 => {
            let part = part(0, 1);
            [1.0 - part, part, 0.0, 0.0]
        }
        2 => {
            let (wide, near) = (part(0, 2), part(1, 2));
            let most = (wide + near) - wide * near;
            let late = part(1, 3) * near;
            [1.0 - most, most - late, late, 0.0]
        }
        _ => {
            let (first, second, third) = (part(0, 3), part(1, 3), part(2, 3));
            let (fourth, fifth, sixth) = (part(1, 4), part(2, 4), part(2, 5));
            let before = (1.0 - second) * (1.0 - third);
            let early = (1.0 - third) * second;
            let late = (1.0 - fifth) * third;
            let after = fifth * third;
            [
                (1.0 - first) * before,
                early * (1.0 - fourth) + before * first + late * (1.0 - fourth),
                (late + early) * fourth + (1.0 - sixth) * after,
                after * sixth,
            ]
        }
    }
}

/// Mixes `degree + 1` controls, one after another in `controls`, for the time `t` between the middle two of the
/// `2 * degree` knots. `normalize` makes the length of the result 1.
pub fn sample(
    degree: usize,
    knots: &[f32],
    controls: &[f32],
    normalize: bool,
    t: f32,
    out: &mut [f32],
) {
    assert!(degree <= MAX_DEGREE, "no curve has the degree {degree}");
    assert_eq!(knots.len(), 2 * degree);
    assert_eq!(controls.len(), (degree + 1) * out.len());
    let weights = weights(degree, knots, t);
    let size = out.len();
    for (i, out) in out.iter_mut().enumerate() {
        *out = weights[0] * controls[i];
        for (control, weight) in controls.chunks(size).zip(weights).skip(1) {
            *out += weight * control[i];
        }
    }
    if normalize {
        self::normalize(degree, out);
    }
}

fn normalize(degree: usize, out: &mut [f32]) {
    let square = length_squared(out);
    let scale = match out.len() {
        // The original leaves these as they are, as controls are normal already.
        1..=4 | 9 if degree == 0 => return,
        // Close enough for normals that are nearly right.
        3 => (3.0 - square) * 0.5,
        _ => 1.0 / square.sqrt(),
    };
    out.iter_mut().for_each(|value| *value *= scale);
}

/// Adds in the order of the original, which matters for the last bit.
fn length_squared(values: &[f32]) -> f32 {
    let (whole, rest) = values.as_chunks::<8>();
    let mut sums = [0.0; 4];
    for eight in whole {
        for (i, sum) in sums.iter_mut().enumerate() {
            *sum = *sum + eight[i] * eight[i] + eight[i + 4] * eight[i + 4];
        }
    }
    let sum = (sums[0] + sums[2]) + (sums[1] + sums[3]);
    rest.iter().fold(sum, |sum, value| sum + value * value)
}

/// Turns quaternions around where that brings them closer to the one before. Both ways are the same orientation, but
/// mixing them needs them close together.
pub fn align_quaternions(quaternions: &mut [[f32; 4]]) {
    let mut before = [0.0; 4];
    for quaternion in quaternions {
        let [x, y, z, w] = *quaternion;
        if y * before[1] + x * before[0] + z * before[2] + w * before[3] < 0.0 {
            *quaternion = quaternion.map(|value| -value);
        }
        before = *quaternion;
    }
}
