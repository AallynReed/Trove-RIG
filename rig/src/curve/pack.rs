//! Puts the numbers of a curve into fewer bits, and gets them back.

use std::array;
use std::f32::consts::SQRT_2;

use super::Format::{self, *};
use crate::tree::Kind;

/// The ranges a packed quaternion's parts can have, as scale and offset in sixteenths of the square root of 2.
/// Another eight have both negated.
const QUATERNION_RANGES: [[f32; 2]; 8] = [
    [16.0, -8.0],
    [8.0, -4.0],
    [4.0, -6.0],
    [4.0, -2.0],
    [4.0, 2.0],
    [2.0, -2.0],
    [2.0, -1.0],
    [2.0, 0.0],
];

/// Shorter ones have no direction.
const TINY: f32 = 1e-5;

/// Controls as a file has them. Empty where they are stored as they are.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Packing {
    pub stored: Vec<f32>,
    /// What the stored numbers are multiplied with, and what is then added.
    pub scales: Vec<f32>,
    pub offsets: Vec<f32>,
    /// For quaternions instead: which range each part has, 4 bits for each.
    pub ranges: u16,
}

/// The largest number a control can be stored as, without the flags of quaternions.
fn most(format: Format) -> f32 {
    match (format, format.stored()) {
        (D4K16uC15u, _) => 32767.0,
        (D4K8uC7u, _) => 127.0,
        (_, Kind::U16) => 65535.0,
        (_, Kind::U8) => 255.0,
        _ => 1.0,
    }
}

/// How many knots fit into a second, if the last one becomes the largest number there is.
pub(super) fn rate(format: Format, last: f32) -> f32 {
    let most = match format.stored() {
        Kind::U16 => 65535.0,
        Kind::U8 => 255.0,
        _ => return 1.0,
    };
    match format {
        D4K16uC15u | D4K8uC7u => most / last,
        // The others keep only the upper half of its bits.
        _ => f32::from_bits((most / last).to_bits() & 0xffff_0000),
    }
}

fn round(value: f32, most: f32) -> f32 {
    (value.clamp(0.0, most) + 0.5).trunc()
}

impl Packing {
    pub fn pack(format: Format, dimension: usize, controls: &[f32]) -> Self {
        match format {
            D4K16uC15u | D4K8uC7u => Self::quaternions(format, controls),
            D3I1K32fC32f | D3I1K16uC16u | D3I1K8uC8u => Self::line(format, controls),
            K16uC16u | K8uC8u | D3K16uC16u | D3K8uC8u => {
                Self::ranges(format, dimension, controls, 1)
            }
            // Only the diagonal is stored, or its first number for all of it.
            D9I3K16uC16u | D9I3K8uC8u => Self::ranges(format, dimension, controls, 4),
            D9I1K16uC16u | D9I1K8uC8u => Self::ranges(format, dimension, controls, 9),
            _ => Self::default(),
        }
    }

    fn ranges(format: Format, dimension: usize, controls: &[f32], every: usize) -> Self {
        let parts = || controls.chunks_exact(dimension);
        let (mut scales, mut offsets) = (Vec::new(), Vec::new());
        for i in (0..dimension).step_by(every) {
            let values = parts().map(|control| control[i]);
            let least = values.clone().fold(f32::INFINITY, f32::min);
            let scale = (values.fold(f32::NEG_INFINITY, f32::max) - least) * (1.0 / most(format));
            scales.push(if scale == 0.0 { 1.0 } else { scale });
            offsets.push(least);
        }
        let stored = parts().flat_map(|control| {
            let ranges = scales.iter().zip(&offsets);
            let values = control.iter().step_by(every).zip(ranges);
            values.map(|(value, (scale, offset))| round((value - offset) / scale, most(format)))
        });
        Self {
            stored: stored.collect(),
            scales: scales.clone(),
            offsets: offsets.clone(),
            ranges: 0,
        }
    }

    /// For controls that are more or less on a line: how far along they are.
    fn line(format: Format, controls: &[f32]) -> Self {
        let controls = controls.as_chunks::<3>().0;
        let (start, line) = fit_line(controls);
        let length = dot(line, line).sqrt();
        let part = 1.0 / (length * length);
        let along = controls.iter().map(|control| {
            let along = dot(array::from_fn(|i| control[i] - start[i]), line) * part;
            match most(format) {
                1.0 => along,
                most => round(along * most, most),
            }
        });
        Self {
            stored: along.collect(),
            scales: line.map(|v| v * (1.0 / most(format))).to_vec(),
            offsets: start.to_vec(),
            ranges: 0,
        }
    }

