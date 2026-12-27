//! Curves as keys: values at times, with straight lines between them.

use trove_rig::animation::{Animation, Track};
use trove_rig::curve::Format;
use trove_rig::quaternion;
use trove_rig::transform::{ORIENTATION, POSITION, SCALE_SHEAR};
use trove_rig::{Curve, FileError, Moment, Transform};

/// How far a curve may get from where it was when keys take its place.
const TOLERANCES: [f32; 3] = [1e-3, 1e-4, 1e-4];
/// More frames than this are not turned into keys.
const MOST_FRAMES: usize = 200_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Channel {
    Position,
    Rotation,
    Scale,
}

impl Channel {
    pub const ALL: [Self; 3] = [Self::Position, Self::Rotation, Self::Scale];

    pub fn name(self) -> &'static str {
        match self {
            Self::Position => "Position",
            Self::Rotation => "Rotation",
            Self::Scale => "Scale",
        }
    }

    pub fn size(self) -> usize {
        match self {
            Self::Position => 3,
            Self::Rotation => 4,
            Self::Scale => 9,
        }
    }

    fn part(self) -> u32 {
        match self {
            Self::Position => POSITION,
            Self::Rotation => ORIENTATION,
            Self::Scale => SCALE_SHEAR,
        }
    }

    pub fn of(self, transform: &Transform) -> Vec<f32> {
        match self {
            Self::Position => transform.position.to_vec(),
            Self::Rotation => transform.orientation.to_vec(),
            Self::Scale => transform.scale_shear.to_vec(),
        }
    }

    pub fn curve(self, track: &Track) -> &Curve {
        track.curves()[self as usize]
    }

    pub fn curve_mut(self, track: &mut Track) -> &mut Curve {
        match self {
            Self::Position => &mut track.position,
            Self::Rotation => &mut track.orientation,
            Self::Scale => &mut track.scale_shear,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keys {
    pub times: Vec<f32>,
    pub values: Vec<Vec<f32>>,
}

/// The time between two frames.
pub fn step(animation: &Animation) -> f32 {
    if animation.time_step > 0.0 {
        animation.time_step
    } else {
        1.0 / 30.0
    }
}

/// Where a curve has its knots. A constant has one at the start, an identity none.
pub fn times(curve: &Curve, animation: &Animation) -> Vec<f32> {
    if curve.is_identity() {
        Vec::new()
    } else if curve.is_keyframed() {
        let step = step(animation);
        (0..curve.len()).map(|i| i as f32 * step).collect()
    } else if curve.is_constant() {
        vec![0.0]
    } else {
        (0..curve.len()).map(|i| curve.knot(i)).collect()
    }
}

impl Keys {
    /// Exact for straight lines. Other curves become as many keys as it takes to stay close.
    pub fn of(curve: &Curve, channel: Channel, animation: &Animation) -> Self {
        let straight = curve.is_constant() || curve.is_keyframed() || curve.degree() == 1;
        if curve.is_identity() {
            return Self::default();
        }
        if straight {
            let times = times(curve, animation);
            let values = (0..times.len()).map(|i| curve.control(i).to_vec());
            return Self {
                values: values.collect(),
                times,
            };
        }
        let step = step(animation);
        let frames = ((animation.duration / step).round() as usize).clamp(1, MOST_FRAMES);
        let mut keys = Self::default();
        for frame in 0..=frames {
            let time = (frame as f32 * step).min(animation.duration);
            let mut value = vec![0.0; channel.size()];
            curve.sample(&Moment::new(time, animation.duration, step), &mut value);
            keys.times.push(time);
            keys.values.push(value);
        }
        keys.straighten(channel);
        keys.thin_out(TOLERANCES[channel as usize]);
        keys
    }

    /// Makes orientations take the short way from one to the next.
    fn straighten(&mut self, channel: Channel) {
        if channel != Channel::Rotation {
            return;
        }
        let whole = |value: &Vec<f32>| [0, 1, 2, 3].map(|i| value[i]);
        let mut all: Vec<_> = self.values.iter().map(whole).collect();
        for value in &mut all {
            let length = quaternion::dot(value, value).sqrt();
            if length > 0.0 {
                *value = value.map(|v| v / length);
            }
        }
        quaternion::make_continuous(&mut all);
        self.values = all.iter().map(|value| value.to_vec()).collect();
    }

    /// Leaves out keys that lie on the line between others.
    pub fn thin_out(&mut self, tolerance: f32) {
        let count = self.times.len();
        if count < 3 {
            return;
        }
        let mut keep = vec![false; count];
        (keep[0], keep[count - 1]) = (true, true);
        let mut parts = vec![(0, count - 1)];
        while let Some((first, last)) = parts.pop() {
            let mut worst = (tolerance, None);
            for i in first + 1..last {
                let line = self.between(first, last, self.times[i]);
                let far = line.iter().zip(&self.values[i]);
                let far = far.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
                if far > worst.0 {
                    worst = (far, Some(i));
                }
            }
            if let Some(i) = worst.1 {
                keep[i] = true;
                parts.extend([(first, i), (i, last)]);
            }
        }
        let mut kept = keep.iter();
        self.times.retain(|_| *kept.next().unwrap());
        let mut kept = keep.iter();
        self.values.retain(|_| *kept.next().unwrap());
        if self.values.windows(2).all(|pair| pair[0] == pair[1]) {
            self.times.truncate(1);
            self.values.truncate(1);
        }
    }

    fn between(&self, first: usize, last: usize, time: f32) -> Vec<f32> {
        let whole = self.times[last] - self.times[first];
        let t = if whole > 0.0 {
            (time - self.times[first]) / whole
        } else {
            0.0
        };
        let pairs = self.values[first].iter().zip(&self.values[last]);
        pairs.map(|(a, b)| a + (b - a) * t).collect()
    }

    pub fn at(&self, time: f32, close: f32) -> Option<usize> {
        self.times.iter().position(|own| (own - time).abs() < close)
    }

    /// Replaces a key that is `close`, or adds one.
    pub fn set(&mut self, time: f32, value: Vec<f32>, close: f32) {
        if let Some(i) = self.at(time, close) {
            self.values[i] = value;
            return;
        }
        let place = self.times.partition_point(|own| *own < time);
        self.times.insert(place, time.max(0.0));
        self.values.insert(place, value);
    }

    pub fn remove(&mut self, index: usize) {
        self.times.remove(index);
        self.values.remove(index);
    }

    /// Moves keys, all by the same time. Those that others land on disappear.
    pub fn shift(&mut self, chosen: &[usize], by: f32, last: f32, close: f32) {
        let moved: Vec<_> = chosen
            .iter()
            .filter(|&&i| i < self.times.len())
            .map(|&i| {
                (
                    (self.times[i] + by).clamp(0.0, last),
                    self.values[i].clone(),
                )
            })
            .collect();
        let count = self.times.len();
        for i in (0..count).rev().filter(|i| chosen.contains(i)) {
            self.remove(i);
        }
        for (time, value) in moved {
            self.set(time, value, close);
        }
    }

    pub fn curve(&self, channel: Channel) -> Result<Curve, FileError> {
        let size = channel.size();
        let mut keys = self.clone();
        keys.straighten(channel);
        let controls = keys.values.concat();
        match self.times.len() {
            0 => Curve::new(Format::Identity, 0, size, &[], &[]),
            1 => {
                let format = match channel {
                    Channel::Position => Format::D3Constant32f,
                    Channel::Rotation => Format::D4Constant32f,
                    Channel::Scale => Format::Constant32f,
                };
                Curve::new(format, 0, size, &[], &controls)
            }
            _ => Curve::new(Format::K32fC32f, 1, size, &self.times, &controls),
        }
    }
}

/// A track that keeps a bone where it rests.
pub fn still(name: &str, rest: &Transform) -> Result<Track, FileError> {
    let curve = |channel: Channel| {
        let mut keys = Keys::default();
        if rest.has(channel.part()) {
            keys.set(0.0, channel.of(rest), 0.0);
        }
        keys.curve(channel)
    };
    Ok(Track {
        name: name.to_string(),
        flags: 0,
        position: curve(Channel::Position)?,
        orientation: curve(Channel::Rotation)?,
        scale_shear: curve(Channel::Scale)?,
    })
}

/// Turns around X, then Y, then Z, in degrees.
pub fn to_angles(q: &[f32; 4]) -> [f32; 3] {
    let length = quaternion::dot(q, q).sqrt().max(f32::MIN_POSITIVE);
    let [x, y, z, w] = q.map(|v| v / length);
    let sin = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0);
    let angles = if sin.abs() > 0.999_999 {
        [2.0 * x.atan2(w), sin.asin(), 0.0]
    } else {
        [
            (2.0 * (w * x + y * z)).atan2(1.0 - 2.0 * (x * x + y * y)),
            sin.asin(),
            (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (y * y + z * z)),
        ]
    };
    angles.map(f32::to_degrees)
}

pub fn from_angles(angles: &[f32; 3]) -> [f32; 4] {
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let [x, y, z] = [0, 1, 2].map(|i| quaternion::around(&axes[i], angles[i].to_radians()));
    quaternion::multiply(&z, &quaternion::multiply(&y, &x))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn animation() -> Animation {
        Animation {
            duration: 2.0,
            time_step: 1.0 / 30.0,
            ..Animation::default()
        }
    }

    #[test]
    fn angles_go_both_ways() {
        for angles in [[10.0, 20.0, 30.0], [-170.0, 80.0, 5.0], [0.0, -45.0, 179.0]] {
            let back = to_angles(&from_angles(&angles));
            for (a, b) in angles.iter().zip(back) {
                assert!((a - b).abs() < 0.01, "{angles:?} {back:?}");
            }
        }
        for angle in [90.0, -90.0] {
            let q = from_angles(&[25.0, angle, 40.0]);
            let again = from_angles(&to_angles(&q));
            assert!(
                quaternion::dot(&q, &again).abs() > 0.9999,
                "{q:?} {again:?}"
            );
        }
    }

    #[test]
    fn keys_make_the_curve_they_came_from() {
        let animation = animation();
        let mut keys = Keys::default();
        keys.set(1.0, vec![1.0, 2.0, 3.0], 0.01);
        keys.set(0.0, vec![0.0; 3], 0.01);
        keys.set(2.0, vec![4.0; 3], 0.01);
        keys.set(1.001, vec![2.0; 3], 0.01);
        assert_eq!(keys.times, [0.0, 1.0, 2.0]);
        let curve = keys.curve(Channel::Position).unwrap();
        assert_eq!(Keys::of(&curve, Channel::Position, &animation), keys);
        let mut value = [0.0; 3];
        curve.sample(&Moment::new(0.5, 2.0, 1.0 / 30.0), &mut value);
        assert_eq!(value, [1.0; 3]);

        keys.shift(&[1], 0.5, 2.0, 0.01);
        assert_eq!(keys.times, [0.0, 1.5, 2.0]);
        keys.shift(&[1], 9.0, 2.0, 0.01);
        assert_eq!(keys.times, [0.0, 2.0]);
        assert_eq!(keys.values[1], [2.0; 3]);
    }

    #[test]
    fn smooth_curves_stay_close() {
        let animation = animation();
        let knots: Vec<f32> = (0..=8).map(|i| i as f32 * 0.25).collect();
        let controls: Vec<f32> = (0..27).map(|i| (i as f32).sin() * 5.0).collect();
        let curve = Curve::new(Format::K32fC32f, 2, 3, &knots, &controls).unwrap();
        let keys = Keys::of(&curve, Channel::Position, &animation);
        assert!(keys.times.len() <= 61);
        let lines = keys.curve(Channel::Position).unwrap();
        for frame in 0..=60 {
            let at = Moment::new(frame as f32 / 30.0, 2.0, 1.0 / 30.0);
            let (mut a, mut b) = ([0.0; 3], [0.0; 3]);
            curve.sample(&at, &mut a);
            lines.sample(&at, &mut b);
            let far = a
                .iter()
                .zip(b)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(far < 0.002, "{far} at {frame}");
        }
    }
}
