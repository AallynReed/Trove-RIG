//! Curves: how a position, an orientation, a scale or some other numbers change during an animation.

pub mod bspline;

use std::array;
use std::f32::consts::SQRT_2;

use crate::error::{FileError, damaged};
use crate::tree::{Kind, Object};
use bspline::MAX_DEGREE;

/// The ways a file can store a curve, in the order of their numbers. The names say how many bits a knot (K) and a
/// control (C) have, how many numbers a control stands for (D), and how many of them are stored (I).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    Keyframes32f,
    K32fC32f,
    Identity,
    Constant32f,
    D3Constant32f,
    D4Constant32f,
    K16uC16u,
    K8uC8u,
    D4K16uC15u,
    D4K8uC7u,
    D3K16uC16u,
    D3K8uC8u,
    D9I1K16uC16u,
    D9I3K16uC16u,
    D9I1K8uC8u,
    D9I3K8uC8u,
    D3I1K32fC32f,
    D3I1K16uC16u,
    D3I1K8uC8u,
}

use Format::*;

/// A time in an animation, from 0 to its duration. In a loop, curves go on past their start or end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    pub time: f32,
    pub duration: f32,
    /// Which keyframe it is, for curves that have one for every step.
    pub frame: usize,
    pub loops_before: bool,
    pub loops_after: bool,
}

/// A curve with its numbers unpacked.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    format: Format,
    degree: usize,
    dimension: usize,
    /// As stored. Times `step` they are times, and a time times `rate` can be compared with them.
    knots: Vec<f32>,
    rate: f32,
    step: f32,
    controls: Vec<f32>,
}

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

impl Format {
    pub const ALL: [Self; 19] = [
        Keyframes32f,
        K32fC32f,
        Identity,
        Constant32f,
        D3Constant32f,
        D4Constant32f,
        K16uC16u,
        K8uC8u,
        D4K16uC15u,
        D4K8uC7u,
        D3K16uC16u,
        D3K8uC8u,
        D9I1K16uC16u,
        D9I3K16uC16u,
        D9I1K8uC8u,
        D9I3K8uC8u,
        D3I1K32fC32f,
        D3I1K16uC16u,
        D3I1K8uC8u,
    ];

    /// The only number of values it can have, if it isn't free.
    pub fn dimension(self) -> Option<usize> {
        match self {
            D3Constant32f | D3K16uC16u | D3K8uC8u | D3I1K32fC32f | D3I1K16uC16u | D3I1K8uC8u => {
                Some(3)
            }
            D4Constant32f | D4K16uC15u | D4K8uC7u => Some(4),
            D9I1K16uC16u | D9I3K16uC16u | D9I1K8uC8u | D9I3K8uC8u => Some(9),
            _ => None,
        }
    }

    /// What its knots and controls are stored as.
    fn stored(self) -> Kind {
        match self {
            K16uC16u | D4K16uC15u | D3K16uC16u | D9I1K16uC16u | D9I3K16uC16u | D3I1K16uC16u => {
                Kind::U16
            }
            K8uC8u | D4K8uC7u | D3K8uC8u | D9I1K8uC8u | D9I3K8uC8u | D3I1K8uC8u => Kind::U8,
            _ => Kind::F32,
        }
    }

    /// How many numbers a control is stored as.
    fn width(self, dimension: usize) -> usize {
        match self {
            D4K16uC15u | D4K8uC7u | D9I3K16uC16u | D9I3K8uC8u => 3,
            D9I1K16uC16u | D9I1K8uC8u | D3I1K32fC32f | D3I1K16uC16u | D3I1K8uC8u => 1,
            _ => dimension,
        }
    }
}

impl Moment {
    /// `time_step` is the time between two keyframes.
    pub fn new(time: f32, duration: f32, time_step: f32) -> Self {
        let frame = time / time_step;
        Self {
            time,
            duration,
            frame: if time == duration { frame + 0.5 } else { frame } as usize,
            loops_before: false,
            loops_after: false,
        }
    }
}

