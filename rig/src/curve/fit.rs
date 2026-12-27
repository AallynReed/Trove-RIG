//! Finds short curves that stay close to samples taken at even steps.

use super::bspline::{MAX_DEGREE, align_quaternions, weights};
use super::{Curve, Format, Moment, identity};
use crate::error::{FileError, damaged};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fitting {
    pub degree: usize,
    /// How far a sample can be from the curve. For quaternions see [`turn_tolerance`].
    pub tolerance: f32,
    /// The samples are orientations.
    pub quaternions: bool,
    /// Lets the curve jump where two samples are further apart than this.
    pub jumps: Option<f32>,
    /// Lets the curve have a corner where the direction changes by more than this.
    pub corners: Option<f32>,
    /// More freedom right after the start.
    pub free_start: bool,
    /// The curve has to go through the first and the last sample.
    pub keep_ends: bool,
    /// Takes out knots again that turn out not to be needed.
    pub fewer_knots: bool,
    /// The same if the tolerance can't be reached, as long as it doesn't get worse.
    pub fewer_knots_anyway: bool,
}

/// What a curve can become.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice<'a> {
    /// The smallest one that is close enough is taken. Without any it is `K32fC32f`.
    pub formats: &'a [Format],
    /// For samples that never change.
    pub constant: Format,
    /// Uses a constant or the identity for samples that are all closer to it than the tolerance.
    pub reduce: bool,
    /// If the tolerance can't be reached, a smaller curve can be a little worse.
    pub allow_worse: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fitted {
    pub curve: Curve,
    /// Whether the curve is within the tolerance.
    pub close: bool,
}

/// For positions, orientations, and scales and shears.
pub const POSITION_FORMATS: [Format; 5] = [
    Format::D3I1K8uC8u,
    Format::D3I1K16uC16u,
    Format::D3K8uC8u,
    Format::D3K16uC16u,
    Format::D3I1K32fC32f,
];
pub const ORIENTATION_FORMATS: [Format; 2] = [Format::D4K8uC7u, Format::D4K16uC15u];
pub const SCALE_SHEAR_FORMATS: [Format; 6] = [
    Format::D9I1K8uC8u,
    Format::D9I3K8uC8u,
    Format::K8uC8u,
    Format::K16uC16u,
    Format::D9I1K16uC16u,
    Format::D9I3K16uC16u,
];

/// The tolerance for orientations that can be off by this angle.
pub fn turn_tolerance(degrees: f32) -> f32 {
    if !(0.0..=TOO_FAR).contains(&degrees) {
        return 0.0;
    }
    1.0 - (degrees * 0.5 * std::f32::consts::PI * (1.0 / 180.0)).cos()
}

const TOO_FAR: f32 = 1.914_088_1e38;

/// Samples and what to do with them.
struct Job<'a> {
    samples: &'a [f32],
    dimension: usize,
    count: usize,
    settings: &'a Fitting,
}

