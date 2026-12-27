//! Descriptions of structs that don't belong to a file.

use std::collections::{HashMap, HashSet};

use crate::error::FileError;
use crate::file::Place;
use crate::tree::{Kind, Tree};

mod standard;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TypeId(usize);

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub name: Option<String>,
    pub kind: Kind,
    /// What it contains or refers to.
    pub of: Option<TypeId>,
    /// How many follow one another. 0 also means one.
    pub width: i32,
    pub extra: [u32; 3],
}

/// The sizes of the numbers in a struct. Only one size, or none, makes it easy to turn the byte order around.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Units(pub u32);

impl Units {
    pub fn mixed(self) -> bool {
        self.0.count_ones() > 1
    }
}

const IDENTITY: [f32; 17] = [
    0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0,
];

const FIRST_NUMBER: u32 = 0x10001;

/// The original's list of types by number. Two numbers are not in use.
const NUMBERED: [&str; 32] = [
    "Animation",
    "ArtToolInfo",
    "Curve2",
    "ExporterInfo",
    "MaterialMap",
    "Material",
    "BoneBinding",
    "MaterialBinding",
    "MorphTarget",
    "Mesh",
    "ModelMeshBinding",
    "Model",
    "PeriodicLoop",
    "PixelLayout",
    "",
    "",
    "Bone",
    "Skeleton",
    "String",
    "TextureMIPLevel",
    "TextureImage",
    "Texture",
    "VectorTrack",
    "TransformTrack",
    "TextTrackEntry",
    "TextTrack",
    "TrackGroup",
    "TriMaterialGroup",
    "TriAnnotationSet",
    "TriTopology",
    "VertexAnnotationSet",
    "VertexData",
];

/// A set of types, which may refer to each other.
#[derive(Clone, Debug, Default)]
pub struct Types {
    all: Vec<Vec<Member>>,
    names: HashMap<&'static str, TypeId>,
}

impl Types {
    pub fn new() -> Self {
        Self::default()
    }

    /// The types that the original comes with, except those of vertices.
    pub fn standard() -> Self {
        let ids = (0..).map(TypeId);
        let names: HashMap<_, _> = standard::TYPES.iter().map(|t| t.0).zip(ids).collect();
        let all = standard::TYPES.iter().map(|(_, rows)| {
            let members = rows.iter().map(|row| Member {
                name: Some(row.name.to_string()),
                kind: row.kind,
                of: row.of.map(|of| names[of]),
                width: row.width,
                extra: [0; 3],
            });
            members.collect()
        });
        Self {
            all: all.collect(),
            names,
        }
    }

    /// One of the original's types, such as `FileInfo` or `Real32`.
    pub fn named(&self, name: &str) -> Option<TypeId> {
        self.names.get(name).copied()
    }

    pub fn ids(&self) -> impl Iterator<Item = TypeId> + use<> {
        (0..self.all.len()).map(TypeId)
    }

    pub fn members(&self, of: TypeId) -> &[Member] {
        &self.all[of.0]
    }

    pub fn add(&mut self, members: Vec<Member>) -> TypeId {
        self.all.push(members);
        TypeId(self.all.len() - 1)
    }

    /// Adds the vertex type with this name. Each letter is a part, and each digit says how many numbers it has:
    /// `P`osition, bone `W`eights, `N`ormal, tan`G`ent, `B`inormal, `T`exture coordinates.
    pub fn add_vertex(&mut self, name: &str) -> Option<TypeId> {
        let split = name.find(|c: char| c.is_ascii_digit())?;
        let (parts, widths) = name.split_at(split);
        if parts.len() != widths.len() {
            return None;
        }
        let mut members = Vec::new();
        for (part, width) in parts.chars().zip(widths.chars()) {
            let width = width.to_digit(10)? as i32;
            let mut push = |name: &str, kind| {
                members.push(Member {
                    name: Some(name.to_string()),
                    kind,
                    of: None,
                    width,
                    extra: [0; 3],
                })
            };
            match part {
                'P' => push("Position", Kind::F32),
                'W' if width == 1 => push("BoneIndices", Kind::U32),
                'W' => {
                    push("BoneWeights", Kind::UnitU8);
                    push("BoneIndices", Kind::U8);
                }
                'N' => push("Normal", Kind::F32),
                'G' => push("Tangent", Kind::F32),
                'B' => push("Binormal", Kind::F32),
                'T' => push("TextureCoordinates0", Kind::F32),
                _ => return None,
            }
        }
        Some(self.add(members))
    }

