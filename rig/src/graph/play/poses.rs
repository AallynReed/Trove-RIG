use super::machine::Through;
use super::times::hands_on;
use super::{Link, Walk, clamp};
use crate::graph::{
    AimAtIk, GraphAxis, Node, NodeId, NodeKind, OffsetKind, OrientMatch, OrientTowards,
    PoseStorage, PositionIk, TargetKind, TwoBoneIk,
};
use crate::ik::{Aim, Bend, Posing, Reach};
use crate::matrix::{self, IDENTITY4, Matrix3, Matrix4};
use crate::pose::Pose;
use crate::world::WorldPose;

/// What a pose storage holds.
#[derive(Clone, Debug, Default)]
pub struct Stored {
    pose: Option<Pose>,
    taken: Option<f32>,
}

/// A pose, and how much of one it is.
pub type Weighted = (Pose, f32);

impl<'a> Walk<'a> {
    pub fn pose(&mut self, id: NodeId, output: usize, at: f32, error: f32) -> Option<Weighted> {
        self.visit(id, None, |walk, node| match &node.kind {
            NodeKind::AnimSource(own) => Some((walk.clip_pose(id, own, at, error)?, 1.0)),
            NodeKind::AdditiveBlend(_) => walk.added(node, at, error),
            NodeKind::Blend(own) => {
                let between = walk.between(id, node, own, output, at)?;
                let times = walk.lock_times(id, &between, at);
                let poses = walk.pair(between.links, times, between.t, error);
                walk.keep_lock(id, &between, true);
                walk.mix(poses, between.t, own.neighbors)
            }
            NodeKind::NwayBlend(_) => {
                let (links, t) = walk.between_all(node, at)?;
                let poses = walk.pair(links, [at; 2], t, error);
                walk.mix(poses, t, false)
            }
            NodeKind::BlendSelection(own) => {
                let (from, to, t) = walk.switched(id, own)?;
                let links = [from, to].map(|input| node.link(input?));
                let poses = walk.pair(links, [at; 2], t, error);
                walk.mix(poses, t, false)
            }
            NodeKind::BlendGraph(_) => walk.linked_pose(node.inside(output)?, at, error),
            NodeKind::Selection(own) => {
                let link = walk.selected(id, node, own, output, at)?;
                walk.linked_pose(link, at, error)
            }
            NodeKind::StateMachine(_) => match walk.through(id, node, 0)? {
                Through::State(link) | Through::Inside(link) => walk.linked_pose(link, at, error),
                Through::Transition(transition, _) => {
                    walk.transition_pose(id, transition, at, error)
                }
            },
            NodeKind::TimeClamp(_) | NodeKind::TimeSelect(_) | NodeKind::TimeShift(_) => {
                let timed = walk.timed(id, node, output, at, 0.0)?;
                walk.linked_pose(timed.link, timed.at, error)
            }
            NodeKind::LodProtect(_) => walk.linked_pose(node.link(0)?, at, 0.0),
            NodeKind::MaskedCombine(own) => walk.combined(node, own.amount, at, error),
            NodeKind::RestPose(_) => {
                let pose = Pose::at_rest(&walk.cast.source().skeleton);
                Some((walk.inner_pose(pose), 1.0))
            }
            NodeKind::PoseStorage(own) => Some((walk.stored(id, node, own, at), 1.0)),
            kind if hands_on(kind) => {
                let (mut pose, weight) = walk.linked_pose(node.link(0)?, at, error)?;
                walk.change(id, node, &mut pose);
                Some((pose, weight))
            }
            _ => None,
        })
    }

    pub fn linked_pose(&mut self, (id, output): Link, at: f32, error: f32) -> Option<Weighted> {
        self.pose(id, output, at, error)
    }

    /// A pose of the animations' model, for the model that the graph works with.
    pub fn inner_pose(&self, pose: Pose) -> Pose {
        match &self.bound.retarget {
            Some(retarget) if super::retargets_sources(self.graph) => {
                let mut own = Pose::new(self.skeleton().bones.len());
                retarget.pose(&pose, &mut own);
                own
            }
            _ => pose,
        }
    }