impl Job<'_> {
    fn sample(&self, index: usize) -> &[f32] {
        &self.samples[index * self.dimension..][..self.dimension]
    }

    fn even_knots(&self, count: usize) -> Vec<f32> {
        let step = (self.count - 1) as f32 / (count - 1) as f32;
        (0..count).map(|i| i as f32 * step).collect()
    }

    /// Knots to begin with. Times are counted in samples.
    fn first_knots(&self) -> Vec<f32> {
        let settings = self.settings;
        let mut knots = self.even_knots(2);
        if settings.free_start {
            for i in (1..settings.degree).rev() {
                knots[0] = i as f32 * 0.125;
                knots.insert(0, 0.0);
            }
        }
        for i in 1..self.count - 1 {
            let mut extra = 0;
            if settings
                .corners
                .is_some_and(|most| most * most < self.bend(i))
            {
                extra = settings.degree;
            }
            if settings
                .jumps
                .is_some_and(|most| most * most < self.jump(i))
            {
                extra = settings.degree + 1;
            }
            let time = i as f32;
            let at = knots.partition_point(|&knot| knot <= time);
            knots.splice(at..at, std::iter::repeat_n(time, extra));
        }
        match (knots.len(), settings.degree) {
            (2, 0) => knots,
            (2, degree) => self.even_knots(degree + 1),
            _ => knots,
        }
    }

    fn likeness(&self, a: usize, b: usize) -> f32 {
        dot(self.sample(a), self.sample(b))
    }

    /// The larger squared step to the samples next to this one.
    fn jump(&self, i: usize) -> f32 {
        if self.settings.quaternions {
            let off = |other| 1.0 - self.likeness(other, i);
            let (before, after) = (off(i - 1), off(i + 1));
            return (before * before).max(after * after);
        }
        distance_squared(self.sample(i), self.sample(i - 1))
            .max(distance_squared(self.sample(i + 1), self.sample(i)))
    }

    fn bend(&self, i: usize) -> f32 {
        if self.settings.quaternions {
            let change = self.likeness(i + 1, i) - self.likeness(i - 1, i);
            return change * change;
        }
        let around = self.sample(i - 1).iter().zip(self.sample(i + 1));
        let all = self.sample(i).iter().zip(around);
        all.fold(0.0, |sum, (now, (before, after))| {
            let bend = now * 2.0 - (after + before);
            sum + bend * bend
        })
    }

    /// The controls for these knots that come closest to the samples.
    fn solve(&self, knots: &[f32]) -> Vec<f32> {
        let (degree, size) = (self.settings.degree, self.dimension);
        let width = degree + 1;
        let last = knots.last().copied().unwrap_or(0.0);
        let mut around: Vec<f32> = (1..=degree).rev().map(|i| -(i as f32)).collect();
        around.extend(knots);
        around.extend([last; MAX_DEGREE]);

        // How much each control counts for a sample, and the samples before each knot.
        let mut parts: Vec<[f32; 4]> = Vec::with_capacity(self.count);
        let mut starts = vec![0; knots.len() + 2 * width];
        for (k, &knot) in knots.iter().enumerate() {
            starts[k] = parts.len();
            while parts.len() < self.count && parts.len() as f32 <= knot {
                let near = &around[k..k + 2 * degree];
                parts.push(weights(degree, near, parts.len() as f32));
            }
        }
        starts[knots.len()..].fill(parts.len());
        // Controls before the first are the first.
        for k in 0..degree {
            for part in &mut parts[starts[k]..starts[k + 1]] {
                for i in 1..=degree - k {
                    part[i] += part[i - 1];
                }
            }
        }

        let mut bands = vec![0.0; knots.len() * width];
        let mut controls = vec![0.0; knots.len() * size];
        for (i, control) in controls.chunks_exact_mut(size).enumerate() {
            for j in 0..width {
                let band = &mut bands[i * width + j];
                for l in 0..width - j {
                    for part in &parts[starts[i + j + l]..starts[i + j + l + 1]] {
                        *band += part[degree - j - l] * part[degree - l];
                    }
                }
                let own = starts[i + j]..starts[i + j + 1];
                for (part, s) in parts[own.clone()].iter().zip(own) {
                    let part = part[degree - j];
                    for (control, sample) in control.iter_mut().zip(self.sample(s)) {
                        *control += part * sample;
                    }
                }
            }
        }
        factor(&mut bands, width);
        solve_bands(&bands, width, &mut controls, size);
        if self.settings.keep_ends {
            let end = controls.len() - size;
            controls[..size].copy_from_slice(self.sample(0));
            controls[end..].copy_from_slice(self.sample(self.count - 1));
        }
        controls
    }

    /// How far, squared, a curve is from a sample.
    fn error(&self, curve: &Curve, knot: usize, time: f32, duration: f32, index: usize) -> f32 {
        let at = Moment {
            time,
            duration,
            frame: 0,
            loops_before: false,
            loops_after: false,
        };
        let mut value = vec![0.0; self.dimension];
        curve.sample_near(knot, &at, self.settings.quaternions, &mut value);
        if self.settings.quaternions {
            let off = 1.0 - dot(self.sample(index), &value);
            return off * off;
        }
        distance_squared(self.sample(index), &value)
    }

    /// The largest squared error at a sample after the first.
    fn worst(&self, curve: &Curve, duration: f32) -> f32 {
        (1..self.count).fold(0.0, |worst, i| {
            let time = i as f32 * (duration / (self.count - 1) as f32);
            let error = self.error(curve, curve.find_knot(time), time, duration, i);
            if error > worst { error } else { worst }
        })
    }

    /// Adds a knot between two where the error is too large. `None` if there is no place for any. Also tells whether
    /// some errors have to stay.
    fn more_knots(&self, curve: &Curve) -> (Option<Vec<f32>>, bool) {
        let old = curve.times();
        let most = self.most_knots();
        let allowed = self.settings.tolerance * self.settings.tolerance;
        let (mut knots, mut added, mut stays) = (Vec::with_capacity(old.len() * 2), false, false);
        let (mut taken, mut worst, mut split) = (0, allowed, None);
        let middle = |split: usize| (old[split - 1] + old[split]) * 0.5;
        for s in 1..self.count {
            let time = s as f32;
            while taken < old.len() && old[taken] <= time {
                if let Some(split) = split.take() {
                    knots.push(middle(split));
                    (added, worst) = (true, allowed);
                }
                knots.push(old[taken]);
                taken += 1;
            }
            if taken == 0 || taken == old.len() {
                continue;
            }
            let error = self.error(curve, taken, time, (self.count - 1) as f32, s);
            if error > worst {
                let free = taken < 2 || old[taken - 1] == old[taken - 2];
                let least = if free { 6.0 } else { 3.0 };
                if old[taken] - old[taken - 1] >= least && old.len() - taken + knots.len() < most {
                    (worst, split) = (error, Some(taken));
                } else {
                    stays = true;
                }
            }
        }
        if let Some(split) = split {
            knots.push(middle(split));
            added = true;
        }
        knots.extend(&old[taken..]);
        (added.then_some(knots), stays)
    }

    fn most_knots(&self) -> usize {
        (self.settings.degree + 1) * self.count
    }

    fn curve(&self, format: Format, knots: &[f32], controls: &[f32]) -> Result<Curve, FileError> {
        Curve::new(
            format,
            self.settings.degree,
            self.dimension,
            knots,
            controls,
        )
    }

    /// Leaves out every knot that the tolerance allows, and gives the controls for those that are left.
    fn fewer_knots(&self, curve: Curve, tolerance: f32) -> Result<(Curve, Vec<f32>), FileError> {
        let mut knots = curve.times();
        let mut curve = curve;
        let mut i = 1 + usize::from(self.settings.free_start);
        while i + 1 < knots.len() && knots.len() >= 4 {
            let mut fewer = knots.clone();
            fewer.remove(i);
            let next = self.curve(curve.format, &fewer, &self.solve(&fewer))?;
            if self.worst(&next, self.count as f32 - 1.0) > tolerance * tolerance {
                i += 1;
            } else {
                (knots, curve) = (fewer, next);
            }
        }
        let controls = self.solve(&knots);
        Ok((curve, controls))
    }

    /// `None` in place of a size if the curve would be larger than `most` or gets too many knots.
    fn fit(
        &self,
        format: Format,
        step: f32,
        most: Option<usize>,
    ) -> Result<(Fitted, Option<usize>), FileError> {
        let settings = self.settings;
        let mut knots = self.first_knots();
        let (mut curve, mut controls, close) = loop {
            let controls = self.solve(&knots);
            let curve = self.curve(format, &knots, &controls)?;
            let large = most.is_some_and(|most| curve.memory() > most);
            if large || knots.len() >= self.most_knots() {
                break (curve, controls, None);
            }
            match self.more_knots(&curve) {
                (Some(more), _) => knots = more,
                (None, stays) => break (curve, controls, Some(!stays)),
            }
        };
        let mut size = close.filter(|&close| close).map(|_| curve.memory());
        let tolerance = match close {
            Some(true) if settings.fewer_knots => Some(settings.tolerance),
            Some(false) if settings.fewer_knots_anyway => {
                let worst = self.worst(&curve, self.count as f32 - 1.0);
                Some(worst.sqrt() + settings.tolerance)
            }
            _ => None,
        };
        if let Some(tolerance) = tolerance {
            let before = curve.len();
            (curve, controls) = self.fewer_knots(curve, tolerance)?;
            if curve.len() < before {
                size = Some(curve.memory());
            }
        }
        let times: Vec<_> = curve.times().iter().map(|time| time * step).collect();
        let fitted = Fitted {
            curve: self.curve(format, &times, &controls)?,
            close: close == Some(true),
        };
        Ok((fitted, size))
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).fold(0.0, |sum, (a, b)| sum + a * b)
}

