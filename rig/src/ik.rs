//! Turns bones so that others get where they should be.

use std::f32::consts::{PI, TAU};

use crate::matrix::{self, Matrix3, Matrix4};
use crate::pose::Pose;
use crate::quaternion::{self, Quaternion};
use crate::skeleton::Skeleton;
use crate::transform::{ORIENTATION, Transform};
use crate::world::WorldPose;

type Vector = [f32; 3];

const SHORT: f32 = 1e-5;

/// A pose and the same as matrices, changed together.
pub struct Posing<'a> {
    pub skeleton: &'a Skeleton,
    pub pose: &'a mut Pose,
    pub world: &'a mut WorldPose,
    /// Where the model is.
    pub root: Matrix4,
}

/// Brings a point to a target by turning any number of bones, a few times each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    /// The point, seen from the first bone of the chain.
    pub offset: Vector,
    pub target: Vector,
    pub rounds: usize,
    /// Goes for the target step by step, which spreads the turns more evenly.
    pub gradual: bool,
}

/// Brings the end of an arm or leg to a target by turning the two bones above it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bend {
    pub target: Vector,
    /// The middle joint only moves in the plane that this stands on.
    pub normal: Vector,
    /// How bent the limb has to be before it is slowed down, as a part of the upper bone's length, squared.
    /// This keeps the middle joint from snapping when the limb is almost straight.
    pub slow_from: f32,
    pub slow_by: f32,
}

/// Turns a head, and the bones above it a bit each, so that it looks at a target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aim {
    /// How many bones to go up, the head is the first.
    pub links: usize,
    /// How many of those keep still.
    pub still: usize,
    /// The eyes, seen from the head.
    pub offset: Vector,
    /// Where the head looks, seen from itself.
    pub forward: Vector,
    /// What should stay level, such as the line from ear to ear, seen from the head.
    pub level: Vector,
    /// In the world.
    pub up: Vector,
    pub target: Vector,
}

