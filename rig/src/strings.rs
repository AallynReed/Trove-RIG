//! A database of texts that several files share. Such files have numbers where others have texts.

use std::collections::{BTreeSet, HashMap};

use crate::build::{Builder, Fill, POINTER, after};
use crate::checksum::crc32;
use crate::error::{FileError, damaged};
use crate::file::File;
use crate::layout::Layout;
use crate::tree::Tree;
use crate::types::Types;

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

    /// All texts in these files, sorted like the original does it.
    pub fn gather<'a>(files: impl IntoIterator<Item = &'a File>) -> Result<Self, FileError> {
        let mut all = Vec::new();
        for file in files {
            let tree = Tree::with_budget(file, usize::MAX);
            let (_, texts) = Layout::of(file).lay(&tree, file.root_type, file.root, None)?;
            all.extend(texts);
        }
        Ok(Self::sorted(all))
    }

    /// With the texts of both. Files that belong to one of them don't belong to this.
    pub fn with(self, other: &Self) -> Self {
        Self::sorted(self.texts.into_iter().chain(other.texts.iter().cloned()))
    }

    fn sorted(texts: impl IntoIterator<Item = Vec<u8>>) -> Self {
        let mut all = BTreeSet::from([Vec::new()]);
        // It compares bytes with a sign.
        let signed = |text: Vec<u8>| text.into_iter().map(|b| b as i8).collect();
        all.extend(texts.into_iter().map(signed));
        let texts = all.into_iter();
        let texts = texts.map(|text: Vec<i8>| text.into_iter().map(|b| b as u8).collect());
        // The first stands for no text at all.
        Self::new([Vec::new()].into_iter().chain(texts).collect())
    }

    /// The database as a file.
    pub fn to_file(&self) -> File {
        let types = Types::standard();
        let mut out = Builder::new();
        let mut fill = Fill::named(&mut out, &types, "StringDatabase");
        fill.integer("DatabaseCRC", self.checksum as i32);
        let (_, list) = fill.list("Strings", self.texts.len());
        let root = fill.at;
        for (i, text) in self.texts.iter().enumerate() {
            if i > 0 || !text.is_empty() {
                let text = out.text(text);
                out.point(after(list, i * POINTER), text);
            }
        }
        let of = types.named("StringDatabase").expect("a standard type");
        let of = out.of(&types, of);
        out.finish(of, root)
    }

    /// Writes a file without its texts, which this has to have.
    pub fn take_from(&self, file: &File, layout: &Layout) -> Result<File, FileError> {
        let tree = Tree::with_budget(file, usize::MAX);
        Ok(layout.lay(&tree, file.root_type, file.root, Some(self))?.0)
    }

    /// Writes a file with its texts in it again.
    pub fn give_back(&self, file: &File, layout: &Layout) -> Result<File, FileError> {
        let tree = Tree::with_budget(file, usize::MAX).with_strings(self)?;
        layout.apply_to(&tree, file.root_type, file.root)
    }

    pub(crate) fn numbers(&self) -> HashMap<Option<&[u8]>, u64> {
        let texts = self.texts.iter().enumerate();
        let mut numbers: HashMap<_, _> = texts
            .map(|(i, text)| (Some(text.as_slice()), i as u64))
            .collect();
        if self.texts.first().is_some_and(Vec::is_empty) {
            numbers.insert(None, 0);
        }
        numbers
    }
}
