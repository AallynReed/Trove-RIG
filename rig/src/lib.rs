//! Reads Granny 3D files, format revisions 6 and 7.

pub mod checksum;
pub mod compression;
pub mod file;
pub mod strings;
pub mod tree;
pub mod types;

mod error;

pub use error::FileError;
pub use file::{File, Limits, Place, Platform};
pub use strings::Strings;
pub use tree::{Kind, List, Object, Tree};
pub use types::{Member, TypeId, Types};
