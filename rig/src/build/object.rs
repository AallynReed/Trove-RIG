//! An object whose type comes from what is put into it, for extra data next to the usual.

use super::{Builder, POINTER, after};
use crate::file::Place;
use crate::tree::Kind;
use crate::types::{Member, TypeId, Types};

/// A type and an object of it, as a variant member refers to them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Made {
    pub of: TypeId,
    pub at: Place,
}

#[derive(Default)]
pub struct ObjectBuilder {
    members: Vec<Member>,
    data: Vec<u8>,
    /// Where a pointer goes in the data, and to what.
    pointers: Vec<(usize, Place)>,
}

impl ObjectBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    fn member(&mut self, name: &str, kind: Kind, of: Option<TypeId>, width: usize, data: &[u8]) {
        self.members.push(Member {
            name: Some(name.to_string()),
            kind,
            of,
            width: width as i32,
            extra: [0; 3],
        });
        self.data.extend(data);
    }

    pub fn integer(&mut self, name: &str, value: i32) -> &mut Self {
        self.member(name, Kind::I32, None, 0, &value.to_le_bytes());
        self
    }

    pub fn unsigned(&mut self, name: &str, value: u32) -> &mut Self {
        self.member(name, Kind::U32, None, 0, &value.to_le_bytes());
        self
    }

    pub fn float(&mut self, name: &str, value: f32) -> &mut Self {
        self.member(name, Kind::F32, None, 0, &value.to_le_bytes());
        self
    }

    /// A fixed number of them, so it can't be empty: a width of 0 means one.
    pub fn integers(&mut self, name: &str, values: &[i32]) -> &mut Self {
        assert!(!values.is_empty(), "{name} has no numbers");
        let data: Vec<_> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.member(name, Kind::I32, None, values.len(), &data);
        self
    }

    /// Like `integers`.
    pub fn floats(&mut self, name: &str, values: &[f32]) -> &mut Self {
        assert!(!values.is_empty(), "{name} has no numbers");
        let data: Vec<_> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.member(name, Kind::F32, None, values.len(), &data);
        self
    }

    pub fn text(&mut self, out: &mut Builder, name: &str, text: Option<&str>) -> &mut Self {
        if let Some(text) = text {
            let text = out.text(text.as_bytes());
            self.pointers.push((self.data.len(), text));
        }
        self.member(name, Kind::Text, None, 0, &[0; POINTER]);
        self
    }

    pub fn reference(&mut self, name: &str, of: TypeId, to: Option<Place>) -> &mut Self {
        self.pointers.extend(to.map(|to| (self.data.len(), to)));
        self.member(name, Kind::Reference, Some(of), 0, &[0; POINTER]);
        self
    }

    /// `count` structs that follow one another from `at`.
    pub fn array(&mut self, name: &str, of: TypeId, at: Option<Place>, count: usize) -> &mut Self {
        self.pointers.extend(at.map(|at| (self.data.len() + 4, at)));
        let mut data = (count as u32).to_le_bytes().to_vec();
        data.extend([0; POINTER]);
        self.member(name, Kind::Array, Some(of), 0, &data);
        self
    }

    pub fn finish(self, out: &mut Builder, types: &mut Types) -> Made {
        let at = out.room(self.data.len());
        out.put(at, &self.data);
        for (offset, to) in self.pointers {
            out.point(after(at, offset), to);
        }
        let of = types.add(self.members);
        Made { of, at }
    }
}
