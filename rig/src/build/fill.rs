//! Fills the members of a struct by their names.

use super::{Builder, Made, POINTER, after};
use crate::curve::Curve;
use crate::error::FileError;
use crate::extra::Extra;
use crate::file::Place;
use crate::rows::Rows;
use crate::transform::Transform;
use crate::tree::Kind;
use crate::types::{Member, TypeId, Types};

/// Names and kinds have to be those of the type. What isn't filled stays zero.
pub struct Fill<'a> {
    pub out: &'a mut Builder,
    pub types: &'a Types,
    of: TypeId,
    pub at: Place,
}

impl<'a> Fill<'a> {
    pub fn new(out: &'a mut Builder, types: &'a Types, of: TypeId, at: Place) -> Self {
        Self { out, types, of, at }
    }

    /// Makes room for one of the original's types.
    pub fn named(out: &'a mut Builder, types: &'a Types, name: &str) -> Self {
        let (of, at) = out.list_of(types, name, 1);
        Self::new(out, types, of, at)
    }

    pub fn named_at(out: &'a mut Builder, types: &'a Types, name: &str, at: Place) -> Self {
        let of = types.named(name);
        Self::new(
            out,
            types,
            of.unwrap_or_else(|| panic!("no type {name}")),
            at,
        )
    }

    fn find(&self, name: &str, kinds: &[Kind]) -> (&'a Member, Place) {
        let found = self.types.find(self.of, name, POINTER);
        let (member, offset) = found.unwrap_or_else(|| panic!("no member {name}"));
        assert!(kinds.contains(&member.kind), "{name} is {:?}", member.kind);
        (member, after(self.at, offset))
    }

    /// The bytes of a single number of this kind.
    pub fn put(&mut self, name: &str, kind: Kind, bytes: &[u8]) -> &mut Self {
        let (_, at) = self.find(name, &[kind]);
        self.out.put(at, bytes);
        self
    }

    pub fn integer(&mut self, name: &str, value: i32) -> &mut Self {
        let (_, at) = self.find(name, &[Kind::I32, Kind::U32]);
        self.out.put(at, &value.to_le_bytes());
        self
    }

    /// A fixed number of integers.
    pub fn row(&mut self, name: &str, values: &[i32]) -> &mut Self {
        let (member, at) = self.find(name, &[Kind::I32, Kind::U32]);
        assert_eq!(member.width.max(1) as usize, values.len(), "{name}");
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.out.put(at, &bytes);
        self
    }

    pub fn floats(&mut self, name: &str, values: &[f32]) -> &mut Self {
        let (member, at) = self.find(name, &[Kind::F32]);
        assert_eq!(member.width.max(1) as usize, values.len(), "{name}");
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.out.put(at, &bytes);
        self
    }

    pub fn transform(&mut self, name: &str, value: &Transform) -> &mut Self {
        let (_, at) = self.find(name, &[Kind::Transform]);
        let mut bytes = value.parts.to_le_bytes().to_vec();
        let numbers = [&value.position[..], &value.orientation, &value.scale_shear].concat();
        bytes.extend(numbers.into_iter().flat_map(f32::to_le_bytes));
        self.out.put(at, &bytes);
        self
    }

    pub fn text(&mut self, name: &str, text: &str) -> &mut Self {
        let (_, at) = self.find(name, &[Kind::Text]);
        let text = self.out.text(text.as_bytes());
        self.out.point(at, text);
        self
    }

    pub fn reference(&mut self, name: &str, to: Option<Place>) -> &mut Self {
        let (_, at) = self.find(name, &[Kind::Reference]);
        if let Some(to) = to {
            self.out.point(at, to);
        }
        self
    }

    pub fn references(&mut self, name: &str, to: &[Place]) -> &mut Self {
        let (_, at) = self.find(name, &[Kind::References]);
        self.out.put(at, &(to.len() as u32).to_le_bytes());
        if !to.is_empty() {
            let list = self.out.room(to.len() * POINTER);
            self.out.point(after(at, 4), list);
            for (i, &to) in to.iter().enumerate() {
                self.out.point(after(list, i * POINTER), to);
            }
        }
        self
    }

