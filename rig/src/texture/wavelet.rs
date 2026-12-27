//! Bink textures: a plane for each color, taken apart by wavelets four times.
//!
//! Each time the averages go on the even lines and in the left half, so the next, smaller step works on
//! every other line of the same plane.

mod pack;

pub use pack::pack;

use crate::compression::{oodle0, oodle1};

/// Pictures up to this many pixels are not packed.
pub const SMALL: usize = 256;

const ALPHA: i32 = 1;
/// The planes are red, green and blue, not brightness and two differences.
const PLAIN: i32 = 2;
/// Uses the newer way to pack numbers.
pub const NEWER: i32 = 4;

/// What the largest codes for runs of values and of zeros stand for.
const RUNS: [usize; 4] = [128, 256, 512, 1024];
const GAPS: [usize; 4] = [512, 1024, 2048, 3072];

/// One of the two ways to pack numbers.
trait Coder {
    type Model;
    fn model(range: usize) -> Self::Model;
    fn uniform(&mut self, total: usize) -> Option<usize>;
    /// Whether it is one of the first `count` of `total`.
    fn first(&mut self, count: usize, total: usize) -> Option<bool>;
    /// `new` reads a value that did not come yet. Without it, those are any in the range.
    fn read(
        &mut self,
        model: &mut Self::Model,
        new: impl FnOnce(&mut Self) -> Option<usize>,
    ) -> Option<usize>;
}

impl Coder for oodle0::Bits<'_> {
    type Model = oodle0::Model;

    fn model(range: usize) -> Self::Model {
        oodle0::Model::new(range)
    }

    fn uniform(&mut self, total: usize) -> Option<usize> {
        self.uniform(total)
    }

    fn first(&mut self, count: usize, total: usize) -> Option<bool> {
        let [count, total] = [count, total].map(|v| v as u32);
        let first = self.locate(total) < count;
        match first {
            true => self.take(0, count, total)?,
            false => self.take(count, total - count, total)?,
        }
        Some(first)
    }

    fn read(
        &mut self,
        model: &mut Self::Model,
        new: impl FnOnce(&mut Self) -> Option<usize>,
    ) -> Option<usize> {
        model.read_or(self, new)
    }
}

impl Coder for oodle1::Bits<'_> {
    type Model = oodle1::Model;

    fn model(range: usize) -> Self::Model {
        oodle1::Model::new(range, range)
    }

    fn uniform(&mut self, total: usize) -> Option<usize> {
        self.uniform(total)
    }

    fn first(&mut self, count: usize, total: usize) -> Option<bool> {
        let [count, total] = [count, total].map(|v| v as u32);
        let (step, value) = self.locate(total)?;
        let first = value < count;
        let (start, end) = if first { (0, count) } else { (count, total) };
        self.take(step, start, end, total);
        Some(first)
    }

    fn read(
        &mut self,
        model: &mut Self::Model,
        new: impl FnOnce(&mut Self) -> Option<usize>,
    ) -> Option<usize> {
        model.read_or(self, new)
    }
}

/// Bits that are not packed, from the lowest of each byte up.
struct Plain<'a> {
    data: &'a [u8],
    at: usize,
}

impl Plain<'_> {
    fn bits(&mut self, count: usize) -> Option<usize> {
        let mut value = 0;
        for i in 0..count {
            let byte = self.data.get(self.at / 8)?;
            value |= usize::from(byte >> (self.at % 8) & 1) << i;
            self.at += 1;
        }
        Some(value)
    }

    fn signed(&mut self, value: usize) -> Option<i32> {
        let value = value as i32;
        Some(match value != 0 && self.bits(1)? == 1 {
            true => -value,
            false => value,
        })
    }
}

/// Where a part of the plane is, in values.
#[derive(Clone, Copy)]
struct Band {
    start: usize,
    stride: usize,
    width: usize,
    height: usize,
}

pub fn read(data: &[u8], width: usize, height: usize, format: i32) -> Option<Vec<[u8; 4]>> {
    let planes = if format & ALPHA != 0 { 4 } else { 3 };
    if width * height <= SMALL {
        let pixels = data.get(..width * height * planes)?.chunks_exact(planes);
        return Some(
            pixels
                .map(|p| [p[0], p[1], p[2], p.get(3).copied().unwrap_or(255)])
                .collect(),
        );
    }
    let [wide, high] = [width, height].map(|side| side.next_multiple_of(16));
    let mut rest = data.get(4..)?;
    let mut made = Vec::new();
    for _ in 0..planes {
        let (plane, size) = match format & NEWER {
            0 => plane(rest, wide, high, |data| oodle0::Bits::new(data, false))?,
            _ => plane(rest, wide, high, oodle1::Bits::new)?,
        };
        made.push(plane);
        rest = rest.get(size..)?;
    }
    let color = |i: usize| {
        let at = |plane: usize| i32::from(made[plane][i]);
        let mut color = match format & PLAIN {
            0 => {
                let green = at(0) - (at(1) + at(2)) / 4;
                [at(1) + green, green, at(2) + green, 255]
            }
            _ => [at(0) >> 2, at(1) >> 2, at(2) >> 2, 255],
        };
        if planes == 4 {
            color[3] = if format & PLAIN == 0 {
                at(3)
            } else {
                at(3) >> 2
            };
        }
        color.map(|v| v.clamp(0, 255) as u8)
    };
    let places = (0..height).flat_map(|y| (0..width).map(move |x| y * wide + x));
    Some(places.map(color).collect())
}

