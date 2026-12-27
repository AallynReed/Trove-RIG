//! Curves: how a position, an orientation, a scale or some other numbers change during an animation.

pub mod bspline;
pub mod fit;
mod pack;

use crate::build::{Builder, Made, POINTER, after};
use crate::error::{FileError, damaged};
use crate::file::Place;
use crate::tree::{Kind, Object};
use crate::types::Types;
use bspline::MAX_DEGREE;
use pack::Packing;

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
    packing: Packing,
}

/// What the types of the formats are called after `CurveData`.
pub const TYPE_NAMES: [&str; 19] = [
    "DaKeyframes32f",
    "DaK32fC32f",
    "DaIdentity",
    "DaConstant32f",
    "D3Constant32f",
    "D4Constant32f",
    "DaK16uC16u",
    "DaK8uC8u",
    "D4nK16uC15u",
    "D4nK8uC7u",
    "D3K16uC16u",
    "D3K8uC8u",
    "D9I1K16uC16u",
    "D9I3K16uC16u",
    "D9I1K8uC8u",
    "D9I3K8uC8u",
    "D3I1K32fC32f",
    "D3I1K16uC16u",
    "D3I1K8uC8u",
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
            packing: Packing::default(),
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

    /// Packs a curve into `format`, which can lose precision. `controls` has `dimension` numbers for each knot, or for
    /// each keyframe. Constants and keyframes need no `knots`, and an identity needs neither.
    pub fn new(
        format: Format,
        degree: usize,
        dimension: usize,
        knots: &[f32],
        controls: &[f32],
    ) -> Result<Self, FileError> {
        let own = format.dimension().unwrap_or(dimension);
        if degree > MAX_DEGREE || dimension == 0 || own != dimension {
            return damaged(format!(
                "a {format:?} curve of degree {degree} for {dimension} numbers"
            ));
        }
        let timed = !matches!(
            format,
            Identity | Keyframes32f | Constant32f | D3Constant32f | D4Constant32f
        );
        let count = controls.len() / dimension;
        let right = match format {
            Identity => controls.is_empty(),
            _ => count > 0 && (!timed || count == knots.len()),
        };
        if !right || knots.first().is_some_and(|&knot| knot < 0.0) {
            return damaged(format!(
                "a {format:?} curve from {} knots and {count} controls",
                knots.len()
            ));
        }
        let mut curve = Self {
            format,
            degree,
            dimension,
            knots: Vec::new(),
            rate: 1.0,
            step: 1.0,
            controls: controls.to_vec(),
            packing: Packing::default(),
        };
        curve.check()?;
        if timed {
            curve.knots = knots.to_vec();
            curve.check()?;
            curve.pack_knots();
        }
        curve.packing = Packing::pack(format, dimension, controls);
        if !curve.packing.stored.is_empty() {
            curve.controls = curve.packing.unpack(format, dimension);
        }
        curve.check()?;
        Ok(curve)
    }

    fn pack_knots(&mut self) {
        if self.format.stored() == Kind::F32 {
            return;
        }
        let last = self.knots[self.knots.len() - 1];
        self.rate = pack::rate(self.format, last);
        self.step = 1.0 / self.rate;
        for knot in &mut self.knots {
            // Without any time in it, everything is at the start.
            *knot = match last {
                0.0 => 0.0,
                _ => (*knot * self.rate + 0.5).trunc(),
            };
        }
    }

    /// The same curve in another format, as good as that allows.
    pub fn to_format(&self, format: Format) -> Result<Self, FileError> {
        let knots: Vec<_> = (0..self.len()).map(|index| self.knot(index)).collect();
        let knots = if self.is_keyframed() { &[] } else { &knots[..] };
        Self::new(format, self.degree, self.dimension, knots, &self.controls)
    }

    /// Part `i` of each control becomes `part[from[i]] * scales[i] + offsets[i]`. Returns `false` and leaves the curve
    /// alone where its format has no way to say that; another format may have.
    pub fn remap(&mut self, from: &[usize], scales: &[f32], offsets: &[f32]) -> bool {
        let size = self.dimension;
        assert_eq!([from.len(), scales.len(), offsets.len()], [size; 3]);
        assert!(from.iter().all(|&from| from < size));
        if self.is_identity() {
            return true;
        }
        if self.packing.stored.is_empty() {
            for control in self.controls.chunks_exact_mut(size) {
                let old = control.to_vec();
                for (i, part) in control.iter_mut().enumerate() {
                    *part = old[from[i]] * scales[i] + offsets[i];
                }
            }
            return true;
        }
        let done = self.packing.remap(self.format, from, scales, offsets);
        if done {
            self.controls = self.packing.unpack(self.format, size);
        }
        done
    }

    /// Changes all controls, and packs them the same way as before.
    pub fn map<const N: usize>(
        &mut self,
        change: impl Fn(&[f32; N]) -> [f32; N],
    ) -> Result<(), FileError> {
        assert_eq!(self.dimension, N);
        for control in self.controls.as_chunks_mut().0 {
            *control = change(control);
        }
        if !self.packing.stored.is_empty() || self.format.stored() != Kind::F32 {
            *self = self.to_format(self.format)?;
        }
        Ok(())
    }

    /// Writes the curve, for a `Curve2` to refer to.
    pub fn write(&self, out: &mut Builder, types: &Types) -> Result<Made, FileError> {
        let name = format!("CurveData{}", TYPE_NAMES[self.format as usize]);
        let Some(of) = types.named(&name) else {
            return damaged(format!("no type {name}"));
        };
        let mut data = vec![self.format as u8, self.degree as u8];
        let trunc = (self.rate.to_bits() >> 16) as u16;
        let second = match self.format {
            Keyframes32f | Identity => self.dimension as u16,
            D4K16uC15u | D4K8uC7u => self.packing.ranges,
            K32fC32f | Constant32f | D3Constant32f | D4Constant32f | D3I1K32fC32f => 0,
            _ => trunc,
        };
        data.extend(second.to_le_bytes());
        let mut lists = Vec::new();
        let mut list = |data: &mut Vec<u8>, kind: Kind, parts: [&[f32]; 2]| {
            let numbers = parts.into_iter().flatten().copied();
            let bytes: Vec<u8> = match kind {
                Kind::U8 => numbers.map(|number| number as u8).collect(),
                Kind::U16 => numbers.flat_map(|n| (n as u16).to_le_bytes()).collect(),
                _ => numbers.flat_map(f32::to_le_bytes).collect(),
            };
            data.extend(((parts[0].len() + parts[1].len()) as u32).to_le_bytes());
            lists.push((data.len(), bytes));
            data.extend([0; POINTER]);
        };
        let floats = |data: &mut Vec<u8>, numbers: &[f32]| {
            data.extend(numbers.iter().flat_map(|number| number.to_le_bytes()));
        };
        let Packing {
            stored,
            scales,
            offsets,
            ..
        } = &self.packing;
        match self.format {
            Identity => {}
            D3Constant32f | D4Constant32f => floats(&mut data, &self.controls),
            Keyframes32f | Constant32f => list(&mut data, Kind::F32, [&self.controls, &[]]),
            K32fC32f => {
                list(&mut data, Kind::F32, [&self.knots, &[]]);
                list(&mut data, Kind::F32, [&self.controls, &[]]);
            }
            _ => {
                match self.format {
                    K16uC16u | K8uC8u => list(&mut data, Kind::F32, [scales, offsets]),
                    D4K16uC15u | D4K8uC7u => floats(&mut data, &[self.rate]),
                    _ => {
                        floats(&mut data, scales);
                        floats(&mut data, offsets);
                    }
                }
                list(&mut data, self.format.stored(), [&self.knots, stored]);
            }
        }
        // An identity ends in the middle of a word.
        let size = types.size(of, POINTER);
        assert_eq!(size, data.len(), "{name}");
        let at: Place = out.room(size);
        out.put(at, &data);
        for (offset, bytes) in lists {
            if !bytes.is_empty() {
                let to = out.room(bytes.len());
                out.put(to, &bytes);
                out.point(after(at, offset), to);
            }
        }
        Ok(Made { of, at })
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
        if format == K32fC32f {
            self.controls = stored;
            return Ok(());
        }
        self.packing.stored = stored;
        let (dimension, packing) = (self.dimension, &mut self.packing);
        match format {
            D4K16uC15u | D4K8uC7u => {
                packing.ranges = data.integer("ScaleOffsetTableEntries")? as u16;
            }
            K16uC16u | K8uC8u => {
                packing.scales = numbers(data, "ControlScaleOffsets", Kind::F32)?;
                if packing.scales.len() != dimension * 2 {
                    return damaged(format!("a curve without scales for {dimension} numbers"));
                }
                packing.offsets = packing.scales.split_off(dimension);
            }
            D9I1K16uC16u | D9I1K8uC8u => {
                packing.scales = data.floats::<1>("ControlScale")?.to_vec();
                packing.offsets = data.floats::<1>("ControlOffset")?.to_vec();
            }
            _ => {
                packing.scales = data.floats::<3>("ControlScales")?.to_vec();
                packing.offsets = data.floats::<3>("ControlOffsets")?.to_vec();
            }
        }
        self.controls = packing.unpack(format, dimension);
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

    fn times(&self) -> Vec<f32> {
        (0..self.knots.len())
            .map(|index| self.knot(index))
            .collect()
    }

    /// How many bytes the original needs for this curve on a 64-bit machine.
    pub fn memory(&self) -> usize {
        let (knots, all) = (self.knots.len(), self.controls.len());
        let number = self.format.stored().number_size().unwrap_or(4);
        let arrays = match self.format {
            Identity => vec![4],
            Keyframes32f | Constant32f => vec![16, all * 4],
            D3Constant32f => vec![16],
            D4Constant32f => vec![20],
            K32fC32f => vec![28, knots * 4, all * 4],
            K16uC16u | K8uC8u => vec![28, self.dimension * 8, (knots + all) * number],
            D4K16uC15u | D4K8uC7u => vec![20, knots * 4 * number],
            D9I1K16uC16u | D9I1K8uC8u => vec![24, knots * 2 * number],
            D3K16uC16u | D3K8uC8u | D9I3K16uC16u | D9I3K8uC8u => vec![40, knots * 4 * number],
            D3I1K32fC32f | D3I1K16uC16u | D3I1K8uC8u => vec![40, knots * 2 * number],
        };
        let end = |end: usize, size: usize| end.next_multiple_of(4) + size;
        arrays.into_iter().fold(16, end).next_multiple_of(4)
    }

    /// Fills `out`, which has room for `dimension` numbers.
    pub fn sample(&self, at: &Moment, out: &mut [f32]) {
        self.sample_near(self.find_knot(at.time), at, self.dimension == 4, out);
    }

    /// The same if `next` is known to be the first knot after the time.
    fn sample_near(&self, next: usize, at: &Moment, normalize: bool, out: &mut [f32]) {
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

        let (degree, next) = (self.degree as isize, next as isize);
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
        if normalize && self.dimension == 4 && (next < degree || ends) {
            bspline::align_quaternions(controls.as_chunks_mut().0);
        }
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
            packing: Packing::default(),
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

    #[test]
    fn refuses_what_a_format_cannot_hold() {
        let knots = [0.0, 1.0];
        assert!(Curve::new(D4K8uC7u, 2, 3, &knots, &[0.0; 6]).is_err());
        assert!(Curve::new(K8uC8u, 2, 3, &knots, &[0.0; 5]).is_err());
        assert!(Curve::new(K8uC8u, 2, 3, &[1.0, 0.0], &[0.0; 6]).is_err());
        assert!(Curve::new(K8uC8u, 2, 3, &knots, &[f32::NAN; 6]).is_err());
        let mut curve = Curve::new(D9I1K8uC8u, 2, 9, &knots, &[1.0; 18]).unwrap();
        let from: Vec<_> = (0..9).collect();
        let before = curve.clone();
        assert!(!curve.remap(
            &from,
            &[1.0, 1.0, 1.0, 1.0, 2.0, 1.0, 1.0, 1.0, 1.0],
            &[0.0; 9]
        ));
        assert_eq!(curve, before);
    }

    #[test]
    fn packs_close_to_the_original() {
        let knots: Vec<f32> = (0..50).map(|i| i as f32 * 0.1).collect();
        let controls: Vec<f32> = (0..200).map(|i| (i as f32 * 0.37).sin()).collect();
        let curve = Curve::new(K16uC16u, 2, 4, &knots, &controls).unwrap();
        assert!((0..50).all(|i| (curve.knot(i) - knots[i]).abs() < 1e-3));
        let unpacked = (0..50).flat_map(|i| curve.control(i).to_vec());
        assert!(unpacked.zip(controls).all(|(a, b)| (a - b).abs() < 1e-4));
    }
}