    /// Makes room for a list and gives its type and where it is.
    pub fn list(&mut self, name: &str, count: usize) -> (TypeId, Place) {
        let (member, at) = self.find(name, &[Kind::Array]);
        let of = member.of.expect("an array has a type");
        let list = self.out.room(count * self.types.size(of, POINTER));
        self.count(at, count, list);
        (of, list)
    }

    /// Makes room for a list and fills each of its structs.
    pub fn each<T>(
        &mut self,
        name: &str,
        items: &[T],
        mut fill: impl FnMut(&mut Fill, &T),
    ) -> &mut Self {
        let (of, list) = self.list(name, items.len());
        let size = self.types.size(of, POINTER);
        for (i, item) in items.iter().enumerate() {
            let at = after(list, i * size);
            fill(&mut Fill::new(self.out, self.types, of, at), item);
        }
        self
    }

    /// A list of plain numbers, as bytes.
    pub fn numbers(&mut self, name: &str, bytes: &[u8]) -> &mut Self {
        let (member, at) = self.find(name, &[Kind::Array]);
        let size = self
            .types
            .size(member.of.expect("an array has a type"), POINTER);
        let list = self.out.room(bytes.len());
        self.out.put(list, bytes);
        self.count(at, bytes.len() / size, list);
        self
    }

    pub fn integers(&mut self, name: &str, values: &[i32]) -> &mut Self {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.numbers(name, &bytes)
    }

    fn count(&mut self, at: Place, count: usize, list: Place) {
        self.out.put(at, &(count as u32).to_le_bytes());
        if count > 0 {
            self.out.point(after(at, 4), list);
        }
    }

    /// A curve, into a member that is a `Curve2`.
    pub fn curve(&mut self, name: &str, curve: &Curve) -> Result<&mut Self, FileError> {
        let types = self.types;
        let inside = self.inside(name);
        let made = curve.write(inside.out, types)?;
        let at = inside.at;
        inside.out.variant(types, at, made);
        Ok(self)
    }

    /// A list of curves, into a member for a list of any type.
    pub fn curves(&mut self, name: &str, curves: &[Curve]) -> Result<&mut Self, FileError> {
        let (_, at) = self.find(name, &[Kind::VariantArray]);
        let (of, list) = self.out.list_of(self.types, "Curve2", curves.len());
        for (i, curve) in curves.iter().enumerate() {
            let made = curve.write(self.out, self.types)?;
            let size = self.types.size(of, POINTER);
            self.out.variant(self.types, after(list, i * size), made);
        }
        let of = self.out.of(self.types, of);
        self.out.point(at, of);
        self.count(after(at, POINTER), curves.len(), list);
        Ok(self)
    }

    pub fn variant(&mut self, name: &str, made: Made) -> &mut Self {
        let (_, at) = self.find(name, &[Kind::Variant]);
        self.out.variant(self.types, at, made);
        self
    }

    pub fn extra(&mut self, name: &str, extra: &Option<Extra>) -> &mut Self {
        let (_, at) = self.find(name, &[Kind::Variant]);
        if let Some(Extra { file, links }) = extra {
            let (of, object) = self.out.merge_linked(file, links);
            self.out.point(at, of);
            self.out.point(after(at, POINTER), object);
        }
        self
    }

    pub fn rows(&mut self, name: &str, rows: &Rows) -> &mut Self {
        let (_, at) = self.find(name, &[Kind::VariantArray]);
        if !rows.columns.is_empty() {
            let of = self.out.columns(rows);
            self.out.point(at, of);
            let list = self.out.room(rows.data.len());
            self.out.put(list, &rows.data);
            self.count(after(at, POINTER), rows.len(), list);
        }
        self
    }

    /// Makes a struct that this one refers to, and goes into it.
    pub fn part(&mut self, name: &str) -> Fill<'_> {
        let (member, at) = self.find(name, &[Kind::Reference]);
        let of = member.of.expect("a reference has a type");
        let to = self.out.room(self.types.size(of, POINTER));
        self.out.point(at, to);
        Fill::new(self.out, self.types, of, to)
    }

    /// Goes into a struct that is part of this one.
    pub fn inside(&mut self, name: &str) -> Fill<'_> {
        let (member, at) = self.find(name, &[Kind::Inline]);
        let of = member.of.expect("a struct has a type");
        Fill::new(self.out, self.types, of, at)
    }
}