impl Curve {
    /// `object` has a type like `Curve2`, and the curve gives `dimension` numbers.
    pub fn read(object: &Object, dimension: usize) -> Result<Self, FileError> {
        let Some(data) = object.object("CurveData")? else {
            return damaged("a curve without data");
        };
        // Its name has the format in it, so it is found by its place.
        let first = data.structure().fields.first();
        let name = first.filter(|field| field.kind == Kind::Inline);
        let header = match name.and_then(|field| field.name.as_deref()) {
            Some(name) => data.object(name)?,
            None => None,
        };
        let Some(header) = header else {
            return damaged("a curve without a format");
        };
        let number = header.integer("Format")?;
        let Some(&format) = usize::try_from(number)
            .ok()
            .and_then(|n| Format::ALL.get(n))
        else {
            return damaged(format!("unknown curve format {number}"));
        };
        let degree = header.integer("Degree")?;
        if !(0..=MAX_DEGREE as i32).contains(&degree) {
            return damaged(format!("a curve of degree {degree}"));
        }
        let own = match format {
            Keyframes32f => Some(data.integer("Dimension")? as usize),
            _ => format.dimension(),
        };
        if own.is_some_and(|own| own != dimension) || dimension == 0 {
            return damaged(format!("a {format:?} curve for {dimension} numbers"));
        }
        let mut curve = Self {
            format,
            degree: degree as usize,
            dimension,
            knots: Vec::new(),
            rate: 1.0,
            step: 1.0,
            controls: Vec::new(),
        };
        match format {
            Identity => {}
            D3Constant32f => curve.controls = data.floats::<3>("Controls")?.to_vec(),
            D4Constant32f => curve.controls = data.floats::<4>("Controls")?.to_vec(),
            Keyframes32f | Constant32f => {
                curve.controls = numbers(&data, "Controls", Kind::F32)?;
            }
            _ => curve.read_knots(&data)?,
        }
        curve.check()?;
        Ok(curve)
    }

    fn read_knots(&mut self, data: &Object) -> Result<(), FileError> {
        let (format, kind) = (self.format, self.format.stored());
        let width = format.width(self.dimension);
        let stored = if format == K32fC32f {
            self.knots = numbers(data, "Knots", kind)?;
            numbers(data, "Controls", kind)?
        } else {
            let mut knots = numbers(data, "KnotsControls", kind)?;
            let controls = knots.split_off(knots.len() / (width + 1));
            self.knots = knots;
            controls
        };
        // Controls without knots are keyframes.
        if !self.knots.is_empty() && stored.len() != self.knots.len() * width {
            let (knots, controls) = (self.knots.len(), stored.len());
            return damaged(format!(
                "a curve with {knots} knots and {controls} numbers for its controls"
            ));
        }
        self.rate = match format {
            K32fC32f | D3I1K32fC32f => 1.0,
            D4K16uC15u | D4K8uC7u => data.floats::<1>("OneOverKnotScale")?[0],
            _ => f32::from_bits((data.integer("OneOverKnotScaleTrunc")? as u32) << 16),
        };
        self.step = 1.0 / self.rate;
        self.controls = match format {
            K32fC32f => stored,
            D4K16uC15u | D4K8uC7u => quaternions(data, &stored, format)?,
            _ => {
                let (scales, offsets) = scales(data, format, self.dimension)?;
                // Of a scale without shear, only the diagonal is stored.
                let own = format.dimension().unwrap_or(0);
                let part = |control: &[f32], i: usize| match (own, i % 4) {
                    (9, 1..) => 0.0,
                    (9, _) => {
                        let i = i / 4 % width;
                        control[i] * scales[i] + offsets[i]
                    }
                    _ => control[i % width] * scales[i] + offsets[i],
                };
                let controls = stored.chunks_exact(width);
                let unpacked =
                    controls.flat_map(|control| (0..self.dimension).map(move |i| part(control, i)));
                unpacked.collect()
            }
        };
        Ok(())
    }

    fn check(&self) -> Result<(), FileError> {
        let (count, rest) = (
            self.controls.len() / self.dimension,
            self.controls.len() % self.dimension,
        );
        let enough = match self.format {
            Keyframes32f => count > 0,
            Constant32f => count == 1,
            _ => true,
        };
        if rest != 0 || !enough {
            let controls = self.controls.len();
            return damaged(format!(
                "a {:?} curve with {controls} numbers for {}",
                self.format, self.dimension
            ));
        }
        if !self.knots.is_sorted() {
            return damaged("a curve with knots out of order");
        }
        if self
            .controls
            .iter()
            .chain(&self.knots)
            .any(|v| !v.is_finite())
        {
            return damaged("a curve that isn't finite");
        }
        Ok(())
    }

    pub fn format(&self) -> Format {
        self.format
    }