    fn quaternions(format: Format, controls: &[f32]) -> Self {
        let most = most(format);
        let (mut least, mut greatest) = ([2.0f32; 4], [-2.0f32; 4]);
        let mut parts = Vec::new();
        for &control in controls.as_chunks::<4>().0 {
            let [x, y, z, w] = control;
            let length = (y * y + x * x + z * z + w * w).sqrt();
            let control = match length > TINY {
                true => control.map(|value| value * (1.0 / length)),
                false => [0.0, 0.0, 0.0, 1.0],
            };
            let mut largest = 0;
            for i in 1..4 {
                if control[i].abs() > control[largest].abs() {
                    largest = i;
                }
            }
            for i in (0..4).filter(|&i| i != largest) {
                least[i] = least[i].min(control[i]);
                greatest[i] = greatest[i].max(control[i]);
            }
            parts.push((control, largest));
        }
        // The narrowest range that has all of them.
        let mut ranges = 0;
        for i in (0..4).filter(|&i| least[i] <= greatest[i]) {
            let fits = |&entry: &usize| {
                let [scale, offset] = range(entry);
                offset <= least[i] && greatest[i] <= offset + scale
            };
            ranges |= ((0..8).rev().find(fits).unwrap_or(0) as u16) << (i * 4);
        }
        let mut stored = Vec::with_capacity(parts.len() * 3);
        for (control, largest) in parts {
            // The flags above the numbers: the sign of the largest part, and which one it is.
            let flags = [control[largest] < 0.0, largest & 2 != 0, largest & 1 != 0];
            for (i, flag) in flags.into_iter().enumerate() {
                let place = (largest + 1 + i) % 4;
                let [scale, offset] = range(usize::from(ranges >> (place * 4) & 15));
                let number = round((control[place] - offset) / (scale * (1.0 / most)), most);
                stored.push(if flag { number + most + 1.0 } else { number });
            }
        }
        Self {
            stored,
            ranges,
            ..Self::default()
        }
    }

    pub fn unpack(&self, format: Format, dimension: usize) -> Vec<f32> {
        if matches!(format, D4K16uC15u | D4K8uC7u) {
            return self.unpack_quaternions(most(format));
        }
        let width = format.width(dimension);
        // Of a scale without shear, only the diagonal is stored.
        let diagonal = format.dimension() == Some(9);
        let part = |control: &[f32], i: usize| match (diagonal, i % 4) {
            (true, 1..) => 0.0,
            (true, _) => {
                let i = i / 4 % width;
                control[i] * self.scales[i] + self.offsets[i]
            }
            _ => control[i % width] * self.scales[i] + self.offsets[i],
        };
        let controls = self.stored.chunks_exact(width);
        let unpacked = controls.flat_map(|control| (0..dimension).map(move |i| part(control, i)));
        unpacked.collect()
    }

    fn unpack_quaternions(&self, most: f32) -> Vec<f32> {
        let ranges: [_; 4] = array::from_fn(|i| {
            let [scale, offset] = range(usize::from(self.ranges >> (i * 4) & 15));
            (scale * (1.0 / most), offset)
        });
        let mut controls = Vec::with_capacity(self.stored.len() / 3 * 4);
        for stored in self.stored.as_chunks().0 {
            let (numbers, negative, largest) = split_flags(stored, most);
            let (mut control, mut sum) = ([0.0; 4], 0.0);
            for (i, number) in numbers.into_iter().enumerate() {
                let place = (largest + 1 + i) % 4;
                let (scale, offset) = ranges[place];
                control[place] = number * scale + offset;
                sum += control[place] * control[place];
            }
            let left = f32::max(1.0 - sum, 0.0).sqrt();
            control[largest] = if negative { -left } else { left };
            controls.extend(control);
        }
        controls
    }

