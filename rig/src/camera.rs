//! Looking at a scene.

use crate::matrix::{self, Matrix3, Matrix4};

#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    /// How many times wider than high the screen is, as measured with a ruler.
    pub screen: f32,
    /// The same in pixels.
    pub resolution: f32,
    /// The same for what is drawn to, in pixels.
    pub window: f32,
    /// From the top to the bottom.
    pub angle: f32,
    pub near: f32,
    /// With 0, there is no end.
    pub far: f32,
    /// Moves things a bit nearer when there is no end.
    pub depth_offset: f32,
    pub depth: Depth,
    pub orientation: Matrix3,
    /// What the camera turns around.
    pub position: [f32; 3],
    /// Up or down, left or right, and sideways, added to the orientation.
    pub turn: [f32; 3],
    /// From the position to the camera, seen from the camera.
    pub offset: [f32; 3],
    pub mirror: [bool; 3],
}

/// What the nearest and the farthest things get as their depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    ZeroToOne,
    MinusOneToOne,
    MinusOneToZero,
}

/// The matrices of a camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub view: Matrix4,
    pub inverse_view: Matrix4,
    pub projection: Matrix4,
    pub inverse_projection: Matrix4,
    pub depth: Depth,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            screen: 1.33,
            resolution: 1.33,
            window: 1.0,
            angle: 60.0 * std::f32::consts::PI * (1.0 / 180.0),
            near: 4.0,
            far: 1000.0,
            depth_offset: 0.0,
            depth: Depth::MinusOneToOne,
            orientation: matrix::IDENTITY3,
            position: [0.0; 3],
            turn: [0.0; 3],
            offset: [0.0; 3],
            mirror: [false; 3],
        }
    }
}

impl Camera {
    /// Sets the angle by how much is seen from left to right.
    pub fn set_angle_across(&mut self, angle: f32) {
        let shape = self.window * self.screen / self.resolution;
        self.angle = ((angle * 0.5).tan() / shape).atan() * 2.0;
    }

    /// To the right, up and back, seen from the camera.
    pub fn go(&mut self, by: [f32; 3]) {
        let m = self.view().inverse_view;
        for (row, by) in by.into_iter().enumerate() {
            for i in 0..3 {
                self.position[i] += by * m[row * 4 + i];
            }
        }
    }

    /// Moves the camera back until it sees a point.
    pub fn include(&mut self, point: &[f32; 3]) {
        let View {
            inverse_view: m,
            projection,
            ..
        } = self.view();
        let away = [0, 1, 2].map(|i| point[i] - m[12 + i]);
        let along = |row: usize, sign: f32| {
            away[1] * (sign * m[row + 1])
                + away[0] * (sign * m[row])
                + away[2] * (sign * m[row + 2])
        };
        let sides = [0, 1].map(|i| along(i * 4, 1.0).abs() * projection[i * 5]);
        let missing = sides[0].max(sides[1]) - along(8, -1.0);
        if missing > 0.0 {
            self.offset[2] += missing;
        }
    }

    pub fn view(&self) -> View {
        let [view, inverse_view] = self.views();
        let [projection, inverse_projection] = self.projections();
        View {
            view,
            inverse_view,
            projection,
            inverse_projection,
            depth: self.depth,
        }
    }

    fn views(&self) -> [Matrix4; 2] {
        let mut m = self.orientation;
        for (i, _) in self
            .mirror
            .iter()
            .enumerate()
            .filter(|(_, mirror)| **mirror)
        {
            let mut mirror = matrix::IDENTITY3;
            mirror[i * 4] = -1.0;
            m = matrix::multiply3(&m, &mirror);
        }
        let [up, left, roll] = self.turn.map(f32::sin_cos);
        for turn in [
            [left.1, 0.0, left.0, 0.0, 1.0, 0.0, -left.0, 0.0, left.1],
            [1.0, 0.0, 0.0, 0.0, up.1, -up.0, 0.0, up.0, up.1],
            [roll.1, -roll.0, 0.0, roll.0, roll.1, 0.0, 0.0, 0.0, 1.0],
        ] {
            m = matrix::multiply3(&m, &turn);
        }
        let ([x, y, z], off) = (self.position, self.offset);
        let there = [0, 1, 2].map(|i| -(m[i] * x + m[i + 3] * y + m[i + 6] * z + off[i]));
        let back = [0, 3, 6].map(|i| off[0] * m[i] + off[1] * m[i + 1] + off[2] * m[i + 2]);
        [
            wide(&m, there),
            wide(
                &matrix::transpose3(&m),
                [back[0] + x, back[1] + y, back[2] + z],
            ),
        ]
    }

