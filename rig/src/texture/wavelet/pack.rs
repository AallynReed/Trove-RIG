use super::{ALPHA, Band, GAPS, PLAIN, RUNS, SMALL, magnitude, round};
use crate::compression::oodle1::{Model, Writer};
use crate::texture::Picture;

/// Packs to about one byte of `compression`. The format has to be the newer one.
pub fn pack(picture: &Picture, format: i32, compression: usize) -> Vec<u8> {
    let planes = if format & ALPHA != 0 { 4 } else { 3 };
    let (width, height) = (picture.width, picture.height);
    if width * height <= SMALL {
        let pixels = picture.pixels.iter();
        return pixels.flat_map(|pixel| pixel[..planes].to_vec()).collect();
    }
    let [wide, high] = [width, height].map(|side| side.next_multiple_of(16));
    let mut made = split(picture, wide, high, format & PLAIN != 0);
    made.truncate(planes);
    let mut scratch = vec![0; wide * high];
    for plane in &mut made {
        for shift in 0..4 {
            let band = Band {
                start: 0,
                stride: wide << shift,
                width: wide >> shift,
                height: high >> shift,
            };
            apart(plane, &mut scratch, band);
        }
    }
    // Brightness counts more than the colors.
    let weights = if format & PLAIN != 0 {
        [1.0; 4]
    } else {
        [6.0, 1.0, 1.0, 1.0]
    };
    let bytes = (planes * wide * high / compression.max(1) + planes * 72) as u32;
    Packer::new(&made, wide, high).pack(&weights, bytes)
}

/// The four planes, with the last line and column repeated up to the full size.
fn split(picture: &Picture, wide: usize, high: usize, plain: bool) -> Vec<Vec<i16>> {
    let mut planes = vec![Vec::new(); 4];
    for y in 0..high {
        for x in 0..wide {
            let at = y.min(picture.height - 1) * picture.width + x.min(picture.width - 1);
            let [r, g, b, a] = picture.pixels[at].map(i16::from);
            let values = match plain {
                true => [r << 2, g << 2, b << 2, a << 2],
                false => [(r + g * 2 + b) >> 2, r - g, b - g, a],
            };
            for (plane, value) in planes.iter_mut().zip(values) {
                plane.push(value);
            }
        }
    }
    planes
}

/// Averages go on the even lines and to the left, details on the odd ones and to the right.
fn apart(values: &mut [i16], scratch: &mut [i16], band: Band) {
    let Band {
        stride,
        width,
        height,
        ..
    } = band;
    for i in 0..height / 2 {
        for x in 0..width {
            let pair = cut(|line| values[line * stride + x], i, height, height < 10);
            scratch[i * 2 * stride + x] = pair[0];
            scratch[(i * 2 + 1) * stride + x] = pair[1];
        }
    }
    for y in 0..height {
        let start = y * stride;
        for i in 0..width / 2 {
            let pair = cut(|x| scratch[start + x], i, width, width < 12);
            values[start + i] = pair[0];
            values[start + width / 2 + i] = pair[1];
        }
    }
}

fn cut(line: impl Fn(usize) -> i16, i: usize, count: usize, short: bool) -> [i16; 2] {
    if short {
        let [a, b] = [line(i * 2), line(i * 2 + 1)].map(i32::from);
        return [((a + b) / 2) as i16, (a - b) as i16];
    }
    let at = |by: isize| {
        let at = (i as isize * 2 + by).unsigned_abs();
        i32::from(line(if at < count { at } else { count * 2 - 2 - at }))
    };
    let sum = |parts: &[(i32, i32)]| {
        let parts = parts
            .iter()
            .map(|(scale, value)| scale.wrapping_mul(*value));
        round(parts.fold(0, i32::wrapping_add))
    };
    [
        sum(&[
            (0xda4b, at(0)),
            (0x609d, at(-1) + at(1)),
            (-0x1c52, at(-2) + at(2)),
            (-0x61b, at(-3) + at(3)),
            (0x9af, at(-4) + at(4)),
        ]),
        sum(&[
            (-0xc9da, at(1)),
            (0x6b08, at(0) + at(2)),
            (0xa6b, at(-1) + at(3)),
            (-0x1086, at(-2) + at(4)),
        ]),
    ]
}

