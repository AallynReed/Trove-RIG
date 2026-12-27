//! Reads Granny 3D files, format revisions 6 and 7, and converts what is in them.

pub mod build;
pub mod checksum;
pub mod compression;
pub mod convert;
pub mod curve;
pub mod file;
pub mod matrix;
pub mod quaternion;
pub mod strings;
pub mod transform;
pub mod tree;
pub mod types;

mod error;

pub use curve::{Curve, Moment};
pub use error::FileError;
pub use file::{File, Limits, Place, Platform};
pub use strings::Strings;
pub use transform::Transform;
pub use tree::{Kind, List, Object, Tree};
pub use types::{Member, TypeId, Types};