fn distance_squared(a: &[f32], b: &[f32]) -> f32 {
    let differences = a.iter().zip(b).map(|(a, b)| a - b);
    differences.fold(0.0, |sum, off| sum + off * off)
}

/// Controls that nothing depends on have this or less on the diagonal.
const NOTHING: f32 = 1e-5;

/// Cholesky's way to take apart a symmetric matrix. Of each row only the diagonal and what is right of it is there.
/// Leaves 1 divided by the diagonal.
fn factor(bands: &mut [f32], width: usize) {
    for row in 0..bands.len() / width {
        for k in 1..width.min(row + 1) {
            let above = (row - k) * width + k;
            let by = bands[above];
            for i in 0..width - k {
                bands[row * width + i] -= by * bands[above + i];
            }
        }
        let row = &mut bands[row * width..][..width];
        if row[0] > NOTHING {
            row[0] = 1.0 / row[0].sqrt();
            for i in 1..width {
                row[i] *= row[0];
            }
        }
    }
}

fn solve_bands(bands: &[f32], width: usize, values: &mut [f32], size: usize) {
    let count = bands.len() / width;
    let row = |row: usize| &bands[row * width..][..width];
    let subtract = |values: &mut [f32], from: usize, by: f32, other: usize| {
        for i in 0..size {
            values[from * size + i] -= by * values[other * size + i];
        }
    };
    let scale = |values: &mut [f32], at: usize| {
        let values = &mut values[at * size..][..size];
        values.iter_mut().for_each(|value| *value *= row(at)[0]);
    };
    for i in 0..count {
        if row(i)[0] > NOTHING {
            for k in 1..width.min(i + 1) {
                subtract(values, i, row(i - k)[k], i - k);
            }
            scale(values, i);
        }
    }
    for i in (0..count).rev() {
        if row(i)[0] > NOTHING {
            for k in 1..width.min(count - i) {
                subtract(values, i, row(i)[k], i + k);
            }
            scale(values, i);
        } else if i + 1 < count {
            values.copy_within((i + 1) * size..(i + 2) * size, i * size);
        }
    }
}

