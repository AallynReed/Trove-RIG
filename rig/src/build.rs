//! Puts structs together into a file in memory.

use std::collections::HashMap;

use crate::compression::Compression;
use crate::extra::Link;
use crate::file::{File, Place, Platform, Pointer, Section};
use crate::rows::Rows;
use crate::scene::Part;
use crate::types::{Member, TypeId, Types};

mod fill;
mod object;

pub use fill::Fill;
pub use object::{Made, ObjectBuilder};

/// The size of a pointer in what this builds.
pub const POINTER: usize = 8;

const OBJECTS: u32 = 0;
const TYPES: u32 = 1;
const TEXTS: u32 = 2;

#[derive(Default)]
pub struct Builder {
    /// Objects, types and texts, each with its pointers.
    parts: [(Vec<u8>, Vec<Pointer>); 3],
    types: HashMap<TypeId, Place>,
    texts: HashMap<Vec<u8>, Place>,
    /// Where the things of a scene are.
    pub(crate) listed: HashMap<(Part, usize), Place>,
}

impl Builder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Room for an object, filled with zeros.
    pub fn room(&mut self, size: usize) -> Place {
        self.room_in(OBJECTS, size)
    }

    fn room_in(&mut self, section: u32, size: usize) -> Place {
        let data = &mut self.parts[section as usize].0;
        let offset = u32::try_from(data.len()).expect("a section holds less than 4 GiB");
        // Even an empty struct gets a place of its own.
        data.resize(data.len() + size.max(1).next_multiple_of(4), 0);
        Place { section, offset }
    }

    /// How much room the objects take so far.
    pub(crate) fn used(&self) -> usize {
        self.parts[OBJECTS as usize].0.len()
    }

    pub fn bytes(&mut self, at: Place, len: usize) -> &mut [u8] {
        &mut self.parts[at.section as usize].0[at.offset as usize..][..len]
    }

    pub fn put(&mut self, at: Place, bytes: &[u8]) {
        self.bytes(at, bytes.len()).copy_from_slice(bytes);
    }

    pub fn point(&mut self, at: Place, to: Place) {
        let from = at.offset;
        self.parts[at.section as usize].1.push(Pointer { from, to });
    }

    pub(crate) fn target(&self, at: Place) -> Option<Place> {
        let pointers = self.parts[at.section as usize].1.iter().rev();
        pointers.clone().find(|p| p.from == at.offset).map(|p| p.to)
    }

    pub(crate) fn copy_pointer(&mut self, from: Place, to: Place) {
        if let Some(target) = self.target(from) {
            self.point(to, target);
        }
    }

    /// Fills a variant member at `at`.
    pub fn variant(&mut self, types: &Types, at: Place, made: Made) {
        let of = self.of(types, made.of);
        self.point(at, of);
        self.point(after(at, POINTER), made.at);
    }

    pub fn text(&mut self, text: &[u8]) -> Place {
        if let Some(&known) = self.texts.get(text) {
            return known;
        }
        let at = self.room_in(TEXTS, text.len() + 1);
        self.put(at, text);
        self.texts.insert(text.to_vec(), at);
        at
    }

    /// Writes a type and all it refers to, once.
    pub fn of(&mut self, types: &Types, of: TypeId) -> Place {
        let mut left = Vec::new();
        let start = self.reserve(types, of, &mut left);
        while let Some((of, start)) = left.pop() {
            for (i, member) in types.members(of).iter().enumerate() {
                let at = after(start, i * (20 + 3 * POINTER));
                self.put(at, &member.kind.code().to_le_bytes());
                if let Some(name) = &member.name {
                    let name = self.text(name.as_bytes());
                    self.point(after(at, 4), name);
                }
                if let Some(of) = member.of {
                    let of = self.reserve(types, of, &mut left);
                    self.point(after(at, 4 + POINTER), of);
                }
                let [a, b, c] = member.extra;
                for (i, word) in [member.width as u32, a, b, c].into_iter().enumerate() {
                    self.put(after(at, 4 + 2 * POINTER + i * 4), &word.to_le_bytes());
                }
            }
        }
        start
    }

    /// Room for some structs of one of the original's types.
    pub(crate) fn list_of(&mut self, types: &Types, name: &str, count: usize) -> (TypeId, Place) {
        let of = types.named(name);
        let of = of.unwrap_or_else(|| panic!("no type {name}"));
        (of, self.room(count * types.size(of, POINTER)))
    }

    /// Writes a type for these rows.
    pub(crate) fn columns(&mut self, rows: &Rows) -> Place {
        let mut types = Types::new();
        let members = rows.columns.iter().map(|column| Member {
            name: Some(column.name.clone()),
            kind: column.kind,
            of: None,
            width: match column.width {
                1 => 0,
                width => width as i32,
            },
            extra: column.extra,
        });
        let of = types.add(members.collect());
        // Another set of types can use the same number.
        let known = self.types.remove(&of);
        let place = self.of(&types, of);
        self.types.remove(&of);
        self.types.extend(known.map(|known| (of, known)));
        place
    }

    /// Takes in another file for this kind of machine, and gives its root's type and the root.
    pub fn merge(&mut self, file: &File) -> (Place, Place) {
        self.merge_linked(file, &[])
    }

    pub(crate) fn merge_linked(&mut self, file: &File, links: &[Link]) -> (Place, Place) {
        assert_eq!(file.platform, Platform::new(POINTER, false));
        let starts: Vec<_> = file
            .sections
            .iter()
            .map(|s| self.room(s.data.len()))
            .collect();
        let moved = |at: Place| after(starts[at.section as usize], at.offset as usize);
        for (section, &start) in file.sections.iter().zip(&starts) {
            self.put(start, &section.data);
            for pointer in &section.pointers {
                self.point(after(start, pointer.from as usize), moved(pointer.to));
            }
        }
        for link in links {
            if let Some(&to) = self.listed.get(&(link.part, link.place)) {
                self.point(moved(link.from), to);
            }
        }
        (moved(file.root_type), moved(file.root))
    }

    fn reserve(&mut self, types: &Types, of: TypeId, left: &mut Vec<(TypeId, Place)>) -> Place {
        if let Some(&known) = self.types.get(&of) {
            return known;
        }
        let entries = types.members(of).len() + 1;
        let at = self.room_in(TYPES, entries * (20 + 3 * POINTER));
        self.types.insert(of, at);
        left.push((of, at));
        at
    }

    pub fn finish(self, root_type: Place, root: Place) -> File {
        let sections = self.parts.map(|(data, pointers)| Section {
            compression: Compression::None,
            alignment: 4,
            stops: [data.len() as u32; 2],
            data,
            pointers,
            mixed: Vec::new(),
        });
        File {
            platform: Platform::new(POINTER, false),
            version: 7,
            type_tag: 0x8000_0039,
            extra_tags: [0; 4],
            string_database_checksum: 0,
            root_type,
            root,
            sections: sections.into(),
        }
    }
}

pub(crate) fn after(at: Place, by: usize) -> Place {
    Place {
        offset: at.offset + by as u32,
        ..at
    }
}