    /// Adds the type at `at` in a file and all it refers to. `known` remembers what came from the same file.
    pub fn import(
        &mut self,
        tree: &Tree,
        at: Place,
        known: &mut HashMap<Place, TypeId>,
    ) -> Result<TypeId, FileError> {
        let mut left = Vec::new();
        let root = self.reserve(at, known, &mut left);
        while let Some((at, id)) = left.pop() {
            let structure = tree.structure(at)?;
            let members = structure.fields.iter().map(|field| Member {
                name: field.name.clone(),
                kind: field.kind,
                of: field.of.map(|of| self.reserve(of, known, &mut left)),
                width: field.array_width,
                extra: field.extra,
            });
            self.all[id.0] = members.collect();
        }
        Ok(root)
    }

    fn reserve(
        &mut self,
        at: Place,
        known: &mut HashMap<Place, TypeId>,
        left: &mut Vec<(Place, TypeId)>,
    ) -> TypeId {
        *known.entry(at).or_insert_with(|| {
            let id = self.add(Vec::new());
            left.push((at, id));
            id
        })
    }

    /// The type with this number in the original's list.
    pub fn numbered(&self, number: u32) -> Option<TypeId> {
        let place = number.checked_sub(FIRST_NUMBER)? as usize;
        self.named(NUMBERED.get(place)?)
    }

    /// Finds a member by its name, and how far into the struct it is.
    pub fn find(&self, of: TypeId, name: &str, pointer: usize) -> Option<(&Member, usize)> {
        let mut at = 0;
        for member in self.members(of) {
            if member.is_named(name) {
                return Some((member, at));
            }
            at += self.member_size(member, pointer);
        }
        None
    }

    /// Takes a member out of a type and out of a struct of it.
    pub fn remove(&mut self, of: TypeId, data: &mut Vec<u8>, name: &str, pointer: usize) -> bool {
        let Some((member, at)) = self.find(of, name, pointer) else {
            return false;
        };
        let end = at + self.member_size(member, pointer);
        if end > data.len() {
            return false;
        }
        data.drain(at..end);
        let place = self.members(of).iter().position(|m| m.is_named(name));
        place.map(|place| self.all[of.0].remove(place)).is_some()
    }

    /// A struct with nothing in it: all zero, except transforms, which leave things in their place.
    pub fn empty(&self, of: TypeId, pointer: usize) -> Vec<u8> {
        let mut data = Vec::new();
        for member in self.members(of) {
            for _ in 0..member.count() {
                match (member.kind, member.of) {
                    (Kind::Inline, Some(of)) => data.extend(self.empty(of, pointer)),
                    (Kind::Transform, _) => {
                        data.extend(IDENTITY.iter().flat_map(|v| v.to_le_bytes()))
                    }
                    (kind, _) => data.extend(vec![0; kind.size(pointer)]),
                }
            }
        }
        data
    }

    /// Turns the byte order around in all structs in `data`. Pointers stay as they are, except in lists.
    pub fn reverse(&self, of: TypeId, data: &mut [u8], pointer: usize) {
        let size = self.size(of, pointer);
        if size == 0 {
            return;
        }
        for item in data.chunks_exact_mut(size) {
            let mut rest = item;
            for member in self.members(of) {
                let (own, others) = rest.split_at_mut(self.member_size(member, pointer));
                rest = others;
                match (member.kind, member.of, self.member_units(member)) {
                    (Kind::Inline, Some(of), _) => self.reverse(of, own, pointer),
                    (_, _, Units(unit @ (2 | 4))) => {
                        let units = own.chunks_exact_mut(unit as usize);
                        units.for_each(|unit| unit.reverse());
                    }
                    _ => {}
                }
            }
        }
    }

    /// The size of one, without the width. `pointer` is the size of a pointer.
    pub fn unit_size(&self, member: &Member, pointer: usize) -> usize {
        match (member.kind, member.of) {
            (Kind::Inline, of) => of.map_or(0, |of| self.size(of, pointer)),
            (kind, _) => kind.size(pointer),
        }
    }

