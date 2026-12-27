//! What games and tools attach to things, with types of their own.

use crate::compression::Compression;
use crate::error::FileError;
use crate::file::{File, Place, Platform};
use crate::layout::Layout;
use crate::scene::Part;
use crate::tree::Object;

/// Another thing of the scene that extra data refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    /// Where the pointer to it is.
    pub from: Place,
    pub part: Part,
    pub place: usize,
}

/// The object is the root of a file of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Extra {
    pub file: File,
    /// These aren't in the file.
    pub links: Vec<Link>,
}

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
        let (mut file, links) = layout.lay_apart(object.tree(), of, at)?;
        // The tag is about the file it comes from.
        file.type_tag = 0;
        Ok(Some(Self { file, links }))
    }
}
