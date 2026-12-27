//! What is in the sections: structs described by types that the file carries itself.

use std::array;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::error::{FileError, damaged};
use crate::file::{File, Place, swap};
use crate::scene::Part;
use crate::strings::Strings;
use crate::transform::Transform;

const MAX_NESTING: usize = 16;
/// Paid for each entry of a list or type, because even a one-byte struct can turn into something large.
const ENTRY_COST: usize = 256;

pub struct Tree<'a> {
    file: &'a File,
    /// The pointers of each section, in the order of their offsets.
    targets: Vec<Vec<(u32, Place)>>,
    types: RefCell<HashMap<Place, Rc<Type>>>,
    budget: Cell<usize>,
    strings: Option<&'a Strings>,
    /// What a scene has already, and its place there.
    listed: RefCell<HashMap<Place, (Part, usize)>>,
}

impl<'a> Tree<'a> {
    pub fn new(file: &'a File) -> Self {
        let total: usize = file.sections.iter().map(|s| s.data.len()).sum();
        Self::with_budget(file, total.saturating_mul(16).saturating_add(64 << 20))
    }

    /// All reading is paid from one budget of bytes, so a file can't have the same data read over and over.
    pub fn with_budget(file: &'a File, budget: usize) -> Self {
        let targets = file.sections.iter().map(|section| {
            // The last pointer written to a place counts.
            let pointers = section.pointers.iter().rev();
            let mut targets: Vec<_> = pointers.map(|p| (p.from, p.to)).collect();
            targets.sort_by_key(|target| target.0);
            targets.dedup_by_key(|target| target.0);
            targets
        });
        Self {
            file,
            targets: targets.collect(),
            types: RefCell::default(),
            budget: Cell::new(budget),
            strings: None,
            listed: RefCell::default(),
        }
    }

    /// For a file that keeps its texts in a database.
    pub fn with_strings(mut self, strings: &'a Strings) -> Result<Self, FileError> {
        if strings.checksum != self.file.string_database_checksum {
            return damaged("it belongs to another string database");
        }
        self.strings = Some(strings);
        self.types.get_mut().clear();
        Ok(self)
    }

    /// The number that stands for a text in a file with a string database.
    fn text_number(&self, at: Place) -> Result<u64, FileError> {
        let bytes = self.bytes(at, self.file.platform.pointer_size)?;
        let words = bytes.chunks(4).map(|word| u64::from(u32_at(word, 0)));
        // The original has the low word first in big endian files too.
        Ok(words.rev().fold(0, |number, word| number << 32 | word))
    }

    pub(crate) fn list(&self, at: Place, part: Part, place: usize) {
        self.listed.borrow_mut().insert(at, (part, place));
    }

    pub(crate) fn listed(&self, at: Place) -> Option<(Part, usize)> {
        self.listed.borrow().get(&at).copied()
    }

    pub(crate) fn has_strings(&self) -> bool {
        self.strings.is_some()
    }

