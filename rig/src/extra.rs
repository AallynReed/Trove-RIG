//! Data next to the usual, of whatever type somebody gave it.

use crate::compression::Compression;
use crate::error::{FileError, damaged};
use crate::file::{File, Platform};
use crate::layout::Layout;
use crate::tree::{Field, Kind, Object};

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
        layout.apply_to(object.tree(), of, at).map(Self).map(Some)
    }
}

/// Structs of plain numbers, such as vertices.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rows {
    pub columns: Vec<Column>,
    /// One row after the other, little endian.
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub name: String,
    pub kind: Kind,
    /// How many numbers there are in each row.
    pub width: usize,
    pub extra: [u32; 3],
}

impl Column {
    fn size(&self) -> usize {
        self.kind.size(0) * self.width
    }
}

impl Rows {
    pub fn read(object: &Object, name: &str) -> Result<Self, FileError> {
        let list = object.list(name)?;
        let column = |field: &Field| match field.kind.number_size() {
            Some(_) => Ok(Column {
                name: field.name.clone().unwrap_or_default(),
                kind: field.kind,
                width: field.width,
                extra: field.extra,
            }),
            None => damaged(format!("{name} has more than numbers")),
        };
        let columns = list.structure().fields.iter().map(column);
        Ok(Self {
            columns: columns.collect::<Result<_, _>>()?,
            data: if list.is_empty() {
                Vec::new()
            } else {
                list.bytes()?.to_vec()
            },
        })
    }

    /// How many bytes a row has.
    pub fn step(&self) -> usize {
        self.columns.iter().map(Column::size).sum()
    }

    pub fn len(&self) -> usize {
        self.data.len().checked_div(self.step()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// The column with this name, and how far into a row it is.
    pub fn column(&self, name: &str) -> Option<(&Column, usize)> {
        let mut at = 0;
        for column in &self.columns {
            if column.name.eq_ignore_ascii_case(name) {
                return Some((column, at));
            }
            at += column.size();
        }
        None
    }

    /// A column as floats. Numbers that a row doesn't have are 0.
    pub fn floats<const N: usize>(&self, name: &str) -> Option<Vec<[f32; N]>> {
        let (column, at) = self.column(name)?;
        let size = column.kind.number_size()?;
        let rows = self.data.chunks_exact(self.step()).map(|row| {
            let numbers = row[at..][..column.size()].chunks_exact(size);
            let mut out = [0.0; N];
            for (out, number) in out.iter_mut().zip(numbers) {
                let whole = || column.kind.integer(number).map(|number| number as f32);
                *out = column.kind.float(number).or_else(whole)?;
            }
            Some(out)
        });
        rows.collect()
    }
}
