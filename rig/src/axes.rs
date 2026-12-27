//! Other units and axes for everything in a file.

use crate::animation::{Animation, PeriodicLoop, SORTED, Track, TrackGroup};
use crate::curve::Curve;
use crate::error::{FileError, damaged};
use crate::matrix::{self, Matrix3};
use crate::quaternion::{self, Quaternion};
use crate::skeleton::Skeleton;
use crate::transform::{Similarity, Transform};
use crate::tree::Object;

/// What units a file is in, and which way is which.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axes {
    pub units_per_meter: f32,
    pub origin: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    /// Towards the viewer.
    pub back: [f32; 3],
}

impl Axes {
    /// From the root of a file. `None` if it doesn't say.
    pub fn read(root: &Object) -> Result<Option<Self>, FileError> {
        let Some(tool) = root.object("ArtToolInfo")? else {
            return Ok(None);
        };
        Self::from_tool(&tool).map(Some)
    }

    pub(crate) fn from_tool(tool: &Object) -> Result<Self, FileError> {
        let Some(units_per_meter) = tool.number("UnitsPerMeter")? else {
            return damaged("no units");
        };
        Ok(Self {
            units_per_meter,
            origin: tool.floats("Origin")?,
            right: tool.floats("RightVector")?,
            up: tool.floats("UpVector")?,
            back: tool.floats("BackVector")?,
        })
    }

    /// `None` if there is no way back, as when two axes are the same.
    pub fn change_to(&self, to: &Self) -> Option<Similarity> {
        let [r, u, b] = [to.right, to.up, to.back];
        let new = [r[0], u[0], b[0], r[1], u[1], b[1], r[2], u[2], b[2]];
        let old = [self.right, self.up, self.back].concat();
        let matrix = matrix::multiply3(&new, &std::array::from_fn(|i| old[i]));
        let scale = to.units_per_meter / self.units_per_meter;
        let matrix = matrix.map(|v| scale * v);
        Some(Similarity {
            offset: std::array::from_fn(|i| to.origin[i] - self.origin[i]),
            matrix,
            back: matrix::invert3(&matrix)?,
        })
    }
}

impl Similarity {
    /// Whether this only swaps and turns around axes, and has the same scale for all of them. Packed curves stay as
    /// precise as they were then.
    pub fn swaps(&self, tolerance: f32) -> bool {
        let round = matrix::multiply3(&self.matrix, &self.back);
        let one = |i: usize| f32::from(u8::from(i.is_multiple_of(4)));
        round
            .iter()
            .enumerate()
            .all(|(i, v)| !beyond(v - one(i), tolerance))
            && self.swaps_vectors(tolerance)
    }

    fn swaps_vectors(&self, tolerance: f32) -> bool {
        let m = &self.matrix;
        let [a, b, c] = largest(m);
        let sizes = [m[a].abs(), m[b + 3].abs(), m[c + 6].abs()];
        let others = (0..9).filter(|i| ![a, b + 3, c + 6].contains(i));
        a != b
            && b != c
            && c != a
            && !others.into_iter().any(|i| beyond(m[i], tolerance))
            && (0..3).all(|i| (sizes[i] - sizes[(i + 1) % 3]).abs() <= tolerance)
    }

    /// Takes away what is within the tolerance. Returns `false` and does nothing if `swaps` is `false`.
    pub fn snap(&mut self, tolerance: f32) -> bool {
        if !self.swaps(tolerance) {
            return false;
        }
        let places = largest(&self.matrix);
        let size = self.matrix[places[0]].abs();
        let mut matrix = [0.0; 9];
        for (row, place) in places.into_iter().enumerate() {
            let i = row * 3 + place;
            matrix[i] = if self.matrix[i] <= 0.0 { -size } else { size };
        }
        let Some(back) = matrix::invert3(&matrix) else {
            return false;
        };
        (self.matrix, self.back) = (matrix, back);
        true
    }

    fn without_offset(&self) -> Self {
        Self {
            offset: [0.0; 3],
            ..*self
        }
    }
}

fn beyond(v: f32, tolerance: f32) -> bool {
    tolerance * tolerance < v * v
}

/// Where the largest number of each row is.
fn largest(m: &Matrix3) -> [usize; 3] {
    std::array::from_fn(|row| {
        let row = &m[row * 3..][..3];
        let first = usize::from(row[0] * row[0] < row[1] * row[1]);
        if row[first] * row[first] < row[2] * row[2] {
            2
        } else {
            first
        }
    })
}

/// The number that sticks out, and its sign.
fn sticks_out(values: &[f32], tolerance: f32) -> Option<(usize, f32)> {
    let found = values.iter().rposition(|v| tolerance < v.abs())?;
    Some((found, if values[found] <= 0.0 { -1.0 } else { 1.0 }))
}