    pub fn file(&self) -> &'a File {
        self.file
    }

    pub fn root(&'a self) -> Result<Object<'a>, FileError> {
        Ok(Object {
            tree: self,
            of: self.structure(self.file.root_type)?,
            at: self.file.root,
        })
    }

    pub(crate) fn charge(&self, amount: usize) -> Result<(), FileError> {
        match self.budget.get().checked_sub(amount) {
            Some(left) => {
                self.budget.set(left);
                Ok(())
            }
            None => damaged("it refers to the same data too often"),
        }
    }

    pub fn bytes(&self, at: Place, len: usize) -> Result<&'a [u8], FileError> {
        self.charge(len)?;
        let section = self.file.sections.get(at.section as usize);
        let rest = section.and_then(|section| section.data.get(at.offset as usize..));
        match rest.and_then(|rest| rest.get(..len)) {
            Some(bytes) => Ok(bytes),
            None => damaged(format!(
                "no {len} bytes at {:#x} in section {}",
                at.offset, at.section
            )),
        }
    }

    /// Where the pointer stored at `at` leads. A pointer into an empty section leads nowhere.
    pub fn target(&self, at: Place) -> Option<Place> {
        let targets = self.targets.get(at.section as usize)?;
        let found = targets.binary_search_by_key(&at.offset, |target| target.0);
        let to = targets[found.ok()?].1;
        let section = self.file.sections.get(to.section as usize)?;
        (!section.data.is_empty()).then_some(to)
    }

    /// The text that the pointer at `at` leads to, without the 0 at its end.
    pub fn text(&self, at: Place) -> Result<Option<&'a [u8]>, FileError> {
        let Some(strings) = self.strings else {
            // The checksum alone says nothing: some files have rubbish there.
            let to = self.target(at);
            if to.is_none() && self.file.string_database_checksum != 0 && self.text_number(at)? != 0
            {
                return damaged("its texts are in a string database");
            }
            return to.map(|to| self.characters(to)).transpose();
        };
        let number = self.text_number(at)?;
        let text = usize::try_from(number).ok();
        match text.and_then(|number| strings.texts.get(number)) {
            // The first stands for no text at all.
            Some(text) if number == 0 && text.is_empty() => Ok(None),
            Some(text) => Ok(Some(text)),
            None => damaged(format!("the string database has no text {number}")),
        }
    }

    fn characters(&self, at: Place) -> Result<&'a [u8], FileError> {
        let section = self.file.sections.get(at.section as usize);
        let rest = section.and_then(|section| section.data.get(at.offset as usize..));
        match rest.and_then(|rest| rest.iter().position(|&b| b == 0)) {
            Some(len) => self.bytes(at, len),
            None => damaged("text without an end"),
        }
    }

    pub fn structure(&self, at: Place) -> Result<Rc<Type>, FileError> {
        self.nested(at, 0)
    }

    fn nested(&self, at: Place, depth: usize) -> Result<Rc<Type>, FileError> {
        if let Some(known) = self.types.borrow().get(&at) {
            return Ok(known.clone());
        }
        if depth > MAX_NESTING {
            return damaged("types nested too deeply");
        }
        let structure = Rc::new(self.read_type(at, depth)?);
        self.types.borrow_mut().insert(at, structure.clone());
        Ok(structure)
    }

    fn read_type(&self, mut at: Place, depth: usize) -> Result<Type, FileError> {
        let pointer = self.file.platform.pointer_size;
        let (mut fields, mut size) = (Vec::new(), 0);
        loop {
            self.charge(ENTRY_COST)?;
            let entry = self.bytes(at, 20 + 3 * pointer)?;
            let code = u32_at(entry, 0);
            if code == 0 {
                return Ok(Type { fields, size });
            }
            let Some(kind) = Kind::from_code(code) else {
                return damaged(format!("unknown field type {code}"));
            };
            let name = moved(at, 4)?;
            let name = match self.strings.is_some() || self.target(name).is_some() {
                true => self.text(name)?,
                false => None,
            };
            let name = name.map(|name| String::from_utf8_lossy(name).into_owned());
            let shown = name.as_deref().unwrap_or("a field");
            let of = self.target(moved(at, 4 + pointer)?);
            let numbers: [u32; 4] = array::from_fn(|i| u32_at(entry, 4 + 2 * pointer + i * 4));
            let width = match numbers[0] as usize {
                0 => 1,
                _ if kind.refers() => 1,
                width => width,
            };
            let one = match (kind, of) {
                (Kind::Inline, Some(of)) => self.nested(of, depth + 1)?.size,
                (Kind::Inline, None) => return damaged(format!("{shown} has no type")),
                _ => kind.size(pointer),
            };
            let offset = size;
            size = match one.checked_mul(width).and_then(|len| len.checked_add(size)) {
                Some(size) if size <= i32::MAX as usize => size,
                _ => return damaged(format!("{shown} is too large")),
            };
            fields.push(Field {
                name,
                kind,
                offset,
                width,
                size: size - offset,
                of,
                array_width: numbers[0] as i32,
                extra: [numbers[1], numbers[2], numbers[3]],
            });
            at = moved(at, entry.len())?;
        }
    }

    /// Offset, length and unit size of everything in a struct, inline ones taken apart.
    fn numbers(&self, of: &Type) -> Result<Vec<(usize, usize, usize)>, FileError> {
        let mut numbers = Vec::new();
        for field in &of.fields {
            self.charge(ENTRY_COST)?;
            let (Kind::Inline, Some(inner)) = (field.kind, field.of) else {
                numbers.push((field.offset, field.size, field.kind.swapped()));
                continue;
            };
            let inner = self.structure(inner)?;
            let parts = self.numbers(&inner)?;
            for i in 0..field.width {
                self.charge(ENTRY_COST * parts.len().max(1))?;
                let start = field.offset + i * inner.size;
                numbers.extend(parts.iter().map(|&(at, len, unit)| (start + at, len, unit)));
            }
        }
        Ok(numbers)
    }
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(array::from_fn(|i| bytes[at + i]))
}