    pub fn member_size(&self, member: &Member, pointer: usize) -> usize {
        self.unit_size(member, pointer) * member.count()
    }

    pub fn size(&self, of: TypeId, pointer: usize) -> usize {
        let members = self.members(of).iter();
        members.map(|m| self.member_size(m, pointer)).sum()
    }

    pub fn units(&self, of: TypeId) -> Units {
        let units = self.members(of).iter().map(|m| self.member_units(m).0);
        Units(units.fold(0, |all, one| all | one))
    }

    pub fn member_units(&self, member: &Member) -> Units {
        match member.kind {
            Kind::Inline => member.of.map_or(Units(0), |of| self.units(of)),
            // Pointers are written on their own.
            Kind::Reference | Kind::Variant | Kind::Empty => Units(0),
            kind => Units(kind.number_size().unwrap_or(4) as u32),
        }
    }

    pub fn has_pointers(&self, of: TypeId) -> bool {
        let mut members = self.members(of).iter();
        members.any(|member| self.member_has_pointers(member))
    }

    pub fn member_has_pointers(&self, member: &Member) -> bool {
        match member.kind {
            Kind::Inline => member.of.is_some_and(|of| self.has_pointers(of)),
            Kind::Reference | Kind::Array | Kind::References => member.of.is_some(),
            Kind::Variant | Kind::VariantArray | Kind::Text => true,
            _ => false,
        }
    }

    /// Whether structs of both types look the same, and with `names` also have the same names.
    pub fn same(&self, a: TypeId, b: TypeId, names: bool) -> bool {
        self.same_without(a, b, names, None)
    }

    /// Like `same`, but never when `b` contains or refers to `without`.
    pub(crate) fn same_without(
        &self,
        a: TypeId,
        b: TypeId,
        names: bool,
        without: Option<TypeId>,
    ) -> bool {
        let mut seen = HashSet::new();
        self.compare(Some(a), Some(b), names, without, &mut seen)
    }

    fn compare(
        &self,
        a: Option<TypeId>,
        b: Option<TypeId>,
        names: bool,
        without: Option<TypeId>,
        seen: &mut HashSet<(TypeId, TypeId)>,
    ) -> bool {
        let mut left = vec![(a, b)];
        while let Some(pair) = left.pop() {
            if pair.1.is_some() && pair.1 == without {
                return false;
            }
            let (a, b) = match pair {
                (a, b) if a == b => continue,
                (Some(a), Some(b)) => (a, b),
                _ => return false,
            };
            if seen.contains(&(b, a)) || !seen.insert((a, b)) {
                continue;
            }
            let (a, b) = (self.members(a), self.members(b));
            if a.len() != b.len() {
                return false;
            }
            for (a, b) in a.iter().zip(b) {
                if (a.kind, a.width) != (b.kind, b.width) || (names && a.name != b.name) {
                    return false;
                }
                left.push((a.of, b.of));
            }
        }
        true
    }

    /// Whether `whole` starts with the members of `start`, whatever their names. Returns how many there are.
    /// With `partly` it is enough that they agree until one of them ends.
    pub fn begins_with(&self, whole: TypeId, start: TypeId, partly: bool) -> Option<usize> {
        let (whole, start) = (self.members(whole), self.members(start));
        for (a, b) in whole.iter().zip(start) {
            let mut seen = HashSet::new();
            let alike = (a.kind, a.width) == (b.kind, b.width);
            if !alike || !self.compare(a.of, b.of, false, None, &mut seen) {
                return None;
            }
        }
        (partly || start.len() <= whole.len()).then_some(whole.len().min(start.len()))
    }
}

impl Member {
    pub fn is_named(&self, name: &str) -> bool {
        let own = self.name.as_deref();
        own.is_some_and(|own| own.eq_ignore_ascii_case(name))
    }

    /// How many follow one another.
    pub fn count(&self) -> usize {
        match usize::try_from(self.width) {
            Ok(0) => 1,
            _ if self.kind.refers() => 1,
            Ok(width) => width,
            Err(_) => 0,
        }
    }
}