    fn projections(&self) -> [Matrix4; 2] {
        let (sin, cos) = (self.angle * 0.5).sin_cos();
        let slope = sin / cos;
        let (near, far) = (self.near, self.far);
        let scale = 1.0 / (near - far);
        let (depth, shift) = match (self.depth, far == 0.0) {
            (Depth::MinusOneToOne, false) => (scale * (near + far), near * far * 2.0 * scale),
            (Depth::ZeroToOne, false) => (scale * far, near * far * scale),
            (Depth::MinusOneToZero, false) => (scale * near, near * far * scale),
            (Depth::MinusOneToOne, true) => {
                (self.depth_offset - 1.0, (self.depth_offset - 2.0) * near)
            }
            (Depth::ZeroToOne, true) => (self.depth_offset - 1.0, (self.depth_offset - 1.0) * near),
            // The original leaves out this one.
            (Depth::MinusOneToZero, true) => (self.depth_offset, (self.depth_offset - 1.0) * near),
        };
        let mut there = [0.0; 16];
        there[0] = self.resolution / (slope * self.window * self.screen);
        there[5] = 1.0 / slope;
        there[10] = depth;
        there[11] = -1.0;
        there[14] = shift;
        let mut back = [0.0; 16];
        back[0] = 1.0 / there[0];
        back[5] = 1.0 / there[5];
        back[11] = 1.0 / shift;
        back[14] = -1.0;
        back[15] = -(depth / -shift);
        [there, back]
    }
}

impl View {
    pub fn position(&self) -> [f32; 3] {
        self.row(3)
    }

    pub fn right(&self) -> [f32; 3] {
        self.row(0)
    }

    pub fn up(&self) -> [f32; 3] {
        self.row(1)
    }

    pub fn back(&self) -> [f32; 3] {
        self.row(2)
    }

    fn row(&self, i: usize) -> [f32; 3] {
        [0, 1, 2].map(|column| self.inverse_view[i * 4 + column])
    }

    /// Where a point is in a window, from the lower left, and its depth.
    pub fn to_window(&self, [width, height]: [f32; 2], [x, y, z]: [f32; 3]) -> [f32; 3] {
        let [x, y, z, w] = apply(&self.projection, apply(&self.view, [x, y, z, 1.0]));
        let scale = 1.0 / w;
        let depth = z * scale;
        [
            (x * scale + 1.0) * width * 0.5,
            (y * scale + 1.0) * height * 0.5,
            // The original does this although the matrix goes from -1 to 1 already.
            if self.depth == Depth::MinusOneToOne {
                depth * 2.0 - 1.0
            } else {
                depth
            },
        ]
    }

    /// The other way around.
    pub fn from_window(&self, size: [f32; 2], [x, y, depth]: [f32; 3]) -> [f32; 3] {
        let [x, y] = centered(size, [x, y]);
        let depth = if self.depth == Depth::MinusOneToOne {
            (depth + 1.0) * 0.5
        } else {
            depth
        };
        let [x, y, z, w] = apply(
            &self.inverse_view,
            apply(&self.inverse_projection, [x, y, depth, 1.0]),
        );
        let scale = 1.0 / w;
        [x * scale, y * scale, z * scale]
    }

    /// The direction from the camera through a point of a window, from the lower left.
    pub fn ray(&self, size: [f32; 2], at: [f32; 2]) -> [f32; 3] {
        let [x, y] = centered(size, at);
        let [x, y, z, _] = apply(&self.inverse_projection, [x, y, -1.0, 1.0]);
        let [x, y, z, _] = apply(&self.inverse_view, [x, y, z, 0.0]);
        unit([x, y, z])
    }

    /// Two directions on a plane that go right and up as seen from the camera, to drag things along. With `through`,
    /// a point of the plane, what goes up on the plane goes straight up on the screen there.
    pub fn on_plane(&self, normal: &[f32; 3], through: Option<&[f32; 3]>) -> [[f32; 3]; 2] {
        let across = match through {
            Some(point) => {
                let from = self.position();
                cross(&[0, 1, 2].map(|i| point[i] - from[i]), &self.up())
            }
            None => self.right(),
        };
        [self.right(), unit(cross(normal, &across))]
    }
}

/// What a screen of so many pixels measures most likely, as its width by its height.
pub fn likely_shape(width: usize, height: usize) -> f32 {
    match width as f32 / height as f32 {
        ..0.67 => 0.667,
        ..=1.4 => 1.33,
        ..=1.6 => 1.56,
        _ => 1.78,
    }
}

/// How far off something may be before it shows on the screen.
pub fn allowed_error(pixels: f32, height: usize, angle: f32, away: f32) -> f32 {
    let (sin, cos) = (angle * 0.5).sin_cos();
    sin / cos * (pixels * away) / (height as f32 * 0.5)
}

fn wide(m: &Matrix3, [x, y, z]: [f32; 3]) -> Matrix4 {
    [
        m[0], m[1], m[2], 0.0, m[3], m[4], m[5], 0.0, m[6], m[7], m[8], 0.0, x, y, z, 1.0,
    ]
}

fn apply(m: &Matrix4, [x, y, z, w]: [f32; 4]) -> [f32; 4] {
    [0, 1, 2, 3].map(|i| y * m[4 + i] + x * m[i] + z * m[8 + i] + w * m[12 + i])
}

fn centered(size: [f32; 2], at: [f32; 2]) -> [f32; 2] {
    [0, 1].map(|i| (at[i] * 2.0 - size[i]) / size[i])
}

fn cross(a: &[f32; 3], b: &[f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if length <= 1e-5 {
        return [0.0; 3];
    }
    let scale = 1.0 / length;
    v.map(|v| v * scale)
}
