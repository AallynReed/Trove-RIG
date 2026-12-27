use super::machine::Through;
use super::times::hands_on;
use super::{Link, Movement, Walk, mix_movement};
use crate::graph::{MaskedCombine, Node, NodeId, NodeKind};

const STILL: Movement = [[0.0; 3]; 2];

impl Walk<'_> {
    /// How the model moves in the `step` before `at`. Many nodes don't know that backwards.
    pub fn movement(&mut self, id: NodeId, output: usize, at: f32, step: f32) -> Option<Movement> {
        self.visit(id, None, |walk, node| match &node.kind {
            NodeKind::AnimSource(own) => walk.clip_movement(id, own, at, step),
            NodeKind::AdditiveBlend(_) if step >= 0.0 => walk.linked(node.link(1)?, at, step),
            NodeKind::Blend(own) => {
                let between = walk.between(id, node, own, output, at)?;
                let times = walk.lock_steps(id, &between, at, step);
                let movement = match between.links {
                    [Some(from), Some(to)] => {
                        let from = walk.linked(from, times[0][0], times[0][1]);
                        let to = walk.linked(to, times[1][0], times[1][1]);
                        either(from, to, between.t)
                    }
                    [from, to] => walk.linked(from.or(to)?, at, step),
                };
                walk.keep_lock(id, &between, false);
                movement
            }
            NodeKind::NwayBlend(_) => {
                let (links, t) = walk.between_all(node, at)?;
                walk.mixed_movement(links, t, at, step)
            }
            NodeKind::BlendSelection(own) => {
                let (from, to, t) = walk.switched(id, own)?;
                let links = [from.or(to), to].map(|input| node.link(input?));
                walk.mixed_movement(links, t, at, step)
            }
            NodeKind::BlendGraph(_) => walk.linked(node.inside(output)?, at, step),
            NodeKind::Selection(own) => {
                let link = walk.selected(id, node, own, output, at)?;
                walk.linked(link, at, step)
            }
            NodeKind::StateMachine(_) => match walk.through(id, node, 0)? {
                Through::State(link) | Through::Inside(link) => walk.linked(link, at, step),
                Through::Transition(transition, _) => {
                    walk.transition_movement(id, transition, at, step)
                }
            },
            NodeKind::TimeSelect(_) => Some(STILL),
            NodeKind::TimeClamp(_) | NodeKind::TimeShift(_) if step >= 0.0 => {
                let timed = walk.timed(id, node, output, at, step)?;
                walk.linked(timed.link, timed.at, timed.step)
            }
            NodeKind::MaskedCombine(own) if step >= 0.0 => {
                walk.combined_movement(node, own, at, step)
            }
            NodeKind::ConstantVelocity(own) if step >= 0.0 => Some(match node.link(0) {
                Some(_) => [own.axis.map(|part| step * part * own.speed), [0.0; 3]],
                None => STILL,
            }),
            NodeKind::Mirror(own) if step >= 0.0 => {
                let [mut position, mut turn] = walk.linked(node.link(0)?, at, step)?;
                for i in 0..3 {
                    let flipped = match i as i32 == own.axis {
                        true => &mut position[i],
                        false => &mut turn[i],
                    };
                    *flipped *= -1.0;
                }
                Some([position, turn])
            }
            NodeKind::RestPose(_) | NodeKind::PoseStorage(_) if step >= 0.0 => Some(STILL),
            kind if hands_on(kind) && step >= 0.0 => walk.linked(node.link(0)?, at, step),
            _ => None,
        })
    }

    fn linked(&mut self, (id, output): Link, at: f32, step: f32) -> Option<Movement> {
        self.movement(id, output, at, step)
    }

    pub fn mixed_movement(
        &mut self,
        links: [Option<Link>; 2],
        t: f32,
        at: f32,
        step: f32,
    ) -> Option<Movement> {
        match links {
            [from, _] if t == 0.0 => self.linked(from?, at, step),
            [_, to] if t == 1.0 => self.linked(to?, at, step),
            [Some(from), Some(to)] => {
                let from = self.linked(from, at, step);
                either(from, self.linked(to, at, step), t)
            }
            [from, to] => self.linked(from.or(to)?, at, step),
        }
    }

    fn combined_movement(
        &mut self,
        node: &Node,
        own: &MaskedCombine,
        at: f32,
        step: f32,
    ) -> Option<Movement> {
        let amount = self.amount(node, own.amount, at);
        let first = usize::from(own.amount);
        let [from, to, mask] = [
            node.link(first)?,
            node.link(first + 1)?,
            node.link(first + 2)?,
        ];
        let mask = match amount > 0.0 {
            true => self.mask(mask.0, mask.1),
            false => None,
        };
        let weight = mask.map_or(0.0, |mask| mask.get(0));
        if weight == 0.0 {
            self.linked(from, at, step)
        } else if weight == 1.0 {
            self.linked(to, at, step)
        } else {
            let from = self.linked(from, at, step)?;
            Some(mix_movement(from, self.linked(to, at, step)?, weight))
        }
    }
}

/// Between two movements, or the only one there is.
pub fn either(from: Option<Movement>, to: Option<Movement>, t: f32) -> Option<Movement> {
    match (from, to) {
        (Some(from), Some(to)) => Some(mix_movement(from, to, t)),
        (from, to) => from.or(to),
    }
}
