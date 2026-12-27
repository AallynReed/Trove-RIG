//! State graphs, the `.gsf` files: which animations a character plays, when they change and how they blend.

use std::collections::BTreeMap;

use crate::animation::Animation;
use crate::checksum::crc32;
use crate::error::FileError;
use crate::extra::Extra;

pub(crate) mod file;
mod parts;
pub mod play;
mod value;

pub use parts::*;

/// Only means something with the graph it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u32);

/// Only means something with the graph it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TransitionId(pub u32);

/// Only means something with the graph it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConditionId(pub u32);

/// Numbers of nodes, transitions and conditions stay the same when others are added or removed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graph {
    /// A state machine.
    pub root: Option<NodeId>,
    pub nodes: BTreeMap<NodeId, Node>,
    pub transitions: BTreeMap<TransitionId, Transition>,
    pub conditions: BTreeMap<ConditionId, Condition>,
    /// Places for animations. Every set has a clip for each.
    pub slots: Vec<Option<String>>,
    pub sets: Vec<AnimationSet>,
    /// The model the editor had open last: its file, and its number in there.
    pub model: (Option<String>, i32),
    /// The same for the model that the animations were made for.
    pub source_model: (Option<String>, i32),
    pub editor: Option<Extra>,
    pub extra: Option<Extra>,
}

/// A choice of animations for the slots.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimationSet {
    pub name: Option<String>,
    pub sources: Vec<Source>,
    pub clips: Vec<Clip>,
}

/// A file with animations.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub path: Option<String>,
    /// How many animations it should have. 0 means it isn't known.
    pub count: i32,
    /// Of the names of its animations.
    pub checksum: u32,
}

impl Source {
    /// Whether these are the animations that the graph was made with, as far as it knows.
    pub fn fits(&self, animations: &[Animation]) -> bool {
        let count = self.count == 0 || self.count as usize == animations.len();
        count && (self.checksum == 0 || self.checksum == checksum_of(animations))
    }
}

/// Changes with the names and the order of the animations.
pub fn checksum_of(animations: &[Animation]) -> u32 {
    let each = animations.iter().enumerate().flat_map(|(i, animation)| {
        let number = (i as u32).to_le_bytes();
        number.into_iter().chain(animation.name.bytes())
    });
    crc32(&each.collect::<Vec<u8>>())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clip {
    /// The number of one of the set's sources.
    pub source: Option<usize>,
    pub animation: i32,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub common: NodeCommon,
    /// For state machines and blend graphs.
    pub container: Option<Container>,
    pub kind: NodeKind,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub common: TransitionCommon,
    pub kind: TransitionKind,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    pub common: ConditionCommon,
    pub kind: ConditionKind,
}

fn damaged<T>(what: impl Into<String>) -> Result<T, FileError> {
    let what: String = what.into();
    Err(FileError::Damaged(what.chars().take(200).collect()))
}

impl Graph {
    pub fn children(&self, node: NodeId) -> &[Option<NodeId>] {
        let container = self.nodes.get(&node).and_then(|n| n.container.as_ref());
        container.map_or(&[], |container| &container.children)
    }

    /// The parents of all nodes, as the containers have it.
    pub fn parents(&self) -> BTreeMap<NodeId, NodeId> {
        let children = |&node| {
            self.children(node)
                .iter()
                .flatten()
                .map(move |&c| (c, node))
        };
        self.nodes.keys().flat_map(children).collect()
    }
}
