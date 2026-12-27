//! Structs of plain numbers, such as vertices.

use crate::convert::Number;
use crate::error::{FileError, damaged};
use crate::tree::{Field, Kind, Object};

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
    pub fn new(name: &str, kind: Kind, width: usize) -> Self {
        Self {
            name: name.to_string(),
            kind,
            width,
            extra: [0; 3],
        }
    }

    pub fn size(&self) -> usize {
        self.kind.size(0) * self.width
    }

    /// Whether this has three numbers of ten bits for a direction.
    fn is_packed(&self) -> bool {
        let name = self.name.to_ascii_lowercase();
        let direction = name.contains("normal") || name.contains("tangent");
        self.kind == Kind::U32 && self.width == 1 && direction
    }

    pub(crate) fn load(&self, bytes: &[u8], out: &mut [f32]) {
        if self.is_packed() {
            let word = u32::from_le_bytes(std::array::from_fn(|i| bytes[i]));
            for (i, out) in out.iter_mut().enumerate().take(3) {
                *out = (word >> (i * 10) & 1023) as f32 * (1.0 / 1023.0) * 2.0 - 1.0;
            }
            return;
        }
        for (out, bytes) in out.iter_mut().zip(bytes.chunks_exact(self.kind.size(0))) {
            *out = match self.kind {
                Kind::I8 | Kind::U32 => self.kind.float(bytes).unwrap_or(0.0),
                kind => Number::load(kind, bytes).float,
            };
        }
    }

    pub(crate) fn store(&self, values: &[f32], bytes: &mut [u8]) {
        if let ([x, y, z, ..], true) = (values, self.is_packed()) {
            let [x, y, z] = [x, y, z].map(|v| ((v.clamp(-1.0, 1.0) + 1.0) * 0.5 * 1023.0) as u32);
            bytes.copy_from_slice(&((z << 10 | y) << 10 | x).to_le_bytes());
            return;
        }
        let size = self.kind.size(0);
        for (value, bytes) in values.iter().zip(bytes.chunks_exact_mut(size)) {
            let number = Number::load(Kind::F32, &value.to_le_bytes());
            bytes.copy_from_slice(&number.store(self.kind)[..size]);
        }
    }
}

impl Column {
    pub(crate) fn load_integers(&self, bytes: &[u8], out: &mut [i32]) {
        for (out, bytes) in out.iter_mut().zip(bytes.chunks_exact(self.kind.size(0))) {
            *out = Number::load(self.kind, bytes).integer;
        }
    }

    pub(crate) fn store_integers(&self, values: &[i32], bytes: &mut [u8]) {
        let size = self.kind.size(0);
        for (value, bytes) in values.iter().zip(bytes.chunks_exact_mut(size)) {
            let number = Number::load(Kind::I32, &value.to_le_bytes());
            bytes.copy_from_slice(&number.store(self.kind)[..size]);
        }
    }
}

impl Rows {
    /// Makes room for so many rows of zeros.
    pub fn new(columns: Vec<Column>, count: usize) -> Self {
        let mut rows = Self {
            columns,
            data: Vec::new(),
        };
        rows.data = vec![0; rows.step() * count];
        rows
    }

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
            data: match list.is_empty() {
                true => Vec::new(),
                false => list.bytes()?.to_vec(),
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
        let rows = self.data.chunks_exact(self.step()).map(|row| {
            let mut out = [0.0; N];
            column.load(&row[at..][..column.size()], &mut out);
            out
        });
        Some(rows.collect())
    }

    /// Changes a column, and leaves numbers alone that `values` doesn't have. Returns `false` if there is no such
    /// column.
    pub fn set_floats<const N: usize>(&mut self, name: &str, values: &[[f32; N]]) -> bool {
        assert_eq!(values.len(), self.len());
        let step = self.step();
        let Some((column, at)) = self.column(name) else {
            return false;
        };
        let (column, size) = (column.clone(), column.size());
        for (row, values) in self.data.chunks_exact_mut(step).zip(values) {
            column.store(values, &mut row[at..][..size]);
        }
        true
    }

    /// A column of whole numbers. Numbers that a row doesn't have are 0.
    pub fn integers<const N: usize>(&self, name: &str) -> Option<Vec<[i32; N]>> {
        let (column, at) = self.column(name)?;
        let rows = self.data.chunks_exact(self.step()).map(|row| {
            let mut out = [0; N];
            column.load_integers(&row[at..][..column.size()], &mut out);
            out
        });
        Some(rows.collect())
    }

    /// Returns `false` if there is no such column.
    pub fn set_integers<const N: usize>(&mut self, name: &str, values: &[[i32; N]]) -> bool {
        assert_eq!(values.len(), self.len());
        let step = self.step();
        let Some((column, at)) = self.column(name) else {
            return false;
        };
        let (column, size) = (column.clone(), column.size());
        for (row, values) in self.data.chunks_exact_mut(step).zip(values) {
            column.store_integers(values, &mut row[at..][..size]);
        }
        true
    }

    /// The same rows with other columns. Those with a name from before keep their numbers, others are 0.
    pub fn converted(&self, columns: Vec<Column>) -> Self {
        let mut new = Self::new(columns, self.len());
        let (old_step, step) = (self.step(), new.step());
        let mut start = 0;
        for column in &new.columns {
            let (to, size) = (start, column.kind.size(0));
            start += column.size();
            let Some((old, from)) = self.column(&column.name) else {
                continue;
            };
            let rows = self.data.chunks_exact(old_step);
            for (row, new) in rows.zip(new.data.chunks_exact_mut(step)) {
                let (row, new) = (&row[from..][..old.size()], &mut new[to..][..column.size()]);
                if old.kind == column.kind {
                    let same = row.len().min(new.len());
                    new[..same].copy_from_slice(&row[..same]);
                } else if old.is_packed() || column.is_packed() {
                    let mut direction = [0.0; 3];
                    old.load(row, &mut direction);
                    column.store(&direction, new);
                } else {
                    let numbers = row.chunks_exact(old.kind.size(0));
                    for (bytes, new) in numbers.zip(new.chunks_exact_mut(size)) {
                        let mut number = Number::load(old.kind, bytes);
                        if matches!(old.kind, Kind::I8 | Kind::U32) {
                            number.float = old.kind.float(bytes).unwrap_or(0.0);
                        }
                        new.copy_from_slice(&number.store(column.kind)[..size]);
                    }
                }
            }
        }
        new
    }
}
