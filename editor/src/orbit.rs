//! The camera of the 3D view, which goes around what it looks at.

use std::f32::consts::{FRAC_PI_2, PI};

use trove_rig::axes::Axes;
use trove_rig::camera::{Camera, Depth, View};
use trove_rig::matrix::Matrix3;

use crate::shape::plus;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orbit {
    pub target: [f32; 3],
    pub distance: f32,
    /// Around the axis that points up, and then up.
    pub turn: [f32; 2],
    /// Right, up and back.
    pub axes: [[f32; 3]; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Front,
    Right,
    Top,
}

impl Default for Orbit {
    fn default() -> Self {
        Self {
            target: [0.0, 0.5, 0.0],
            distance: 5.0,
            turn: [0.6, -0.35],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        }
    }
}

impl Orbit {
    pub fn set_axes(&mut self, axes: Option<&Axes>) {
        let Some(axes) = axes else {
            self.axes = Self::default().axes;
            return;
        };
        let right = crate::shape::unit(&axes.right);
        let up = crate::shape::unit(&axes.up);
        let back = crate::shape::cross(&right, &up);
        if crate::shape::length(&back) > 0.9 {
            self.axes = [right, up, back];
        }
    }

    pub fn up(&self) -> [f32; 3] {
        self.axes[1]
    }

    pub fn view(&self, [width, height]: [f32; 2]) -> View {
        let [r, u, b] = self.axes;
        let orientation: Matrix3 = [r[0], u[0], b[0], r[1], u[1], b[1], r[2], u[2], b[2]];
        let shape = (width / height.max(1.0)).max(0.01);
        let camera = Camera {
            screen: 1.0,
            resolution: 1.0,
            window: shape,
            angle: 40f32.to_radians(),
            near: self.distance * 0.02,
            far: self.distance * 200.0,
            depth: Depth::ZeroToOne,
            orientation,
            position: self.target,
            turn: [self.turn[1], self.turn[0], 0.0],
            offset: [0.0, 0.0, self.distance],
            ..Camera::default()
        };
        camera.view()
    }

    pub fn rotate(&mut self, dx: f32, dy: f32) {
        self.turn[0] = (self.turn[0] - dx * 0.008).rem_euclid(2.0 * PI);
        self.turn[1] = (self.turn[1] - dy * 0.008).clamp(-FRAC_PI_2, FRAC_PI_2);
    }

    pub fn slide(&mut self, dx: f32, dy: f32, size: [f32; 2]) {
        let view = self.view(size);
        let scale = self.distance * 2.0 * 20f32.to_radians().tan() / size[1].max(1.0);
        let moved = plus(&self.target, &view.right(), -dx * scale);
        self.target = plus(&moved, &view.up(), dy * scale);
    }

    pub fn zoom(&mut self, steps: f32) {
        self.distance = (self.distance * 0.88f32.powf(steps)).clamp(1e-4, 1e7);
    }

    /// Where it has to go to see all of a box.
    pub fn around(&self, least: [f32; 3], most: [f32; 3]) -> Self {
        let middle = [0, 1, 2].map(|i| (least[i] + most[i]) * 0.5);
        let radius = crate::shape::length(&crate::shape::minus(&most, &middle));
        Self {
            target: middle,
            distance: (radius * 2.5).max(1e-3),
            ..*self
        }
    }

    pub fn from_side(&self, side: Side) -> Self {
        let turn = match side {
            Side::Front => [0.0, 0.0],
            Side::Right => [FRAC_PI_2, 0.0],
            Side::Top => [0.0, -FRAC_PI_2],
        };
        Self { turn, ..*self }
    }

    pub fn between(&self, other: &Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let around = (other.turn[0] - self.turn[0] + PI).rem_euclid(2.0 * PI) - PI;
        Self {
            target: [0, 1, 2].map(|i| mix(self.target[i], other.target[i])),
            distance: (mix(self.distance.ln(), other.distance.ln())).exp(),
            turn: [self.turn[0] + around * t, mix(self.turn[1], other.turn[1])],
            axes: other.axes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_from_the_right_side() {
        let orbit = Orbit::default();
        let far = |side: Side, axis: usize| {
            let from = orbit.from_side(side);
            (from.view([800.0, 600.0]).position()[axis] - from.target[axis]) / from.distance
        };
        assert!((far(Side::Front, 2) - 1.0).abs() < 1e-3);
        assert!((far(Side::Right, 0) - 1.0).abs() < 1e-3);
        assert!((far(Side::Top, 1) - 1.0).abs() < 1e-3);
        let place = orbit
            .view([800.0, 600.0])
            .to_window([800.0, 600.0], orbit.target);
        assert!((place[0] - 400.0).abs() < 0.1 && (place[1] - 300.0).abs() < 0.1);
    }
}