/// Bits that are not packed, from the lowest of each byte up.
#[derive(Default)]
struct Plain {
    data: Vec<u8>,
    at: usize,
}

impl Plain {
    fn bits(&mut self, value: usize, count: usize) {
        for i in 0..count {
            if self.at.is_multiple_of(8) {
                self.data.push(0);
            }
            *self.data.last_mut().unwrap() |= ((value >> i & 1) as u8) << (self.at % 8);
            self.at += 1;
        }
    }

    fn sign(&mut self, value: i32) {
        if value != 0 {
            self.bits(usize::from(value < 0), 1);
        }
    }
}

/// What a scale for the values of a band costs, both estimated.
#[derive(Clone, Copy, Default)]
struct Cost {
    scale: u32,
    bits: f64,
    error: u32,
}

/// How a band is written.
struct Choice {
    band: Band,
    /// All values are the same, so there is nothing to choose.
    same: bool,
    /// How often each size comes.
    sizes: Vec<u32>,
    now: Cost,
    next: Cost,
}

impl Choice {
    fn new(plane: &[i16], band: Band) -> Self {
        let first = plane[band.start];
        let same = lines(plane, band).flatten().all(|&value| value == first);
        let mut sizes = vec![0; 1];
        for value in lines(plane, band).flatten() {
            let size = usize::from(value.unsigned_abs());
            if size >= sizes.len() {
                sizes.resize(size + 1, 0);
            }
            sizes[size] += 1;
        }
        let mut choice = Self {
            band,
            same,
            sizes,
            now: Cost::default(),
            next: Cost::default(),
        };
        choice.now = choice.cost(1);
        choice
    }

    fn cost(&self, scale: u32) -> Cost {
        let all = (self.band.width * self.band.height) as f64;
        let mut cost = Cost {
            scale,
            ..Cost::default()
        };
        for (i, group) in self.sizes.chunks(scale as usize).enumerate() {
            let count: u32 = group.iter().sum();
            for (off, &count) in group.iter().enumerate() {
                cost.error = cost.error.wrapping_add((off as u32).wrapping_mul(count));
            }
            if count > 0 {
                let count = f64::from(count);
                cost.bits += f64::from((all / count) as f32).ln() * 1.442695036924675 * count;
                if i > 0 {
                    cost.bits += count;
                }
            }
        }
        cost
    }

    fn can_grow(&self) -> bool {
        !self.same && (self.now.scale as usize) < self.sizes.len()
    }

    /// Finds the next scale that makes the band smaller.
    fn look(&mut self) {
        let mut scale = self.now.scale;
        while (scale as usize) < self.sizes.len() {
            scale += 1;
            self.next = self.cost(scale);
            if self.next.bits <= self.now.bits && self.next.error <= self.now.error {
                self.now = self.next;
            }
            if self.now.bits > self.next.bits {
                break;
            }
        }
    }
}

struct Packer<'a> {
    planes: &'a [Vec<i16>],
    wide: usize,
    high: usize,
    /// The largest amount of memory that the original needs for the statistics of a band.
    memory: usize,
}

impl<'a> Packer<'a> {
    fn new(planes: &'a [Vec<i16>], wide: usize, high: usize) -> Self {
        let memory = wide * high * 2;
        Self {
            planes,
            wide,
            high,
            memory,
        }
    }

    /// Tries a few times to get close to a size.
    fn pack(mut self, weights: &[f32], bytes: u32) -> Vec<u8> {
        let mut target = f64::from(bytes.wrapping_mul(8));
        let mut best = (target, u32::MAX);
        let mut tries = 0;
        loop {
            let (choices, fits) = self.choose(weights, target);
            let mut data = Vec::new();
            for (plane, choices) in self.planes.iter().zip(&choices) {
                self.plane(&mut data, plane, choices);
            }
            tries = if fits { 101 } else { tries + 1 };
            let size = data.len() as u32;
            if tries < 3 {
                let off = size.abs_diff(bytes);
                if off < best.1 {
                    best = (target, off);
                    tries = 0;
                }
                if off.wrapping_mul(100) / bytes > 1 {
                    target = f64::from(bytes) * target / (f64::from(size) * 8.0) * 8.0;
                    if f64::from(bytes.wrapping_mul(5) >> 1) < target * 0.125 {
                        target = f64::from(bytes.wrapping_mul(20));
                    }
                    continue;
                }
            }
            if target == best.0 {
                let memory = self.memory + self.high.next_multiple_of(16);
                let mut whole = (memory as u32).to_le_bytes().to_vec();
                whole.extend(data);
                return whole;
            }
            target = best.0;
        }
    }