    /// The two poses of a blend, as far as they matter.
    fn pair(
        &mut self,
        links: [Option<Link>; 2],
        at: [f32; 2],
        t: f32,
        error: f32,
    ) -> [Option<Weighted>; 2] {
        let alone = |pose: Option<Weighted>| pose.map(|(pose, _)| (pose, 1.0));
        match links {
            [Some(from), Some(to)] => {
                let from = (t < 1.0).then(|| self.linked_pose(from, at[0], error));
                let to = (t > 0.0).then(|| self.linked_pose(to, at[1], error));
                [from.flatten(), to.flatten()]
            }
            [Some(from), None] => [alone(self.linked_pose(from, at[0], error)), None],
            [None, Some(to)] => [None, alone(self.linked_pose(to, at[1], error))],
            [None, None] => [None, None],
        }
    }

    fn mix(&self, poses: [Option<Weighted>; 2], t: f32, neighbors: bool) -> Option<Weighted> {
        let [Some((mut pose, from)), Some((other, to))] = poses else {
            let [from, to] = poses;
            return from.or(to);
        };
        let near = neighbors.then(|| self.skeleton());
        let bones = 0..pose.len();
        pose.blend(&other, t, near, bones);
        Some((pose, clamp(0.0, (1.0 - t) * from + t * to, 1.0)))
    }

    fn added(&mut self, node: &Node, at: f32, error: f32) -> Option<Weighted> {
        let (mut pose, weight) = self.linked_pose(node.link(1)?, at, error)?;
        let mut add = || {
            let (amount, base, delta) = (node.link(0)?, node.link(2)?, node.link(3)?);
            let amount = self.number(amount.0, amount.1, at);
            if amount == 0.0 {
                return None;
            }
            let (base, _) = self.linked_pose(base, at, error)?;
            let (delta, weight) = self.linked_pose(delta, at, error)?;
            let mask = node.link(4).and_then(|(id, output)| self.mask(id, output));
            let bones = 0..pose.len();
            pose.add_difference(&delta, &base, amount * weight, mask.as_ref(), bones);
            Some(())
        };
        add();
        Some((pose, weight))
    }

    fn combined(&mut self, node: &Node, has_amount: bool, at: f32, error: f32) -> Option<Weighted> {
        let first = usize::from(has_amount);
        let [from, to, mask] = [
            node.link(first)?,
            node.link(first + 1)?,
            node.link(first + 2)?,
        ];
        let amount = self.amount(node, has_amount, at);
        let from = self.linked_pose(from, at, error);
        if amount <= 0.0 || amount.is_nan() {
            return from.map(|(pose, _)| (pose, 1.0));
        }
        let to = self.linked_pose(to, at, error);
        let mask = self.mask(mask.0, mask.1);
        let (mut pose, _) = from?;
        if let (Some((to, weight)), Some(mask)) = (to, mask) {
            pose.blend_masked(&to, 0.0, weight * amount, Some(&mask));
        }
        Some((pose, 1.0))
    }

    /// How much of the second pose a masked combine takes.
    pub fn amount(&mut self, node: &Node, has_amount: bool, at: f32) -> f32 {
        match node.link(0).filter(|_| has_amount) {
            Some((id, output)) => self.number(id, output, at),
            None => 1.0,
        }
    }

    fn stored(&mut self, id: NodeId, node: &Node, own: &PoseStorage, at: f32) -> Pose {
        let skeleton = self.skeleton();
        let bones = skeleton.bones.len();
        let kept = self.state.stored.entry(id).or_insert_with(|| Stored {
            pose: own.pose.as_ref().map(crate::graph::StoredPose::pose),
            taken: None,
        });
        kept.pose = kept.pose.take().filter(|pose| pose.len() == bones);
        if own.once_per_step {
            kept.pose.get_or_insert_with(|| Pose::new(bones));
            if kept.taken != Some(at) {
                kept.taken = Some(at);
                self.keep_pose(id, node, at, 0.0);
            }
        }
        let pose = self
            .state
            .stored
            .get(&id)
            .and_then(|kept| kept.pose.clone());
        pose.unwrap_or_else(|| Pose::at_rest(skeleton))
    }