impl Posing<'_> {
    /// The chain has the bone with the point first, then those to turn in this order. Each has to be above the first.
    pub fn reach(&mut self, reach: &Reach, chain: &[usize]) {
        self.reach_with(reach, chain, |posing, bone, _| posing.update_below(bone));
    }

    /// The same, but only keeps the matrices of some bones up to date, and not after the last round. `all` has the
    /// bones of the chain and everything between them, from the point up to a bone without a parent.
    pub fn reach_in_chain(&mut self, reach: &Reach, chain: &[usize], all: &[usize]) {
        self.reach_with(reach, chain, |posing, bone, last| {
            let place = all.iter().position(|&other| other == bone);
            if let (Some(place), false) = (place, last) {
                let some = &all[..=place];
                posing
                    .world
                    .update_chain(posing.skeleton, posing.pose, &posing.root, some);
            }
        });
    }

    fn reach_with(
        &mut self,
        reach: &Reach,
        chain: &[usize],
        mut update: impl FnMut(&mut Self, usize, bool),
    ) {
        let Some((&end, turning)) = chain.split_first() else {
            return;
        };
        let point = |posing: &Self| {
            let m = &posing.world.bones[end];
            let [x, y, z] = reach.offset;
            [0, 1, 2].map(|i| m[12 + i] + x * m[i] + y * m[4 + i] + z * m[8 + i])
        };
        let start = point(self);
        for round in 1..=reach.rounds {
            let part = round as f32 / reach.rounds as f32;
            let target = match reach.gradual {
                true => [0, 1, 2].map(|i| (reach.target[i] - start[i]) * part + start[i]),
                false => reach.target,
            };
            for &bone in turning {
                let place = &self.world.bones[bone];
                let from = into(place, &minus(&point(self), &position(place)));
                let to = into(place, &minus(&target, &position(place)));
                self.turn(bone, &turn_between(&from, &to));
                update(self, bone, round == reach.rounds);
            }
        }
    }

    /// The bone and two above it, without gaps. False if there aren't enough, and if the target is where the upper
    /// bone is, as every direction is fine then.
    pub fn bend(&mut self, bend: &Bend, end: usize) -> bool {
        let mut above = self.skeleton.upwards(end, None).skip(1);
        let (Some(middle), Some(upper)) = (above.next(), above.next()) else {
            return false;
        };
        drop(above);
        self.bend_at(bend, [end, middle, upper])
    }

    /// The same with any three bones where each is above the one before.
    pub fn bend_at(&mut self, bend: &Bend, [end, middle, upper]: [usize; 3]) -> bool {
        let [hip, knee, foot] = [upper, middle, end].map(|i| position(&self.world.bones[i]));
        let way = minus(&bend.target, &hip);
        let square = |v: &Vector| dot(v, v);
        let (thigh, whole) = (square(&minus(&hip, &knee)), square(&way));
        let possible = whole.abs() >= 1e-8;
        let along = match possible {
            true => ((thigh - square(&minus(&knee, &foot))) / whole + 1.0) * 0.5,
            false => 0.0,
        };
        let side = cross(&way, &bend.normal);
        let mut height = thigh - along * along * whole;
        let slow = thigh * bend.slow_from;
        if height < slow {
            height = ((height - slow) * bend.slow_by + slow).max(0.0);
        }
        let sideways = (height / square(&side)).sqrt();
        let goal = [0, 1, 2].map(|i| sideways * side[i] + (way[i] * along + hip[i]));
        let place = self.world.bones[upper];
        let from = into(&place, &minus(&knee, &hip));
        let to = into(&place, &minus(&goal, &hip));
        self.turn(upper, &half_turn(&from, &to));
        for bone in [upper, middle, end] {
            let parent = self.skeleton.bones[bone].parent;
            let parent = parent.map_or(&self.root, |parent| &self.world.bones[parent]);
            let local = self.pose.bones()[bone].local.matrix4();
            self.world.bones[bone] = matrix::multiply4x3(&local, parent);
        }
        let place = self.world.bones[middle];
        let knee = position(&place);
        let to = into(&place, &minus(&bend.target, &knee));
        let from = into(&place, &minus(&position(&self.world.bones[end]), &knee));
        self.turn(middle, &half_turn(&from, &to));
        self.update_below(upper);
        possible
    }

    /// Turns a bone so that one of its directions points at a target.
    pub fn point_at(&mut self, bone: usize, direction: &Vector, target: &Vector) {
        let place = self.world.bones[bone];
        let (to, _) = unit(&minus(target, &position(&place)));
        let [x, y, z] = *direction;
        let from = [0, 1, 2].map(|i| y * place[4 + i] + x * place[i] + z * place[8 + i]);
        let (from, _) = unit(&from);
        let (axis, sin) = unit(&cross(&from, &to));
        let angle = f64::from(sin).atan2(f64::from(dot(&from, &to))) as f32;
        let axis = into(&place, &axis);
        self.turn(bone, &quaternion::around(&axis, angle));
        self.update_below(bone);
    }

    /// Turns a bone to an orientation in the world.
    pub fn orient(&mut self, bone: usize, to: &Matrix3) {
        let m = &self.world.bones[bone];
        let now = [m[0], m[4], m[8], m[1], m[5], m[9], m[2], m[6], m[10]];
        let change = matrix::transpose3(&matrix::multiply3(to, &now));
        self.turn(bone, &whole(quaternion::from_matrix(&change)));
        self.update_below(bone);
    }

    /// False if that can't be done, and then nothing changes: the target is too close, or there are too few bones.
    ///
    /// Like the original, it turns the bones oddly if the target is closer to the head than `offset` is long.
    pub fn aim(&mut self, aim: &Aim, head: usize) -> bool {
        let chain: Vec<_> = self.skeleton.upwards(head, None).take(aim.links).collect();
        if chain.len() < aim.links || aim.still >= aim.links {
            return false;
        }
        let before: Vec<_> = chain.iter().map(|&i| self.pose.bones()[i]).collect();
        if self.try_aim(aim, &chain).is_none() {
            for (&bone, before) in chain.iter().zip(before) {
                self.pose.bones_mut()[bone] = before;
            }
            return false;
        }
        self.update_below(chain[aim.links - 1]);
        true
    }

    fn try_aim(&mut self, aim: &Aim, chain: &[usize]) -> Option<()> {
        let length = |v: &Vector| dot(v, v).sqrt();
        let rest = |&bone: &usize| length(&self.skeleton.bones[bone].local.position);
        let mut lengths: Vec<_> = chain.iter().map(rest).collect();
        let mut left: f32 = lengths.iter().fold(0.0, |sum, length| sum + length);
        let place = self.world.bones[chain[0]];
        let head = position(&place);
        let away = length(&minus(&head, &aim.target));
        if away < SHORT {
            return None;
        }
        let mut target = aim.target;
        if left == 0.0 {
            left = away * 0.25;
            lengths.fill(left);
        } else if away < left * 3.0 {
            let more = left * 3.0 / away;
            target = [0, 1, 2].map(|i| target[i] + more * (target[i] - head[i]));
        }
        let back = matrix::invert4x3(&place)?;
        let turned =
            |[x, y, z]: Vector| [0, 1, 2].map(|i| back[4 + i] * y + back[i] * x + back[8 + i] * z);
        let target = turned(target);
        let mut swing = Swing {
            offset: aim.offset,
            forward: aim.forward,
            level: aim.level,
            target: [0, 1, 2].map(|i| target[i] + back[12 + i]),
            up: turned(aim.up),
        };
        for (i, (&bone, length)) in chain.iter().zip(lengths).enumerate() {
            let mut turn = quaternion::IDENTITY;
            if i >= aim.still {
                let (mut axis, mut angle) = swing.find()?;
                // The original divides 0 by 0 if the last bones have no length.
                let part = if left == 0.0 { 1.0 } else { length / left };
                if part < 1.0 && angle > PI {
                    axis = axis.map(|v| -v);
                    angle = TAU - angle;
                }
                turn = quaternion::around(&axis, angle * part);
            }
            left -= length;
            let before = self.pose.bones()[bone].local;
            self.turn(bone, &turn);
            swing.go_up(&before, &self.pose.bones()[bone].local);
        }
        Some(())
    }

    fn turn(&mut self, bone: usize, by: &Quaternion) {
        let local = &mut self.pose.bones_mut()[bone].local;
        local.parts |= ORIENTATION;
        local.orientation = quaternion::multiply(&local.orientation, by);
    }

    fn update_below(&mut self, bone: usize) {
        self.world
            .update_below(self.skeleton, self.pose, &self.root, bone);
    }
}