/// How far samples are from the identity, and from the first of them.
fn spread(samples: &[f32], dimension: usize, quaternions: bool) -> [f32; 2] {
    let mut own = vec![0.0; dimension];
    identity(&mut own);
    [&own[..], samples.get(..dimension).unwrap_or(&own)].map(|from| {
        let far = |sample: &[f32]| match quaternions {
            true => (1.0 - dot(sample, from)).abs(),
            false => distance_squared(sample, from),
        };
        let most = samples.chunks_exact(dimension).map(far);
        let most = most.fold(0.0, |most, far| if far >= most { far } else { most });
        if quaternions { most } else { most.sqrt() }
    })
}

/// How many knots are enough for samples that hardly change: none if they are close to the identity, one if they are
/// close to the first of them.
pub fn knots_needed(
    samples: &[f32],
    dimension: usize,
    tolerance: f32,
    quaternions: bool,
) -> Option<usize> {
    let spread = spread(samples, dimension, quaternions);
    spread.iter().position(|&far| far < tolerance)
}

/// A curve in one format through samples that are `step` seconds apart. There have to be at least two.
pub fn fit(
    samples: &[f32],
    dimension: usize,
    step: f32,
    format: Format,
    settings: &Fitting,
) -> Result<Fitted, FileError> {
    let samples = &prepare(samples, dimension, settings)?;
    let count = samples.len() / dimension;
    if count < 2 {
        return damaged("a curve needs at least two samples");
    }
    let job = Job {
        samples,
        dimension,
        count,
        settings,
    };
    Ok(job.fit(format, step, None)?.0)
}

