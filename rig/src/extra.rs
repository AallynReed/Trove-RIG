//! Data next to the usual, of whatever type somebody gave it.

use crate::compression::Compression;
use crate::error::FileError;
use crate::file::{File, Platform};
use crate::layout::Layout;
use crate::tree::Object;

/// An object of any type with everything it refers to, as a file of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Extra(pub File);

impl Extra {
    pub fn read(object: &Object, name: &str) -> Result<Option<Self>, FileError> {
        let Some((of, at)) = object.variant(name)? else {
            return Ok(None);
        };
        let layout = Layout {
            platform: Platform::new(8, false),
            sections: vec![(Compression::None, 4)],
            types: 0,
            objects: 0,
            chosen: Default::default(),
            keep: false,
        };
        let mut file = layout.apply_to(object.tree(), of, at)?;
        // The tag is about the file it comes from.
        file.type_tag = 0;
        Ok(Some(Self(file)))
    }
}