pub(crate) fn moved(at: Place, by: usize) -> Result<Place, FileError> {
    let by = u32::try_from(by).ok();
    match by.and_then(|by| at.offset.checked_add(by)) {
        Some(offset) => Ok(Place { offset, ..at }),
        None => damaged("something lies past the end of its section"),
    }
}

/// Turns the byte order around in structs that could not be done with the rest of their section.
pub(crate) fn swap_mixed(file: &mut File) -> Result<(), FileError> {
    let tree = Tree::new(file);
    let mut jobs = Vec::new();
    for (i, section) in file.sections.iter().enumerate() {
        for mixed in &section.mixed {
            let of = tree.structure(mixed.of)?;
            let start = mixed.offset as usize;
            let len = of.size.checked_mul(mixed.count as usize);
            let end = len.and_then(|len| len.checked_add(start));
            let Some(end) = end.filter(|&end| end <= section.data.len()) else {
                return damaged(format!("section {i} has structs past its end"));
            };
            if start < end {
                tree.charge(end - start)?;
                jobs.push((i, start..end, tree.numbers(&of)?, of.size));
            }
        }
    }
    for (i, range, numbers, size) in jobs {
        for item in file.sections[i].data[range].chunks_exact_mut(size) {
            for (at, len, unit) in &numbers {
                swap(&mut item[*at..at + len], *unit);
            }
        }
    }
    Ok(())
}

/// What a field holds. `Unit` integers stand for fractions of their largest value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Inline,
    Reference,
    Array,
    References,
    Variant,
    VariantArray,
    Text,
    Transform,
    F32,
    I8,
    U8,
    UnitI8,
    UnitU8,
    I16,
    U16,
    UnitI16,
    UnitU16,
    I32,
    U32,
    F16,
    Empty,
}

impl Type {
    /// Whether this is what refers to the data of a curve.
    pub(crate) fn has_curve(&self) -> bool {
        matches!(&*self.fields, [field] if field.kind == Kind::Variant && field.name.as_deref() == Some("CurveData"))
    }
}

impl Kind {
    pub fn from_code(code: u32) -> Option<Self> {
        Some(match code {
            1 => Self::Inline,
            2 => Self::Reference,
            3 => Self::Array,
            4 => Self::References,
            5 => Self::Variant,
            7 => Self::VariantArray,
            8 => Self::Text,
            9 => Self::Transform,
            10 => Self::F32,
            11 => Self::I8,
            12 => Self::U8,
            13 => Self::UnitI8,
            14 => Self::UnitU8,
            15 => Self::I16,
            16 => Self::U16,
            17 => Self::UnitI16,
            18 => Self::UnitU16,
            19 => Self::I32,
            20 => Self::U32,
            21 => Self::F16,
            22 => Self::Empty,
            _ => return None,
        })
    }

    pub fn code(self) -> u32 {
        // Code 0 ends a list of fields and 6 is no longer in use.
        let place = self as u32;
        place + if place < 5 { 1 } else { 2 }
    }

    /// Kinds that are a single value whatever the width says.
    pub fn refers(self) -> bool {
        matches!(
            self,
            Self::Reference
                | Self::Array
                | Self::References
                | Self::Variant
                | Self::VariantArray
                | Self::Text
                | Self::Empty
        )
    }

    /// `pointer` is the size of a pointer. An inline struct has no size of its own.
    pub fn size(self, pointer: usize) -> usize {
        match self {
            Self::Reference | Self::Text | Self::Empty => pointer,
            Self::Array | Self::References => 4 + pointer,
            Self::Variant => 2 * pointer,
            Self::VariantArray => 4 + 2 * pointer,
            Self::Transform => 68,
            _ => self.number_size().unwrap_or(0),
        }
    }