/// What is left to do for `Aim`, seen from the bone that is next.
struct Swing {
    offset: Vector,
    forward: Vector,
    level: Vector,
    target: Vector,
    up: Vector,
}

impl Swing {
    /// The whole turn, as an axis and an angle.
    fn find(&self) -> Option<(Vector, f32)> {
        let mut forward = self.forward;
        let mut turn = quaternion::IDENTITY;
        let (out, offset) = unit(&self.offset);
        let (to, away) = unit(&self.target);
        let across = if offset < SHORT || dot(&to, &out).abs() > 0.9999 {
            direction(&match dot(&to, &forward).abs() > 0.9999 {
                true => cross(&self.level, &forward),
                false => cross(&forward, &to),
            })?
        } else {
            let across = direction(&cross(&to, &out))?;
            turn = to_plane(&forward, &out, &across);
            forward = quaternion::rotate(&turn, &forward);
            across
        };
        let swing = if offset == 0.0 {
            between(&forward, &to)
        } else {
            // The eyes, the head and the target make a triangle.
            let angle = angle_around(&out.map(|v| -v), &forward, &across);
            let inner = if angle > PI { TAU - angle } else { angle };
            let sin = inner.sin() * offset * (1.0 / away);
            if sin.is_nan() || sin.abs() > 1.0 {
                // No such triangle. The original then takes the arc cosine of NaN for a right angle.
                return Some(([0.0, 0.0, 1.0], PI));
            }
            let cos = f64::from((sin + 1.0) * (1.0 - sin)).sqrt();
            let third = PI - (f64::from(sin).atan2(cos) as f32 + inner);
            let now = angle_around(&out, &to, &across);
            let change = if angle <= PI {
                now + third
            } else {
                now - third
            };
            quaternion::around(&across, -change)
        };
        turn = quaternion::multiply(&swing, &turn);
        let level = quaternion::rotate(&turn, &self.level);
        let upright = match direction(&cross(&self.up, &to)) {
            Some(_) => close_to_plane(&level, &to, &self.up),
            None => quaternion::IDENTITY,
        };
        let [x, y, z, w] = quaternion::multiply(&upright, &turn);
        if w.abs() >= 1.0 {
            return Some(([0.0, 0.0, 1.0], 0.0));
        }
        let axis = direction(&[x, y, z]).unwrap_or([0.0, 0.0, 1.0]);
        Some((axis, arc_cosine(w) * 2.0))
    }