    /// Part `i` becomes `from[i] * scales[i] + offsets[i]` of the old ones. Returns `false` where the format has no way
    /// to say that.
    pub fn remap(
        &mut self,
        format: Format,
        from: &[usize],
        scales: &[f32],
        offsets: &[f32],
    ) -> bool {
        if matches!(format, D4K16uC15u | D4K8uC7u) {
            return self.remap_quaternions(most(format), from, scales, offsets);
        }
        let width = format.width(from.len());
        let mut parts: Vec<usize> = (0..from.len()).collect();
        let mut sources = from.to_vec();
        if format.dimension() == Some(9) {
            let same = |values: &[f32]| values[0] == values[4] && values[0] == values[8];
            let kept = (0..9).all(|i| match i % 4 {
                0 => from[i].is_multiple_of(4),
                _ => !from[i].is_multiple_of(4) && offsets[i] == 0.0,
            });
            if !kept || width == 1 && !(same(scales) && same(offsets)) {
                return false;
            }
            parts = (0..width).map(|i| i * 4).collect();
            sources = parts.iter().map(|&i| from[i] / 4).collect();
            if width == 1 {
                sources = vec![0];
            }
        }
        let old = self.clone();
        for (i, (&part, &source)) in parts.iter().zip(&sources).enumerate() {
            self.scales[i] = old.scales[source] * scales[part];
            self.offsets[i] = old.offsets[source] * scales[part] + offsets[part];
        }
        if width > 1 {
            let stored = old.stored.chunks_exact(width);
            let stored = stored.flat_map(|control| sources.iter().map(|&source| control[source]));
            self.stored = stored.collect();
        }
        true
    }

    fn remap_quaternions(
        &mut self,
        most: f32,
        from: &[usize],
        scales: &[f32],
        offsets: &[f32],
    ) -> bool {
        let all = (0..4).all(|i| from.contains(&i));
        if !all || scales.iter().any(|s| s.abs() != 1.0) || offsets.iter().any(|&o| o != 0.0) {
            return false;
        }
        let ranges = from
            .iter()
            .zip(scales)
            .enumerate()
            .map(|(i, (from, &scale))| {
                // The other half of the ranges are the same ones negated.
                let range = self.ranges >> (from * 4) & 15 ^ if scale < 0.0 { 8 } else { 0 };
                range << (i * 4)
            });
        self.ranges = ranges.sum();
        for stored in self.stored.as_chunks_mut().0 {
            let (numbers, negative, largest) = split_flags(stored, most);
            let old: [_; 4] = array::from_fn(|i| match (i + 3 - largest) % 4 {
                3 => 0.0,
                place => numbers[place],
            });
            let largest = from.iter().position(|&from| from == largest).unwrap_or(0);
            let negative = negative != (scales[largest] < 0.0);
            let flags = [negative, largest & 2 != 0, largest & 1 != 0];
            *stored = array::from_fn(|i| {
                let number = old[from[(largest + 1 + i) % 4]];
                if flags[i] {
                    number + most + 1.0
                } else {
                    number
                }
            });
        }
        true
    }
}

/// Three parts of each quaternion are stored. The bits above them give the sign and the place of the largest one,
/// which follows from the others.
fn split_flags(stored: &[f32; 3], most: f32) -> ([f32; 3], bool, usize) {
    let flags = stored.map(|number| number > most);
    let numbers = stored.map(|number| {
        if number > most {
            number - most - 1.0
        } else {
            number
        }
    });
    let largest = usize::from(flags[1]) * 2 + usize::from(flags[2]);
    (numbers, flags[0], largest)
}

fn range(entry: usize) -> [f32; 2] {
    let unit = if entry < 8 { SQRT_2 } else { -SQRT_2 } / 16.0;
    QUATERNION_RANGES[entry % 8].map(|value| value * unit)
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The line that is closest to all points, from the first of them on it to the last.
fn fit_line(points: &[[f32; 3]]) -> ([f32; 3], [f32; 3]) {
    let share = 1.0 / points.len() as f32;
    let mut middle = [0.0; 3];
    for point in points {
        middle = array::from_fn(|i| middle[i] + point[i]);
    }
    let middle = middle.map(|sum| sum * share);
    let mut spread = [[0.0; 3]; 3];
    for point in points {
        let away: [f32; 3] = array::from_fn(|i| point[i] - middle[i]);
        spread = array::from_fn(|i| array::from_fn(|j| spread[i][j] + away[i] * away[j]));
    }
    let spread = spread.map(|row| row.map(|sum| sum * share));
    // Whatever the start, this turns towards the direction in which they are spread the most.
    let mut direction = [1.0, 2.0, 3.0];
    for _ in 0..25 {
        let next = spread.map(|row| dot(direction, row));
        let length = dot(next, next).sqrt();
        direction = match length > TINY {
            true => next.map(|value| value * (1.0 / length)),
            false => [0.0; 3],
        };
    }
    let along = points.iter().map(|&point| dot(point, direction));
    let least = along.clone().fold(f32::INFINITY, f32::min);
    let length = along.fold(f32::NEG_INFINITY, f32::max) - least;
    if length == 0.0 {
        return (points[0], [1.0; 3]);
    }
    let before = dot(middle, direction) - least;
    let start = array::from_fn(|i| middle[i] - before * direction[i]);
    (start, direction.map(|value| length * value))
}