/// The plane and how many bytes it took.
fn plane<'a, C: Coder>(
    data: &'a [u8],
    wide: usize,
    high: usize,
    open: impl FnOnce(&'a [u8]) -> Option<C>,
) -> Option<(Vec<i16>, usize)> {
    let (sizes, body) = data.split_at_checked(8)?;
    let size = |at: usize| u32::from_le_bytes(sizes[at..at + 4].try_into().unwrap()) as usize;
    let (packed, whole) = (size(0), size(4));
    let mut coder = open(body)?;
    let mut plain = Plain {
        data: body.get(packed..)?,
        at: 0,
    };
    let mut values = vec![0; wide * high];
    for shift in [4, 3, 2, 1] {
        let (width, height) = (wide >> shift, high >> shift);
        let stride = wide << shift;
        let band = |start: usize| Band {
            start,
            stride,
            width,
            height,
        };
        if shift == 4 {
            averages(&mut coder, &mut plain, &mut values, band(0))?;
        }
        for start in [width, stride / 2, stride / 2 + width] {
            details(&mut coder, &mut plain, &mut values, band(start))?;
        }
    }
    // Lines without details.
    let count = coder.uniform(high + 1)?;
    let mut flat = Vec::with_capacity(high);
    for _ in 0..high {
        flat.push(coder.first(count, high)?);
    }
    let mut scratch = vec![0; values.len()];
    for shift in [3, 2, 1, 0] {
        let band = Band {
            start: 0,
            stride: wide << shift,
            width: wide >> shift,
            height: high >> shift,
        };
        together(&mut values, &mut scratch, band, |line| {
            shift == 0 && flat[line]
        });
    }
    Some((values, packed.checked_add(whole)?.checked_add(8)?))
}

/// How far each value is from what the ones to the left and above say.
fn averages<C: Coder>(
    coder: &mut C,
    plain: &mut Plain,
    values: &mut [i16],
    band: Band,
) -> Option<()> {
    if plain.bits(1)? == 1 {
        fill(values, band, plain.bits(16)? as i16);
        return Some(());
    }
    let range = plain.bits(16)? + 1;
    let mut model = C::model(range);
    let mut last = plain.bits(16)? as i32;
    values[band.start] = last as i16;
    for y in 0..band.height {
        for x in 0..band.width {
            if (x, y) == (0, 0) {
                continue;
            }
            let at = band.start + y * band.stride + x;
            let value = coder.read(&mut model, |coder| coder.uniform(range))?;
            let above = |at: usize| i32::from(values[at - band.stride]);
            let guess = match (x, y) {
                (_, 0) => last,
                (0, _) => above(at),
                _ => (above(at) + last) / 2,
            };
            last = guess + plain.signed(value)?;
            values[at] = last as i16;
        }
    }
    Some(())
}