    fn keep_pose(&mut self, id: NodeId, node: &Node, at: f32, error: f32) -> bool {
        let link = node.link(0);
        let Some((pose, _)) = link.and_then(|link| self.linked_pose(link, at, error)) else {
            return false;
        };
        self.state.stored.entry(id).or_default().pose = Some(pose);
        true
    }

    pub fn store_pose(&mut self, id: NodeId, at: f32, error: f32) -> bool {
        self.visit(id, false, |walk, node| {
            matches!(node.kind, NodeKind::PoseStorage(_)) && walk.keep_pose(id, node, at, error)
        })
    }

    /// Where a node should get its bones to: what `Character::aim` said, or what is in the graph.
    fn target(&self, id: NodeId, position: [f32; 3]) -> [f32; 3] {
        match self.state.targets.get(&id) {
            Some(m) => [m[12], m[13], m[14]],
            None => position,
        }
    }

    fn change(&mut self, id: NodeId, node: &Node, pose: &mut Pose) {
        match &node.kind {
            NodeKind::Mirror(_) => {
                if let Some(mirror) = self.bound.mirrors.get(&id) {
                    mirror.pose(self.skeleton(), pose);
                }
            }
            NodeKind::TwoBoneIk(own) => self.bend(id, own, pose),
            NodeKind::AimAtIk(own) => self.look(id, own, pose),
            NodeKind::OrientTowards(own) => self.point(id, own, pose),
            NodeKind::OrientMatch(own) => self.match_turn(id, own, pose),
            NodeKind::PositionIk(own) => self.reach(id, own, pose),
            _ => {}
        }
    }

    fn bone(&self, name: &Option<String>) -> Option<usize> {
        self.skeleton().bone_named_like(name.as_ref()?)
    }

    /// Lets `turn` work on a pose. Without a chain, all bones have their matrices.
    fn posing<T>(
        &self,
        pose: &mut Pose,
        chain: Option<&[usize]>,
        turn: impl FnOnce(&mut Posing) -> T,
    ) -> T {
        let skeleton = self.skeleton();
        let mut world = WorldPose::new(skeleton.bones.len());
        match chain {
            Some(chain) => world.update_chain(skeleton, pose, &IDENTITY4, chain),
            None => world.build(skeleton, pose, &IDENTITY4, 0..pose.len()),
        }
        turn(&mut Posing {
            skeleton,
            pose,
            world: &mut world,
            root: IDENTITY4,
        })
    }

    fn bend(&self, id: NodeId, own: &TwoBoneIk, pose: &mut Pose) {
        let bones = [&own.foot, &own.knee, &own.hip].map(|name| self.bone(name));
        let [Some(foot), Some(knee), Some(hip)] = bones else {
            return;
        };
        if !(foot > knee && knee > hip && hip > 0) {
            return;
        }
        let bend = Bend {
            target: self.target(id, own.target),
            normal: direction(own.plane),
            slow_from: 0.1,
            slow_by: 0.5,
        };
        self.posing(pose, None, |posing| {
            posing.bend_at(&bend, [foot, knee, hip])
        });
    }

    fn look(&self, id: NodeId, own: &AimAtIk, pose: &mut Pose) {
        let target = match &own.joint {
            Some(name) => self.matrix(name).map(|m| [m[12], m[13], m[14]]),
            None => Some(self.target(id, own.target)),
        };
        let bones = [&own.head, &own.first, &own.last].map(|name| self.bone(name));
        let (Some(target), [Some(head), Some(first), Some(last)]) = (target, bones) else {
            return;
        };
        let chain: Vec<_> = self.skeleton().upwards(head, Some(last)).collect();
        let links = chain.len() - 1;
        if head == 0 || links == 0 || chain.last() != Some(&last) {
            return;
        }
        let still = chain[1..].iter().position(|&bone| bone == first);
        let aim = Aim {
            links,
            still: still.map_or(0, |place| place + 1),
            offset: [0.0; 3],
            forward: direction(own.aim),
            level: direction(own.ear),
            up: direction(own.ground),
            target,
        };
        self.posing(pose, None, |posing| posing.aim(&aim, head));
    }