    /// The size of the pieces that turn around with the byte order.
    fn swapped(self) -> usize {
        self.number_size().unwrap_or(4)
    }

    /// Bytes per number, or `None` for anything that isn't one.
    pub fn number_size(self) -> Option<usize> {
        Some(match self {
            Self::I8 | Self::U8 | Self::UnitI8 | Self::UnitU8 => 1,
            Self::I16 | Self::U16 | Self::UnitI16 | Self::UnitU16 | Self::F16 => 2,
            Self::F32 | Self::I32 | Self::U32 => 4,
            _ => return None,
        })
    }

    pub fn float(self, bytes: &[u8]) -> Option<f32> {
        let [a, b, c, d] = padded(bytes);
        Some(match self {
            Self::F32 => f32::from_le_bytes([a, b, c, d]),
            Self::I8 => f32::from(a as i8),
            Self::U8 => f32::from(a),
            Self::UnitI8 => f32::from(a as i8) / 127.0,
            Self::UnitU8 => f32::from(a) / 255.0,
            Self::I16 => f32::from(i16::from_le_bytes([a, b])),
            Self::U16 => f32::from(u16::from_le_bytes([a, b])),
            Self::UnitI16 => f32::from(i16::from_le_bytes([a, b])) / 32767.0,
            Self::UnitU16 => f32::from(u16::from_le_bytes([a, b])) / 65535.0,
            Self::I32 => i32::from_le_bytes([a, b, c, d]) as f32,
            Self::U32 => u32::from_le_bytes([a, b, c, d]) as f32,
            Self::F16 => half(u16::from_le_bytes([a, b])),
            _ => return None,
        })
    }

    pub fn integer(self, bytes: &[u8]) -> Option<i32> {
        let [a, b, c, d] = padded(bytes);
        Some(match self {
            Self::I8 => i32::from(a as i8),
            Self::U8 => i32::from(a),
            Self::I16 => i32::from(i16::from_le_bytes([a, b])),
            Self::U16 => i32::from(u16::from_le_bytes([a, b])),
            Self::I32 | Self::U32 => i32::from_le_bytes([a, b, c, d]),
            _ => return None,
        })
    }
}

fn padded(bytes: &[u8]) -> [u8; 4] {
    array::from_fn(|i| bytes.get(i).copied().unwrap_or(0))
}

pub(crate) fn half(bits: u16) -> f32 {
    let (exponent, fraction) = (i32::from(bits >> 10 & 31), f32::from(bits & 1023));
    let size = match exponent {
        0 => fraction * 2f32.powi(-24),
        31 => f32::from_bits(0x7f80_0000 | u32::from(bits & 1023) << 13),
        _ => (1024.0 + fraction) * 2f32.powi(exponent - 25),
    };
    if bits >> 15 == 0 { size } else { -size }
}

/// The fields of a struct.
#[derive(Debug, Default, PartialEq)]
pub struct Type {
    pub fields: Vec<Field>,
    pub size: usize,
}

#[derive(Debug, PartialEq)]
pub struct Field {
    pub name: Option<String>,
    pub kind: Kind,
    pub offset: usize,
    /// How many of the kind follow one another.
    pub width: usize,
    /// Bytes of all of them.
    pub size: usize,
    /// Where the type is that this contains or refers to.
    pub of: Option<Place>,
    /// The width as stored, where 0 also means one.
    pub array_width: i32,
    pub extra: [u32; 3],
}

/// A struct in the file. A field its type doesn't have reads as zero or nothing, as in the original's conversion.
#[derive(Clone)]
pub struct Object<'a> {
    tree: &'a Tree<'a>,
    of: Rc<Type>,
    at: Place,
}

impl<'a> Object<'a> {
    pub fn place(&self) -> Place {
        self.at
    }

    pub fn structure(&self) -> &Type {
        &self.of
    }

    fn field(&self, name: &str, kinds: &[Kind]) -> Result<Option<(&Field, &'a [u8])>, FileError> {
        self.tree.charge(self.of.fields.len())?;
        if self.tree.strings.is_none()
            && self.tree.file.string_database_checksum != 0
            && self.of.fields.iter().any(|field| field.name.is_none())
        {
            return damaged("its names are in a string database");
        }
        let named = |field: &&Field| {
            let own = field.name.as_deref();
            own.is_some_and(|own| own.eq_ignore_ascii_case(name))
        };
        let Some(field) = self.of.fields.iter().find(named) else {
            return Ok(None);
        };
        if !kinds.contains(&field.kind) {
            return damaged(format!("{name} is {:?}", field.kind));
        }
        let bytes = self.tree.bytes(self.inside(field)?, field.size)?;
        Ok(Some((field, bytes)))
    }