/// Mostly zeros. How large the others are depends on what is around them.
fn details<C: Coder>(
    coder: &mut C,
    plain: &mut Plain,
    values: &mut [i16],
    band: Band,
) -> Option<()> {
    let scale = plain.bits(16)? as i32;
    if plain.bits(1)? == 1 {
        let value = plain.bits(16)? as i32;
        fill(values, band, value.wrapping_mul(scale) as i16);
        return Some(());
    }
    let range = plain.bits(16)? + 1;
    let kinds = magnitude((range as u32 - 1).wrapping_mul(scale as u32)) + 1;
    let mut models: Vec<_> = (0..kinds).map(|_| C::model(range)).collect();
    let mut some = C::model(64);
    let mut none = C::model(256);

    let first = coder.uniform(range)?;
    let first = plain.signed(first)?.wrapping_mul(scale);
    values[band.start] = first as i16;
    let count = band.width * band.height;
    let mut i = 1;
    // What is above on the left and above, and the last value.
    let mut around = [first; 3];
    let place = |i: usize| band.start + i / band.width * band.stride + i % band.width;
    // The first line has none above it. Its own values, two back, take that place.
    let above = |values: &[i16], i: usize| -> i32 {
        match i < band.width {
            true => values[band.start + i.saturating_sub(2)].into(),
            false => values[place(i) - band.stride].into(),
        }
    };
    while i < count {
        let run = coder.read(&mut some, |_| plain.bits(6))?;
        let gap = coder.read(&mut none, |_| plain.bits(8))?;
        let run = RUNS.get(run.wrapping_sub(60)).copied().unwrap_or(run);
        let gap = match gap {
            0 => 0,
            1..252 => gap + 2,
            _ => GAPS[gap - 252] + 2,
        };
        for _ in 0..run {
            if i == count {
                return Some(());
            }
            if i % band.width == 0 {
                around = [above(values, i); 3];
            }
            let [left, middle, last] = around;
            let end = i % band.width == band.width - 1;
            let next = match end {
                true => last,
                false => above(values, i + 1),
            };
            let sizes = [left, middle, last, next].map(i32::unsigned_abs);
            let sum = sizes.into_iter().fold(0, u32::wrapping_add);
            let model = models.get_mut(magnitude(sum >> 2))?;
            let value = coder.read(model, |coder| coder.uniform(range))?;
            let value = plain.signed(value)?.wrapping_mul(scale);
            values[place(i)] = value as i16;
            around = [middle, next, value];
            i += 1;
        }
        if gap > 0 {
            i = (i + gap).min(count);
            if i < count && i % band.width != 0 {
                around = [above(values, i - 1), above(values, i), 0];
            }
        }
    }
    Some(())
}

/// How many bits a value takes.
fn magnitude(value: u32) -> usize {
    (32 - value.leading_zeros()) as usize
}

fn fill(values: &mut [i16], band: Band, value: i16) {
    for y in 0..band.height {
        let start = band.start + y * band.stride;
        values[start..start + band.width].fill(value);
    }
}

/// Puts averages and details of a band back together. Lines that are `flat` have no details to their right.
fn together(values: &mut [i16], scratch: &mut [i16], band: Band, flat: impl Fn(usize) -> bool) {
    let half = band.width / 2;
    for y in 0..band.height {
        let start = y * band.stride;
        let line = &values[start..start + band.width];
        let detail = |i: usize| if flat(y) { 0 } else { line[half + i] };
        for i in 0..half {
            let pair = join(|i| line[i], detail, i, half, band.width < 12);
            scratch[start + i * 2..][..2].copy_from_slice(&pair);
        }
    }
    let half = band.height / 2;
    for i in 0..half {
        for x in 0..band.width {
            let at = |line: usize| scratch[line * band.stride + x];
            let pair = join(|i| at(i * 2), |i| at(i * 2 + 1), i, half, band.height < 10);
            values[i * 2 * band.stride + x] = pair[0];
            values[(i * 2 + 1) * band.stride + x] = pair[1];
        }
    }
}

/// The two values that the wavelets at `i` and around it make. Both ends of a line are mirrored.
/// Short lines only use the ones at `i`.
fn join(
    low: impl Fn(usize) -> i16,
    high: impl Fn(usize) -> i16,
    i: usize,
    half: usize,
    short: bool,
) -> [i16; 2] {
    if short {
        let (low, high) = (i32::from(low(i)) * 2, i32::from(high(i)));
        let halved = |v: i32| ((v + if v < 0 { -2 } else { 1 }) / 2) as i16;
        return [low + high, low - high].map(halved);
    }
    let low = |by: isize| {
        let at = (i as isize + by).unsigned_abs();
        i32::from(low(if at < half { at } else { half * 2 - 1 - at }))
    };
    let high = |by: isize| {
        let at = i as isize + by;
        let at = if at < 0 { -1 - at } else { at } as usize;
        i32::from(high(if at < half { at } else { half * 2 - 2 - at }))
    };
    let sum = |parts: &[(i32, i32)]| {
        let sum = parts.iter().fold(0i32, |sum, (scale, value)| {
            sum.wrapping_add(scale.wrapping_mul(*value))
        });
        round(sum)
    };
    [
        sum(&[
            (0xc9da, low(0)),
            (-0xa6b, low(-1) + low(1)),
            (0x609d, high(-1) + high(0)),
            (-0x61b, high(-2) + high(1)),
        ]),
        sum(&[
            (0x6b08, low(0) + low(1)),
            (-0x1086, low(-1) + low(2)),
            (-0xda4a, high(0)),
            (0x1c52, high(-1) + high(1)),
            (-0x9af, high(-2) + high(2)),
        ]),
    ]
}

/// Down by 16 bits. Sums that got too large wrap around the way they do in the original.
fn round(sum: i32) -> i16 {
    let sum = sum.wrapping_add(if sum < 0 { -0x8000 } else { 0x7fff });
    (sum.wrapping_add(if sum < 0 { 0xffff } else { 0 }) >> 16) as i16
}