    fn point(&self, id: NodeId, own: &OrientTowards, pose: &mut Pose) {
        let target = self.target(id, own.target);
        let forward = direction(own.aim);
        self.posing(pose, None, |posing| {
            for bone in own.bones.iter().filter_map(|name| self.bone(name)) {
                posing.point_at(bone, &forward, &target);
            }
        });
    }

    fn match_turn(&mut self, id: NodeId, own: &OrientMatch, pose: &mut Pose) {
        if let Some(name) = own.target_bone.as_ref().filter(|name| !name.is_empty())
            && let Some(&matrix) = self.matrix(name)
        {
            self.state.targets.insert(id, matrix);
        }
        // The original makes a mess of the bone as long as it has no target.
        let (Some(target), Some(bone)) = (self.state.targets.get(&id), self.bone(&own.bone)) else {
            return;
        };
        let target = [0, 1, 2, 4, 5, 6, 8, 9, 10].map(|i| target[i]);
        let to = matrix::multiply3(&turned(own.offset), &target);
        let chain: Vec<_> = self.skeleton().upwards(bone, Some(0)).collect();
        self.posing(pose, Some(&chain), |posing| posing.orient(bone, &to));
    }

    fn reach(&self, id: NodeId, own: &PositionIk, pose: &mut Pose) {
        let names = own.active.iter().map(|joint| self.bone(&joint.name));
        let joints: Vec<_> = names.flatten().collect();
        let (&[first, .., last], Some(target)) = (&joints[..], self.reach_target(id, own)) else {
            return;
        };
        let chain: Vec<_> = self.skeleton().upwards(first, Some(0)).collect();
        let count = chain.iter().position(|&bone| bone == last);
        let count = count.map_or(0, |place| place + 1);
        let [x, y, z] = own.offset;
        let (offset, target) = match own.offset_kind {
            OffsetKind::Target => {
                let m = &target;
                let moved = |i| m[12 + i] + x * m[i] + y * m[4 + i] + z * m[8 + i];
                ([0.0; 3], [0, 1, 2].map(moved))
            }
            OffsetKind::Effector => (own.offset, [target[12], target[13], target[14]]),
        };
        let reach = Reach {
            offset,
            target,
            rounds: own.rounds.max(0) as usize,
            gradual: own.approach,
        };
        self.posing(pose, Some(&chain), |posing| {
            posing.reach_in_chain(&reach, &joints, &chain[..count]);
        });
    }

    fn reach_target(&self, id: NodeId, own: &PositionIk) -> Option<Matrix4> {
        let name = own.joint.as_ref().filter(|name| !name.is_empty());
        if let Some(name) = name.filter(|_| own.target != TargetKind::User) {
            return self.matrix(name).copied();
        }
        let given = self.state.targets.get(&id).unwrap_or(&own.matrix);
        // Files from before there were whole matrices have none.
        Some(match given.iter().all(|&v| v == 0.0) {
            true => IDENTITY4,
            false => *given,
        })
    }
}

fn direction(axis: GraphAxis) -> [f32; 3] {
    match axis {
        GraphAxis::X => [1.0, 0.0, 0.0],
        GraphAxis::Y => [0.0, 1.0, 0.0],
        GraphAxis::Z => [0.0, 0.0, 1.0],
        GraphAxis::NegativeX => [-1.0, 0.0, 0.0],
        GraphAxis::NegativeY => [0.0, -1.0, 0.0],
        GraphAxis::NegativeZ => [0.0, 0.0, -1.0],
    }
}

/// First around X, then Y, then Z, in degrees.
fn turned(degrees: [f32; 3]) -> Matrix3 {
    let [x, y, z] = degrees.map(|v| (v * std::f32::consts::PI / 180.0).sin_cos());
    let around_x = [1.0, 0.0, 0.0, 0.0, x.1, -x.0, 0.0, x.0, x.1];
    let around_y = [y.1, 0.0, y.0, 0.0, 1.0, 0.0, -y.0, 0.0, y.1];
    let around_z = [z.1, -z.0, 0.0, z.0, z.1, 0.0, 0.0, 0.0, 1.0];
    matrix::multiply3(&matrix::multiply3(&around_x, &around_y), &around_z)
}