    fn inside(&self, field: &Field) -> Result<Place, FileError> {
        moved(self.at, field.offset)
    }

    pub fn text(&self, name: &str) -> Result<Option<String>, FileError> {
        let Some((field, _)) = self.field(name, &[Kind::Text])? else {
            return Ok(None);
        };
        let text = self.tree.text(self.inside(field)?)?;
        Ok(text.map(|text| String::from_utf8_lossy(text).into_owned()))
    }

    /// A list of texts. One that is missing reads as empty.
    pub fn texts(&self, name: &str) -> Result<Vec<Vec<u8>>, FileError> {
        let list = self.list(name)?;
        let single = matches!(&*list.of.fields, [field] if field.kind == Kind::Text);
        if !list.is_empty() && (!single || list.references) {
            return damaged(format!("{name} is no list of texts"));
        }
        let texts = (0..list.len()).map(|i| {
            let text = self.tree.text(moved(list.at, i * list.step())?)?;
            Ok(text.unwrap_or_default().to_vec())
        });
        texts.collect()
    }

    pub fn integer(&self, name: &str) -> Result<i32, FileError> {
        let kinds = [
            Kind::I8,
            Kind::U8,
            Kind::I16,
            Kind::U16,
            Kind::I32,
            Kind::U32,
        ];
        let field = self.field(name, &kinds)?;
        Ok(field.and_then(|(f, b)| f.kind.integer(b)).unwrap_or(0))
    }

    /// A single number of any kind as a float. `None` if there is no such field.
    pub fn number(&self, name: &str) -> Result<Option<f32>, FileError> {
        let numbers = |kind: &Kind| kind.number_size().is_some();
        let named = |field: &&Field| {
            field
                .name
                .as_deref()
                .is_some_and(|own| own.eq_ignore_ascii_case(name))
        };
        let Some(kind) = self.of.fields.iter().find(named).map(|field| field.kind) else {
            return Ok(None);
        };
        if !numbers(&kind) {
            return damaged(format!("{name} is {kind:?}, not a number"));
        }
        let field = self.field(name, &[kind])?;
        let number = |bytes| kind.float(bytes).or(kind.integer(bytes).map(|v| v as f32));
        Ok(field.and_then(|(_, bytes)| number(bytes)))
    }

    pub fn floats<const N: usize>(&self, name: &str) -> Result<[f32; N], FileError> {
        match self.field(name, &[Kind::F32])? {
            Some((field, bytes)) if field.width == N => Ok(floats(bytes)),
            Some((field, _)) => damaged(format!("{name} has {} numbers", field.width)),
            None => Ok([0.0; N]),
        }
    }

    pub fn integers<const N: usize>(&self, name: &str) -> Result<[i32; N], FileError> {
        match self.field(name, &[Kind::I32, Kind::U32])? {
            Some((field, bytes)) if field.width == N => {
                Ok(array::from_fn(|i| u32_at(bytes, i * 4) as i32))
            }
            Some((field, _)) => damaged(format!("{name} has {} numbers", field.width)),
            None => Ok([0; N]),
        }
    }

    pub fn transform(&self, name: &str) -> Result<Transform, FileError> {
        match self.field(name, &[Kind::Transform])? {
            Some((_, bytes)) => Ok(Transform {
                parts: u32_at(bytes, 0),
                position: floats(&bytes[4..]),
                orientation: floats(&bytes[16..]),
                scale_shear: floats(&bytes[32..]),
            }),
            None => Ok(Transform::IDENTITY),
        }
    }