    /// Makes bands coarser, always the one where that hurts least, until all fits. The other result is
    /// whether it fitted from the start.
    fn choose(&self, weights: &[f32], target: f64) -> (Vec<Vec<Choice>>, bool) {
        let mut bits = 0.0;
        let mut choices: Vec<Vec<_>> = self
            .planes
            .iter()
            .map(|plane| {
                let bands = self
                    .bands()
                    .into_iter()
                    .map(|band| Choice::new(plane, band));
                bands.collect()
            })
            .collect();
        for choice in choices.iter_mut().flatten().filter(|choice| !choice.same) {
            bits += choice.now.bits;
            choice.look();
        }
        let fits = bits <= target;
        while target < bits {
            let mut most = 0.0;
            let mut found = None;
            for (plane, weight) in choices.iter_mut().zip(weights) {
                for choice in plane[1..].iter_mut().filter(|choice| choice.can_grow()) {
                    let harm = f64::from(choice.next.error.wrapping_sub(choice.now.error));
                    let gain = (choice.now.bits - choice.next.bits) / (harm * f64::from(*weight));
                    if most < gain {
                        most = gain;
                        found = Some(choice);
                    }
                }
            }
            let Some(choice) = found else {
                break;
            };
            bits = bits - choice.now.bits + choice.next.bits;
            choice.now = choice.next;
            choice.look();
        }
        (choices, fits)
    }

    /// The averages, then the details from the coarsest on.
    fn bands(&self) -> Vec<Band> {
        let mut bands = Vec::new();
        for shift in [4, 3, 2, 1] {
            let (width, height) = (self.wide >> shift, self.high >> shift);
            let stride = self.wide << shift;
            let starts = [0, width, stride / 2, stride / 2 + width];
            let from = usize::from(shift != 4);
            bands.extend(starts[from..].iter().map(|&start| Band {
                start,
                stride,
                width,
                height,
            }));
        }
        bands
    }

    fn plane(&mut self, data: &mut Vec<u8>, plane: &[i16], choices: &[Choice]) {
        let mut out = Writer::new();
        let mut plain = Plain::default();
        self.averages(&mut out, &mut plain, plane, choices[0].band);
        for choice in &choices[1..] {
            let scale = if choice.same { 1 } else { choice.now.scale };
            let values = lines(plane, choice.band).flatten();
            let values: Vec<_> = values
                .map(|&value| i32::from(value) / scale as i32)
                .collect();
            self.details(&mut out, &mut plain, &values, choice.band.width, scale);
        }
        let mut flat = Vec::new();
        for line in plane.chunks(self.wide) {
            flat.push(line[self.wide / 2..].iter().all(|&value| value == 0));
        }
        let count = flat.iter().filter(|&&flat| flat).count();
        out.uniform(count, self.high + 1);
        let [count, high] = [count, self.high].map(|v| v as u32);
        for flat in flat {
            let (start, end) = if flat { (0, count) } else { (count, high) };
            out.put(start, end, high);
        }
        let parts = [out.finish(), plain.data].map(|mut part| {
            part.resize(part.len().next_multiple_of(4), 0);
            part
        });
        data.extend(
            parts
                .iter()
                .flat_map(|part| (part.len() as u32).to_le_bytes()),
        );
        data.extend(parts.concat());
    }

    fn averages(&mut self, out: &mut Writer, plain: &mut Plain, plane: &[i16], band: Band) {
        let first = plane[band.start];
        let same = lines(plane, band).flatten().all(|&value| value == first);
        plain.bits(same.into(), 1);
        if same {
            plain.bits((first as u16).into(), 16);
            return;
        }
        let mut offs = Vec::new();
        let mut last = i32::from(first);
        for y in 0..band.height {
            for x in 0..band.width {
                let at = band.start + y * band.stride + x;
                let above = |at: usize| i32::from(plane[at - band.stride]);
                let guess = match (x, y) {
                    (_, 0) => last,
                    (0, _) => above(at),
                    _ => (above(at) + last) / 2,
                };
                last = plane[at].into();
                offs.push(last - guess);
            }
        }
        let most = offs[1..]
            .iter()
            .map(|off| off.unsigned_abs() as usize)
            .max()
            .unwrap_or(0);
        let range = most + 1;
        self.memory = self.memory.max(memory(range));
        plain.bits(most, 16);
        plain.bits((first as u16).into(), 16);
        let mut model = Model::new(range, range);
        for &off in &offs[1..] {
            let size = off.unsigned_abs() as usize;
            model.write_or(out, size, |out| out.uniform(size, range));
            plain.sign(off);
        }
    }