    pub fn degree(&self) -> usize {
        self.degree
    }

    pub fn dimension(&self) -> usize {
        self.dimension
    }

    /// The number of controls: one for each knot, or for each keyframe.
    pub fn len(&self) -> usize {
        self.controls.len() / self.dimension
    }

    pub fn is_empty(&self) -> bool {
        self.controls.is_empty()
    }

    /// Whether this leaves things as they are. Blending treats that differently from a curve that happens to.
    pub fn is_identity(&self) -> bool {
        self.is_empty()
    }

    pub fn is_constant(&self) -> bool {
        self.len() == 1 && !self.is_keyframed()
    }

    pub fn is_keyframed(&self) -> bool {
        self.format == Keyframes32f
            || self.format == K32fC32f && self.knots.is_empty() && !self.is_empty()
    }

    /// The time of a control. Constants and keyframes have none, which counts as 0.
    pub fn knot(&self, index: usize) -> f32 {
        self.knots.get(index).map_or(0.0, |knot| knot * self.step)
    }

    pub fn control(&self, index: usize) -> &[f32] {
        &self.controls[index * self.dimension..][..self.dimension]
    }

    /// The first knot after `time`, or the last one.
    pub fn find_knot(&self, time: f32) -> usize {
        let time = time * self.rate;
        let next = self.knots.partition_point(|&knot| knot <= time);
        next.min(self.knots.len().saturating_sub(1))
    }

    /// Where to find a knot or control that may be past an end, and how much later it is. In a loop the last one stands
    /// for the first of the next round.
    fn wrap(&self, index: isize, at: &Moment) -> (usize, f32) {
        let last = self.len() as isize - 1;
        let round = if index < 0 && at.loops_before || index >= last && at.loops_after {
            index.div_euclid(last)
        } else {
            0
        };
        let index = (index - round * last).clamp(0, last);
        (index as usize, round as f32 * at.duration)
    }

    /// Fills `out`, which has room for `dimension` numbers.
    pub fn sample(&self, at: &Moment, out: &mut [f32]) {
        assert_eq!(out.len(), self.dimension);
        if self.is_identity() {
            return identity(out);
        }
        if self.is_keyframed() {
            return out.copy_from_slice(self.control(at.frame.min(self.len() - 1)));
        }
        if self.len() == 1 {
            return out.copy_from_slice(self.control(0));
        }

        let (degree, next) = (self.degree as isize, self.find_knot(at.time) as isize);
        let mut knots = [0.0; 2 * MAX_DEGREE];
        let knots = &mut knots[..2 * self.degree];
        for (knot, index) in knots.iter_mut().zip(next - degree..) {
            let (index, later) = self.wrap(index, at);
            *knot = self.knot(index) + later;
        }
        let count = self.len() as isize - isize::from(at.loops_after);
        let ends = next + degree > count;
        // Like the original, keeps the last two knots apart.
        let last = (count - 1 - (next - degree)) as usize;
        if ends && last < knots.len() && count > 1 && knots[last] == self.knot(count as usize - 2) {
            let (old, new) = (knots[last], knots[last] + 1e-5);
            let same = knots[last..].iter_mut().filter(|knot| **knot == old);
            same.for_each(|knot| *knot = new);
        }

        let wrapped = (next - degree..=next).map(|index| self.control(self.wrap(index, at).0));
        let mut controls: Vec<f32> = wrapped.flatten().copied().collect();
        // Within the curve the controls are close to one another already.
        if self.dimension == 4 && (next < degree || ends) {
            bspline::align_quaternions(controls.as_chunks_mut().0);
        }
        let normalize = self.dimension == 4;
        bspline::sample(self.degree, knots, &controls, normalize, at.time, out);
    }
}

/// The value that changes nothing: no movement, no turn, or the size as it is.
pub fn identity(out: &mut [f32]) {
    out.fill(0.0);
    match out.len() {
        4 => out[3] = 1.0,
        9 => out.iter_mut().step_by(4).for_each(|value| *value = 1.0),
        _ => {}
    }
}