    pub fn object(&self, name: &str) -> Result<Option<Self>, FileError> {
        let kinds = [Kind::Inline, Kind::Reference, Kind::Variant];
        let Some((field, _)) = self.field(name, &kinds)? else {
            return Ok(None);
        };
        let (tree, start) = (self.tree, self.inside(field)?);
        let (of, at) = match field.kind {
            Kind::Inline => (field.of, Some(start)),
            Kind::Reference => (field.of, tree.target(start)),
            _ => {
                let object = moved(start, tree.file.platform.pointer_size)?;
                (tree.target(start), tree.target(object))
            }
        };
        let (Some(of), Some(at)) = (of, at) else {
            return Ok(None);
        };
        let of = tree.structure(of)?;
        Ok(Some(Self { tree, of, at }))
    }

    /// The places of a variant's type and object.
    pub(crate) fn variant(&self, name: &str) -> Result<Option<(Place, Place)>, FileError> {
        let Some((field, _)) = self.field(name, &[Kind::Variant])? else {
            return Ok(None);
        };
        let start = self.inside(field)?;
        let object = moved(start, self.tree.file.platform.pointer_size)?;
        Ok(self.tree.target(start).zip(self.tree.target(object)))
    }

    pub(crate) fn tree(&self) -> &'a Tree<'a> {
        self.tree
    }

    pub fn list(&self, name: &str) -> Result<List<'a>, FileError> {
        let kinds = [Kind::Array, Kind::References, Kind::VariantArray];
        let tree = self.tree;
        let mut list = List {
            tree,
            of: Rc::default(),
            at: self.at,
            len: 0,
            references: false,
        };
        let Some((field, bytes)) = self.field(name, &kinds)? else {
            return Ok(list);
        };
        let start = self.inside(field)?;
        let (of, count) = match field.kind {
            Kind::VariantArray => (tree.target(start), tree.file.platform.pointer_size),
            _ => (field.of, 0),
        };
        let len = u32_at(bytes, count) as usize;
        if len == 0 {
            return Ok(list);
        }
        let (Some(of), Some(at)) = (of, tree.target(moved(start, count + 4)?)) else {
            return damaged(format!("{name} has a count but no data"));
        };
        list.of = tree.structure(of)?;
        list.at = at;
        list.references = field.kind == Kind::References;
        let section = tree.file.sections.get(at.section as usize);
        let section = section.map_or(0, |section| section.data.len());
        let room = section.saturating_sub(at.offset as usize);
        if room.checked_div(list.step()).is_none_or(|most| len > most) {
            return damaged(format!("{name} has room for fewer than {len} entries"));
        }
        list.len = len;
        Ok(list)
    }
}

fn floats<const N: usize>(bytes: &[u8]) -> [f32; N] {
    array::from_fn(|i| f32::from_bits(u32_at(bytes, i * 4)))
}

/// An array of structs, or of references to them.
pub struct List<'a> {
    tree: &'a Tree<'a>,
    of: Rc<Type>,
    at: Place,
    len: usize,
    references: bool,
}

impl<'a> List<'a> {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(crate) fn place(&self) -> Place {
        self.at
    }

    pub fn structure(&self) -> &Type {
        &self.of
    }

    fn step(&self) -> usize {
        if self.references {
            self.tree.file.platform.pointer_size
        } else {
            self.of.size
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = Result<Object<'a>, FileError>> {
        (0..self.len).map(|i| {
            let tree = self.tree;
            tree.charge(ENTRY_COST)?;
            let mut at = moved(self.at, i * self.step())?;
            if self.references {
                match tree.target(at) {
                    Some(target) => at = target,
                    None => return damaged("a list has an empty entry"),
                }
            }
            let of = self.of.clone();
            Ok(Object { tree, of, at })
        })
    }

    /// The structs as they are stored.
    pub fn bytes(&self) -> Result<&'a [u8], FileError> {
        if self.references {
            return damaged("a list has references where it should have structs");
        }
        self.tree.bytes(self.at, self.len * self.step())
    }

    /// The first field of every struct, for lists of plain integers.
    pub fn integers(&self) -> Result<Vec<i32>, FileError> {
        let Some(field) = self.of.fields.first() else {
            return Ok(Vec::new());
        };
        let entries = self.bytes()?.chunks_exact(self.step());
        let numbers = entries.map(|entry| field.kind.integer(entry));
        match numbers.collect() {
            Some(numbers) => Ok(numbers),
            None => {
                let name = field.name.as_deref().unwrap_or("a field");
                damaged(format!("{name} is {:?}", field.kind))
            }
        }
    }
}