impl Curve {
    /// For positions and other vectors.
    pub fn change_vectors(&mut self, by: &Similarity, tolerance: f32) -> Result<(), FileError> {
        if by.swaps_vectors(tolerance) {
            let from = largest(&by.matrix);
            let scales: [f32; 3] = std::array::from_fn(|row| by.matrix[row * 3 + from[row]]);
            if self.remap(&from, &scales, &by.offset) {
                return Ok(());
            }
        }
        self.map(|control: &[f32; 3]| by.position(control))
    }

    pub fn change_orientations(
        &mut self,
        by: &Similarity,
        tolerance: f32,
    ) -> Result<(), FileError> {
        let mut from = [3; 4];
        let mut scales = [1.0; 4];
        let mut swaps = by.swaps(tolerance);
        for i in 0..3 {
            let mut turn = [0.0, 0.0, 0.0, 0.6];
            turn[i] = 0.8;
            let mut turn = by.orientation(&turn);
            if turn[3] < 0.0 {
                turn = turn.map(|v| -v);
            }
            match sticks_out(&turn[..3], 0.75) {
                Some((place, sign)) => (from[place], scales[place]) = (i, sign),
                None => swaps = false,
            }
        }
        if swaps && self.remap(&from, &scales, &[0.0; 4]) {
            return Ok(());
        }
        self.map(|control: &Quaternion| by.orientation(control))
    }

    pub fn change_scale_shears(
        &mut self,
        by: &Similarity,
        tolerance: f32,
    ) -> Result<(), FileError> {
        let mut from = [0; 9];
        let mut scales = [0.0; 9];
        let mut swaps = by.swaps(tolerance);
        for i in 0..9 {
            let mut one = [0.0; 9];
            one[i] = 1.0;
            match sticks_out(&by.scale_shear(&one), tolerance) {
                Some((place, sign)) => (from[place], scales[place]) = (i, sign),
                None => swaps = false,
            }
        }
        if swaps && self.remap(&from, &scales, &[0.0; 9]) {
            return Ok(());
        }
        self.map(|control: &Matrix3| by.scale_shear(control))
    }
}

impl Track {
    pub fn change(&mut self, by: &Similarity, tolerance: f32) -> Result<(), FileError> {
        let by = by.without_offset();
        self.position.change_vectors(&by, tolerance)?;
        self.orientation.change_orientations(&by, tolerance)?;
        self.scale_shear.change_scale_shears(&by, tolerance)
    }

    /// Makes this start with doing nothing, and returns what it did.
    pub fn take_start(&mut self) -> Result<Option<Transform>, FileError> {
        let mut start = self.first_controls();
        start.find_parts();
        let Some(back) = start.inverse() else {
            return Ok(None);
        };
        self.position.map(|control| back.apply_to_point(control))?;
        self.orientation
            .map(|control| quaternion::multiply(&back.orientation, control))?;
        let turn = quaternion::to_matrix(&back.orientation);
        let sheared = matrix::multiply3(&back.scale_shear, &turn);
        let undo = matrix::multiply3(&matrix::transpose3(&turn), &sheared);
        self.scale_shear
            .map(|control| matrix::multiply3(&undo, control))?;
        Ok(Some(start))
    }
}

impl PeriodicLoop {
    pub fn change(&mut self, by: &Similarity) {
        let by = by.without_offset();
        let change = |v: &mut [f32; 3]| {
            *v = by.position(v);
            let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if length <= 1e-5 {
                *v = [0.0; 3];
                return 0.0;
            }
            let scale = 1.0 / length;
            *v = v.map(|v| v * scale);
            length
        };
        self.climb *= change(&mut self.axis);
        self.radius *= change(&mut self.x);
        change(&mut self.y);
    }
}

impl TrackGroup {
    pub fn change(&mut self, by: &Similarity, tolerance: f32) -> Result<(), FileError> {
        for track in &mut self.tracks {
            track.change(by, tolerance)?;
        }
        self.loop_translation = by.without_offset().position(&self.loop_translation);
        if let Some(periodic) = &mut self.periodic_loop {
            periodic.change(by);
        }
        self.placement.change(by);
        Ok(())
    }

    /// Orders the tracks by name.
    pub fn sort(&mut self) {
        let mut order: Vec<_> = (0..self.tracks.len()).collect();
        let signed = |i: usize| self.tracks[i].name.bytes().map(|byte| byte as i8);
        order.sort_by(|&a, &b| signed(a).cmp(signed(b)));
        self.tracks = order.iter().map(|&i| self.tracks[i].clone()).collect();
        if !self.lod_errors.is_empty() {
            let error = |&i: &usize| self.lod_errors.get(i).copied().unwrap_or(0.0);
            self.lod_errors = order.iter().map(error).collect();
        }
        self.flags |= SORTED;
    }
}

impl Animation {
    pub fn change(&mut self, by: &Similarity, tolerance: f32) -> Result<(), FileError> {
        self.groups
            .iter_mut()
            .try_for_each(|group| group.change(by, tolerance))
    }
}

impl Skeleton {
    pub fn change(&mut self, by: &Similarity) {
        for bone in &mut self.bones {
            bone.local.change(by);
            bone.inverse_world = by.matrix4(&bone.inverse_world);
        }
    }
}