/// Three parts of each quaternion are stored. The bits above them give the sign and the place of the largest one,
/// which follows from the others.
fn quaternions(data: &Object, stored: &[f32], format: Format) -> Result<Vec<f32>, FileError> {
    let flag = if format == D4K16uC15u { 32768.0 } else { 128.0 };
    let entries = data.integer("ScaleOffsetTableEntries")?;
    let ranges: [_; 4] = array::from_fn(|i| {
        let entry = (entries >> (i * 4)) as usize & 15;
        let unit = if entry < 8 { SQRT_2 } else { -SQRT_2 } / 16.0;
        let [scale, offset] = QUATERNION_RANGES[entry % 8].map(|value| value * unit);
        (scale * (1.0 / (flag - 1.0)), offset)
    });
    let mut controls = Vec::with_capacity(stored.len() / 3 * 4);
    for stored in stored.as_chunks::<3>().0 {
        let flags = stored.map(|number| number >= flag);
        let largest = usize::from(flags[1]) * 2 + usize::from(flags[2]);
        let (mut control, mut sum) = ([0.0; 4], 0.0);
        for (i, &number) in stored.iter().enumerate() {
            let place = (largest + 1 + i) % 4;
            let (scale, offset) = ranges[place];
            let number = if flags[i] { number - flag } else { number };
            control[place] = number * scale + offset;
            sum += control[place] * control[place];
        }
        let left = f32::max(1.0 - sum, 0.0).sqrt();
        control[largest] = if flags[0] { -left } else { left };
        controls.extend(control);
    }
    Ok(controls)
}

/// What the stored numbers are multiplied with, and what is then added.
fn scales(
    data: &Object,
    format: Format,
    dimension: usize,
) -> Result<(Vec<f32>, Vec<f32>), FileError> {
    if matches!(format, K16uC16u | K8uC8u) {
        let mut scales = numbers(data, "ControlScaleOffsets", Kind::F32)?;
        if scales.len() != dimension * 2 {
            return damaged(format!("a curve without scales for {dimension} numbers"));
        }
        let offsets = scales.split_off(dimension);
        return Ok((scales, offsets));
    }
    Ok(match format {
        D9I1K16uC16u | D9I1K8uC8u => (
            data.floats::<1>("ControlScale")?.to_vec(),
            data.floats::<1>("ControlOffset")?.to_vec(),
        ),
        _ => (
            data.floats::<3>("ControlScales")?.to_vec(),
            data.floats::<3>("ControlOffsets")?.to_vec(),
        ),
    })
}

fn numbers(data: &Object, name: &str, kind: Kind) -> Result<Vec<f32>, FileError> {
    let list = data.list(name)?;
    let Some(field) = list.structure().fields.first() else {
        return Ok(Vec::new());
    };
    if field.kind != kind {
        return damaged(format!("{name} has {:?}, not {kind:?}", field.kind));
    }
    let entries = list.bytes()?.chunks_exact(list.structure().size);
    Ok(entries.filter_map(|entry| kind.float(entry)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(degree: usize, dimension: usize, knots: &[f32], controls: &[f32]) -> Curve {
        Curve {
            format: K32fC32f,
            degree,
            dimension,
            knots: knots.to_vec(),
            rate: 1.0,
            step: 1.0,
            controls: controls.to_vec(),
        }
    }

    fn value(curve: &Curve, at: Moment) -> f32 {
        let mut out = [0.0];
        curve.sample(&at, &mut out);
        out[0]
    }

    #[test]
    fn goes_through_the_controls() {
        let curve = curve(1, 1, &[0.0, 1.0, 3.0], &[2.0, 4.0, 0.0]);
        for (time, expected) in [(0.0, 2.0), (0.5, 3.0), (1.0, 4.0), (2.0, 2.0), (3.0, 0.0)] {
            assert_eq!(value(&curve, Moment::new(time, 3.0, 1.0)), expected);
        }
    }

    #[test]
    fn meets_itself_in_a_loop() {
        let curve = curve(2, 1, &[0.0, 1.0, 2.0, 3.0], &[1.0, 5.0, -2.0, 1.0]);
        let [start, end] = [0.0, 3.0].map(|time| {
            let mut at = Moment::new(time, 3.0, 1.0);
            (at.loops_before, at.loops_after) = (true, true);
            value(&curve, at)
        });
        assert!((start - end).abs() < 1e-6, "{start} and {end}");
    }

    #[test]
    fn stays_finite_where_knots_are_the_same() {
        let curve = curve(3, 1, &[0.0, 0.0, 0.0, 1.0, 1.0], &[1.0; 5]);
        for time in [0.0, 0.5, 1.0] {
            assert!((value(&curve, Moment::new(time, 1.0, 1.0)) - 1.0).abs() < 1e-5);
        }
    }
}