    fn details(
        &mut self,
        out: &mut Writer,
        plain: &mut Plain,
        values: &[i32],
        width: usize,
        scale: u32,
    ) {
        plain.bits(scale as usize, 16);
        let first = values[0];
        let same = values.iter().all(|&value| value == first);
        plain.bits(same.into(), 1);
        if same {
            plain.bits((first as u16).into(), 16);
            return;
        }
        let most = values
            .iter()
            .map(|value| value.unsigned_abs())
            .max()
            .unwrap_or(0);
        let range = most as usize + 1;
        plain.bits(most as usize, 16);
        let kinds = magnitude(most * scale) + 1;
        self.memory = self
            .memory
            .max(((memory(range) + 8) * kinds + memory(64) + memory(256)).next_multiple_of(16));
        let mut models: Vec<_> = (0..kinds).map(|_| Model::new(range, range)).collect();
        let mut some = Model::new(64, 64);
        let mut none = Model::new(256, 256);

        out.uniform(first.unsigned_abs() as usize, range);
        plain.sign(first);
        let above = |i: usize| match i < width {
            true => values[i.saturating_sub(2)],
            false => values[i - width],
        };
        let mut around = [first; 3];
        let mut i = 1;
        let (mut run, mut gap) = (0, 0);
        while i < values.len() {
            if run == 0 && gap == 0 {
                (run, gap) = next_run(&values[i..]);
            }
            let (code, now) = match RUNS.iter().rposition(|&least| run >= least) {
                Some(place) => (60 + place, RUNS[place]),
                None => (run.min(59), run.min(59)),
            };
            run -= now;
            some.write_or(out, code, |_| plain.bits(code, 6));
            let (code, skip) = if run != 0 || gap == 0 {
                (0, 0)
            } else {
                match GAPS.iter().rposition(|&least| gap - 2 >= least) {
                    Some(place) => (252 + place, GAPS[place] + 2),
                    None => ((gap - 2).min(251), (gap - 2).min(251) + 2),
                }
            };
            gap -= skip;
            if gap < 3 {
                gap = 0;
            }
            none.write_or(out, code, |_| plain.bits(code, 8));
            for _ in 0..now {
                if i % width == 0 {
                    around = [above(i); 3];
                }
                let [left, middle, last] = around;
                let next = if i % width == width - 1 {
                    last
                } else {
                    above(i + 1)
                };
                let sum: u32 = [left, middle, last, next]
                    .iter()
                    .map(|v| v.unsigned_abs())
                    .sum();
                let value = values[i];
                let size = value.unsigned_abs() as usize;
                models[magnitude((sum * scale) >> 2)]
                    .write_or(out, size, |out| out.uniform(size, range));
                plain.sign(value);
                around = [middle, next, value];
                i += 1;
            }
            i += skip;
            if skip > 0 && i < values.len() && i % width != 0 {
                around = [above(i - 1), above(i), 0];
            }
        }
    }
}

/// How many values come before four zeros or more, and how many zeros those are.
fn next_run(values: &[i32]) -> (usize, usize) {
    let mut run = 0;
    while run < values.len() {
        let zeros = values[run..]
            .iter()
            .take_while(|&&value| value == 0)
            .count();
        if zeros > 3 {
            return (run, zeros);
        }
        run = (run + zeros + 1).min(values.len());
    }
    (run, 0)
}

fn lines(plane: &[i16], band: Band) -> impl Iterator<Item = &[i16]> {
    (0..band.height).map(move |y| &plane[band.start + y * band.stride..][..band.width])
}

/// What the original takes for the statistics of this many values.
fn memory(range: usize) -> usize {
    ((range + 5) & !3) * 6 + 0x68
}
