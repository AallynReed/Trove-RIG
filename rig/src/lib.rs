//! Reads Granny 3D files, format revisions 6 and 7, and converts what is in them.

pub mod animation;
pub mod axes;
pub mod build;
pub mod checksum;
pub mod compression;
pub mod control;
pub mod convert;
pub mod curve;
pub mod file;
pub mod mask;
pub mod matrix;
pub mod mirror;
pub mod names;
pub mod player;
pub mod pose;
pub mod quaternion;
pub mod retarget;
pub mod skeleton;
pub mod strings;
pub mod transform;
pub mod tree;
pub mod types;
pub mod world;

mod error;

pub use animation::Animation;
pub use control::Control;
pub use curve::{Curve, Moment};
pub use error::FileError;
pub use file::{File, Limits, Place, Platform};
pub use mask::Mask;
pub use player::{Layer, Player};
pub use pose::Pose;
pub use skeleton::Skeleton;
pub use strings::Strings;
pub use transform::Transform;
pub use tree::{Kind, List, Object, Tree};
pub use types::{Member, TypeId, Types};
pub use world::WorldPose;
