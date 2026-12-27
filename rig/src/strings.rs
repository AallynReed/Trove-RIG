//! A database of texts that several files share. Such files have numbers where others have texts.

use crate::checksum::crc32;
use crate::error::{FileError, damaged};
use crate::file::File;
use crate::tree::Tree;

#[derive(Clone, Debug, PartialEq)]
pub struct Strings {
    pub texts: Vec<Vec<u8>>,
    /// The files that belong to a database carry its checksum.
    pub checksum: u32,
}

impl Strings {
    pub fn new(texts: Vec<Vec<u8>>) -> Self {
        // 0 means that a file has no database.
        let checksum = crc32(texts.iter().flatten()).max(1);
        Self { texts, checksum }
    }

    pub fn read(file: &File) -> Result<Self, FileError> {
        let tree = Tree::new(file);
        let root = tree.root()?;
        let texts = root.texts("Strings")?;
        let checksum = root.integer("DatabaseCRC")? as u32;
        if checksum == 0 {
            return damaged("a string database without a checksum");
        }
        Ok(Self { texts, checksum })
    }
}