/// The smallest curve for samples that are `step` seconds apart.
pub fn compress(
    samples: &[f32],
    dimension: usize,
    step: f32,
    settings: &Fitting,
    choice: &Choice,
) -> Result<Fitted, FileError> {
    let samples = &prepare(samples, dimension, settings)?;
    let count = samples.len() / dimension;
    let first = &samples[..dimension.min(samples.len())];
    let still = |knots: usize| {
        let curve = match knots {
            0 => Curve::new(Format::Identity, 0, dimension, &[], &[])?,
            _ => Curve::new(choice.constant, 0, dimension, &[0.0], first)?,
        };
        Ok(Fitted { curve, close: true })
    };
    let needed = knots_needed(samples, dimension, settings.tolerance, settings.quaternions);
    if count < 2 {
        return still(if needed == Some(0) { 0 } else { count });
    }
    if choice.reduce {
        let same = samples
            .chunks_exact(dimension)
            .all(|sample| sample == first);
        if let Some(knots) = needed.or(same.then_some(1)) {
            return still(knots);
        }
    }

    let job = Job {
        samples,
        dimension,
        count,
        settings,
    };
    let duration = (count as i32 - 1) as f32 * step;
    let (mut best, _) = job.fit(Format::K32fC32f, step, None)?;
    let close = best.close;
    let (plain, worst) = (best.curve.memory(), job.worst(&best.curve, duration).sqrt());
    let mut smallest = plain;
    for &format in choice
        .formats
        .iter()
        .filter(|&&format| format != Format::K32fC32f)
    {
        let (fitted, size) = job.fit(format, step, Some(smallest))?;
        let size = match fitted.close {
            true => size.unwrap_or(usize::MAX),
            false if choice.allow_worse && !close => {
                let size = fitted.curve.memory();
                let allowed = worst * (2.0 - size as f32 / plain as f32);
                if job.worst(&fitted.curve, duration).sqrt() > allowed {
                    continue;
                }
                size
            }
            false => continue,
        };
        if size < smallest {
            (smallest, best) = (size, fitted);
        }
    }
    Ok(Fitted { close, ..best })
}

fn prepare(samples: &[f32], dimension: usize, settings: &Fitting) -> Result<Vec<f32>, FileError> {
    let negative = |value: f32| value.is_nan() || value < 0.0;
    let limits = [Some(settings.tolerance), settings.jumps, settings.corners];
    if dimension == 0
        || settings.degree > MAX_DEGREE
        || !samples.len().is_multiple_of(dimension)
        || limits.into_iter().flatten().any(negative)
    {
        return damaged(format!(
            "{} numbers can't become a curve like {settings:?}",
            samples.len()
        ));
    }
    let mut samples = samples.to_vec();
    if settings.quaternions && dimension == 4 {
        align_quaternions(samples.as_chunks_mut().0);
    }
    Ok(samples)
}