    fn go_up(&mut self, before: &Transform, after: &Transform) {
        self.target = before.apply_to_point(&self.target);
        self.up = before.apply_to_vector(&self.up);
        self.offset = after.apply_to_point(&self.offset);
        self.forward = after.apply_to_vector(&self.forward);
        self.level = after.apply_to_vector(&self.level);
    }
}

fn position(m: &Matrix4) -> Vector {
    [m[12], m[13], m[14]]
}

fn minus(a: &Vector, b: &Vector) -> Vector {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: &Vector, b: &Vector) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: &Vector, b: &Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// A direction in the world, seen from a bone.
fn into(m: &Matrix4, v: &Vector) -> Vector {
    [0, 4, 8].map(|i| v[0] * m[i] + v[1] * m[i + 1] + v[2] * m[i + 2])
}

/// The vector with length 1, and how long it was. Something too short becomes 0.
fn unit(v: &Vector) -> (Vector, f32) {
    let length = dot(v, v).sqrt();
    if length <= SHORT {
        return ([0.0; 3], 0.0);
    }
    let scale = 1.0 / length;
    (v.map(|v| v * scale), length)
}

fn direction(v: &Vector) -> Option<Vector> {
    let (v, length) = unit(v);
    (length > 0.0).then_some(v)
}

fn whole(q: Quaternion) -> Quaternion {
    let scale = 1.0 / quaternion::dot(&q, &q).sqrt();
    q.map(|v| v * scale)
}

fn turn_between(from: &Vector, to: &Vector) -> Quaternion {
    let ((from, _), (to, _)) = (unit(from), unit(to));
    let (axis, sin) = unit(&cross(&from, &to));
    let angle = f64::from(sin).atan2(f64::from(dot(&from, &to))) as f32;
    quaternion::around(&axis, angle)
}

/// The turn between two vectors of the same length.
fn half_turn(from: &Vector, to: &Vector) -> Quaternion {
    let half = [0, 1, 2].map(|i| (from[i] + to[i]) * 0.5);
    let [x, y, z] = cross(&half, to);
    whole([x, y, z, dot(&half, to)])
}

fn between(from: &Vector, to: &Vector) -> Quaternion {
    let (a, b) = (dot(from, from), dot(to, to));
    if a < 9.9999994e-11 || b < 9.9999994e-11 {
        return quaternion::IDENTITY;
    }
    let [x, y, z] = cross(from, to);
    let w = (a * b).sqrt() + dot(from, to);
    whole([x, y, z, w])
}

fn arc_cosine(cos: f32) -> f32 {
    if cos == 0.0 {
        return PI / 2.0;
    }
    let sin = f64::from((1.0 - cos) * (cos + 1.0)).sqrt();
    sin.atan2(f64::from(cos)) as f32
}

/// From 0 to a whole turn, seen along `axis`.
fn angle_around(a: &Vector, b: &Vector, axis: &Vector) -> f32 {
    let angle = arc_cosine(dot(a, b).clamp(-1.0, 1.0));
    match dot(&unit(&cross(a, b)).0, axis) > 0.0 {
        true => TAU - angle,
        false => angle,
    }
}

/// Turns `v` into the plane of `along` and `normal`, which keeps its angle to `along`.
fn to_plane(v: &Vector, along: &Vector, normal: &Vector) -> Quaternion {
    let Some(side) = direction(&cross(along, normal)) else {
        return quaternion::IDENTITY;
    };
    let cos = dot(v, along).clamp(-1.0, 1.0);
    let along = along.map(|v| v * cos);
    let sin = (1.0 - cos * cos).sqrt();
    let sin = if dot(v, &along) > 0.0 { sin } else { -sin };
    between(v, &[0, 1, 2].map(|i| side[i] * sin + along[i]))
}

/// The same, but to the closer of both sides.
fn close_to_plane(v: &Vector, along: &Vector, normal: &Vector) -> Quaternion {
    let Some(side) = direction(&cross(along, normal)) else {
        return quaternion::IDENTITY;
    };
    let cos = dot(v, along).clamp(-1.0, 1.0);
    let sin = (1.0 - cos * cos).sqrt();
    let mut to = [0, 1, 2].map(|i| along[i] * cos + side[i] * sin);
    if dot(v, &to) < 0.0 {
        to = to.map(|v| -v);
    }
    between(v, &to)
}
