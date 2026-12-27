//! Puts everything a file uses in order, in the sections and for the machine one wants.

use std::collections::HashMap;
use std::rc::Rc;

use crate::compression::Compression;
use crate::error::{FileError, damaged};
use crate::extra::Link;
use crate::file::{File, Mixed, Place, Platform, Pointer, Section};
use crate::scene::Part;
use crate::strings::Strings;
use crate::tree::{Kind, Object, Tree, Type, moved};

const VERSION: u32 = 7;

const STANDARD_SECTIONS: usize = 8;
const RIGID_VERTICES: u32 = 1;
const RIGID_INDICES: u32 = 2;
const VERTICES: u32 = 3;
const INDICES: u32 = 4;
const PIXELS: u32 = 5;
const TYPES: u32 = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub platform: Platform,
    /// How each section is packed, and what everything in it starts at a multiple of.
    pub sections: Vec<(Compression, u32)>,
    /// The section for types.
    pub types: u32,
    /// The section for texts, and for objects without another one. Arrays stay with what refers to them.
    pub objects: u32,
    /// Sections for objects and arrays, by where they are now.
    pub chosen: HashMap<Place, u32>,
    /// Leaves everything but texts in the section it is in.
    pub keep: bool,
}

impl Layout {
    /// The sections as they are in this file, with everything staying where it is.
    pub fn of(file: &File) -> Self {
        let sections = file.sections.iter().map(|s| (s.compression, s.alignment));
        Self {
            platform: file.platform,
            sections: sections.collect(),
            types: 0,
            objects: 0,
            chosen: HashMap::new(),
            keep: true,
        }
    }

    /// How exporters lay out a file with a `FileInfo` as its root, so that a game can drop the vertices, indices and
    /// pixels once they are on the graphics card.
    pub fn standard(tree: &Tree) -> Result<Self, FileError> {
        let mut chosen = HashMap::new();
        let mut put = |object: &Object, name: &str, section: u32| -> Result<(), FileError> {
            let list = object.list(name)?;
            if !list.is_empty() {
                chosen.insert(list.place(), section);
            }
            Ok(())
        };
        let root = tree.root()?;
        for mesh in root.list("Meshes")?.iter() {
            let mesh = mesh?;
            let (vertices, indices) = match mesh.list("BoneBindings")?.len() {
                0 | 1 => (RIGID_VERTICES, RIGID_INDICES),
                _ => (VERTICES, INDICES),
            };
            if let Some(topology) = mesh.object("PrimaryTopology")? {
                put(&topology, "Indices", indices)?;
                put(&topology, "Indices16", indices)?;
            }
            if let Some(data) = mesh.object("PrimaryVertexData")? {
                put(&data, "Vertices", vertices)?;
            }
            for morph in mesh.list("MorphTargets")?.iter() {
                if let Some(data) = morph?.object("VertexData")? {
                    put(&data, "Vertices", vertices)?;
                }
            }
        }
        for texture in root.list("Textures")?.iter() {
            for image in texture?.list("Images")?.iter() {
                for level in image?.list("MIPLevels")?.iter() {
                    put(&level?, "PixelBytes", PIXELS)?;
                }
            }
        }
        Ok(Self {
            platform: tree.file().platform,
            sections: vec![(Compression::None, 4); STANDARD_SECTIONS],
            types: TYPES,
            objects: 0,
            chosen,
            keep: false,
        })
    }

    /// Writes the file anew, without what nothing refers to and with only one of each text and type.
    pub fn apply(&self, file: &File) -> Result<File, FileError> {
        let tree = Tree::with_budget(file, usize::MAX);
        self.apply_to(&tree, file.root_type, file.root)
    }

    /// Writes a new file with this object as its root.
    pub fn apply_to(&self, tree: &Tree, of: Place, at: Place) -> Result<File, FileError> {
        Ok(self.lay(tree, of, at, None)?.0)
    }

    /// Leaves out what the scene of this tree has listed, and says where it would be.
    pub(crate) fn lay_apart(
        &self,
        tree: &Tree,
        of: Place,
        at: Place,
    ) -> Result<(File, Vec<Link>), FileError> {
        let mut links = Vec::new();
        let (file, _) = self.work(tree, of, at, None, Some(&mut links))?;
        Ok((file, links))
    }

    /// Also gives the texts in it. With a database, the file only has their numbers there.
    pub(crate) fn lay(
        &self,
        tree: &Tree,
        of: Place,
        at: Place,
        strings: Option<&Strings>,
    ) -> Result<(File, Vec<Vec<u8>>), FileError> {
        self.work(tree, of, at, strings, None)
    }

    fn work(
        &self,
        tree: &Tree,
        of: Place,
        at: Place,
        strings: Option<&Strings>,
        links: Option<&mut Vec<Link>>,
    ) -> Result<(File, Vec<Vec<u8>>), FileError> {
        let file = tree.file();
        let count = self.sections.len();
        let known = |section: u32| (section as usize) < count;
        let chosen = self.chosen.values().copied().all(known);
        let kept = !self.keep || file.sections.len() <= count;
        if !(known(self.types) && known(self.objects) && chosen && kept) {
            return damaged("there are not that many sections");
        }
        let mut job = Job {
            layout: self,
            tree,
            parts: vec![Default::default(); count],
            written: HashMap::new(),
            texts: HashMap::new(),
            numbers: strings.map(Strings::numbers),
            same: HashMap::new(),
            kinds: Vec::new(),
            pointers: vec![Vec::new(); count],
            mixed: vec![Vec::new(); count],
            left: Vec::new(),
            links: links.is_some().then(Vec::new),
        };
        let root = job.run(Step::Object(of, at, None))?;
        let root_type = job.run(Step::Type(of, None))?;
        let (Some(root), Some(root_type)) = (root, root_type) else {
            return damaged("no root");
        };
        let (root, root_type) = (job.place(root), job.place(root_type));
        if let (Some(links), Some(found)) = (links, &job.links) {
            links.extend(found.iter().map(|&(from, (part, place))| Link {
                from: job.place(from),
                part,
                place,
            }));
        }
        let file = File {
            platform: self.platform,
            version: VERSION,
            type_tag: file.type_tag,
            extra_tags: file.extra_tags,
            string_database_checksum: match (strings, tree.has_strings()) {
                (Some(strings), _) => strings.checksum,
                // The texts are in the file now.
                (None, true) => 0,
                (None, false) => file.string_database_checksum,
            },
            root_type,
            root,
            sections: job.sections(),
        };
        Ok((file, job.texts.into_keys().collect()))
    }
}

/// A place in one of the three parts of a section: 32-bit, 16-bit and 8-bit numbers.
#[derive(Clone, Copy, Debug)]
struct Spot {
    section: u32,
    part: usize,
    offset: usize,
}

impl Spot {
    fn after(self, by: usize) -> Self {
        Self {
            offset: self.offset + by,
            ..self
        }
    }
}

/// What comes next, and who needs to know where it ends up.
#[derive(Clone, Copy)]
enum Step {
    /// The type and the object.
    Object(Place, Place, Option<Wanted>),
    /// The type, where they start, how many there are and the section of what refers to them.
    Array(Place, Place, usize, u32, Option<Wanted>),
    Type(Place, Option<Wanted>),
    /// Where the pointer to it is.
    Text(Place, Option<Wanted>),
    /// The type, where the pointers start, how many there are, and the pointer to them.
    References(Place, Place, usize, Spot),
}

#[derive(Clone, Copy)]
enum Wanted {
    By(Spot),
    /// Structs at a spot that need their type to turn the byte order around.
    Mixed(Spot, u32),
}

struct Job<'a> {
    layout: &'a Layout,
    tree: &'a Tree<'a>,
    parts: Vec<[Vec<u8>; 3]>,
    written: HashMap<Place, Spot>,
    texts: HashMap<Vec<u8>, Spot>,
    numbers: Option<HashMap<Option<&'a [u8]>, u64>>,
    /// Which type stands for one that is the same.
    same: HashMap<Place, Place>,
    kinds: Vec<Place>,
    pointers: Vec<Vec<(Spot, Spot)>>,
    mixed: Vec<Vec<(Spot, u32, Spot)>>,
    left: Vec<Step>,
    links: Option<Vec<(Spot, (Part, usize))>>,
}

impl Job<'_> {
    /// Does this step and all that come from it, and gives where it ended up.
    fn run(&mut self, first: Step) -> Result<Option<Spot>, FileError> {
        let place = self.step(first)?;
        while let Some(step) = self.left.pop() {
            self.step(step)?;
        }
        Ok(place)
    }

    fn step(&mut self, step: Step) -> Result<Option<Spot>, FileError> {
        let start = self.left.len();
        let (to, wanted) = match step {
            Step::Object(of, at, wanted) => {
                if let (Some(links), Some(Wanted::By(from))) = (&mut self.links, wanted)
                    && let Some(listed) = self.tree.listed(at)
                {
                    links.push((from, listed));
                    return Ok(None);
                }
                let known = self.written.get(&at).copied();
                let to = match known {
                    Some(known) => known,
                    None => {
                        let section = self.section(at).unwrap_or(self.layout.objects);
                        self.structs(of, at, 1, section)?
                    }
                };
                (to, wanted)
            }
            Step::Array(of, at, count, section, wanted) => {
                let known = self.written.get(&at).copied();
                let to = match known {
                    Some(known) => known,
                    None => {
                        let section = self.section(at).unwrap_or(section);
                        self.structs(of, at, count, section)?
                    }
                };
                (to, wanted)
            }
            Step::Type(of, wanted) => (self.type_at(of)?, wanted),
            Step::Text(at, wanted) => {
                let text = self.tree.text(at)?;
                if let Some(numbers) = &self.numbers {
                    let Some(&number) = numbers.get(&text) else {
                        return damaged("the string database doesn't have all its texts");
                    };
                    self.put_number(wanted, number);
                    return Ok(None);
                }
                let Some(text) = text else {
                    return Ok(None);
                };
                let to = match self.texts.get(text) {
                    Some(&known) => known,
                    None => {
                        let to = self.room(self.layout.objects, 2, &[text, &[0]].concat());
                        self.texts.insert(text.to_vec(), to);
                        to
                    }
                };
                (to, wanted)
            }
            Step::References(of, at, count, by) => {
                let size = self.layout.platform.pointer_size;
                let to = self.room(by.section, 0, &vec![0; count * size]);
                for i in 0..count {
                    let from = moved(at, i * self.tree.file().platform.pointer_size)?;
                    if let Some(target) = self.tree.target(from) {
                        let wanted = Wanted::By(to.after(i * size));
                        self.left.push(Step::Object(of, target, Some(wanted)));
                    }
                }
                (to, Some(Wanted::By(by)))
            }
        };
        self.left[start..].reverse();
        match wanted {
            Some(Wanted::By(from)) => self.pointers[from.section as usize].push((from, to)),
            Some(Wanted::Mixed(at, count)) => {
                self.mixed[at.section as usize].push((at, count, to));
            }
            None => {}
        }
        Ok(Some(to))
    }

    /// Where a pointer would be otherwise.
    fn put_number(&mut self, wanted: Option<Wanted>, number: u64) {
        let Some(Wanted::By(at)) = wanted else {
            return;
        };
        let size = self.layout.platform.pointer_size;
        let part = &mut self.parts[at.section as usize][at.part];
        part[at.offset..][..size].copy_from_slice(&number.to_le_bytes()[..size]);
    }

    fn section(&self, at: Place) -> Option<u32> {
        let kept = self.layout.keep.then_some(at.section);
        self.layout.chosen.get(&at).copied().or(kept)
    }

    fn room(&mut self, section: u32, part: usize, bytes: &[u8]) -> Spot {
        let data = &mut self.parts[section as usize][part];
        let offset = data.len();
        data.extend(bytes);
        let alignment = self.layout.sections[section as usize].1.max(1);
        data.resize(data.len().next_multiple_of(alignment as usize), 0);
        Spot {
            section,
            part,
            offset,
        }
    }

    fn structs(
        &mut self,
        of: Place,
        at: Place,
        count: usize,
        section: u32,
    ) -> Result<Spot, FileError> {
        let structure = self.tree.structure(of)?;
        let units = self.units(&structure)?;
        let part = match units {
            0 | 4 => 0,
            2 => 1,
            _ => 2,
        };
        let size = self.size(&structure)?;
        let Some(total) = size.checked_mul(count) else {
            return damaged("a list is too long");
        };
        let mut data = Vec::new();
        let to = self.room(section, part, &[]);
        self.written.insert(at, to);
        if units.count_ones() > 1 {
            let count = count as u32;
            self.left
                .push(Step::Type(of, Some(Wanted::Mixed(to, count))));
        }
        let same = self.layout.platform.pointer_size == self.tree.file().platform.pointer_size;
        if same && !self.has_pointers(&structure)? {
            data.extend(self.tree.bytes(at, total)?);
        } else {
            data.reserve(total);
            for i in 0..count {
                let from = moved(at, i.saturating_mul(structure.size))?;
                self.members(&structure, from, to, &mut data)?;
            }
        }
        self.room(section, part, &data);
        Ok(to)
    }

    /// Copies one struct to the end of `data`, and leaves the work for its pointers.
    fn members(
        &mut self,
        of: &Type,
        at: Place,
        start: Spot,
        data: &mut Vec<u8>,
    ) -> Result<(), FileError> {
        let pointer = self.tree.file().platform.pointer_size;
        for field in &of.fields {
            let from = moved(at, field.offset)?;
            let to = start.after(data.len());
            let new = self.layout.platform.pointer_size;
            let target = |by| Ok::<_, FileError>(self.tree.target(moved(from, by)?));
            // An empty type stands for nothing.
            let real = |of: Option<Place>| match of {
                Some(of) => Ok(!self.tree.structure(of)?.fields.is_empty()),
                None => Ok(false),
            };
            let count = |by| -> Result<usize, FileError> {
                let bytes = self.tree.bytes(moved(from, by)?, 4)?;
                Ok(u32::from_le_bytes(std::array::from_fn(|i| bytes[i])) as usize)
            };
            let mut room = vec![0; field.kind.size(new)];
            match field.kind {
                Kind::Inline => {
                    let Some(inner) = field.of else {
                        return damaged("a field has no type");
                    };
                    let inner = self.tree.structure(inner)?;
                    for i in 0..field.width {
                        self.members(&inner, moved(from, i * inner.size)?, start, data)?;
                    }
                }
                Kind::Reference => {
                    if let (Some(of), Some(object), true) = (field.of, target(0)?, real(field.of)?)
                    {
                        self.left
                            .push(Step::Object(of, object, Some(Wanted::By(to))));
                    }
                }
                Kind::Array | Kind::References => {
                    let (count, first) = (count(0)?, target(4)?);
                    if let (Some(of), Some(first), true) = (field.of, first, count > 0) {
                        room[..4].copy_from_slice(&(count as u32).to_le_bytes());
                        let by = to.after(4);
                        self.left.push(match field.kind {
                            Kind::Array => {
                                Step::Array(of, first, count, to.section, Some(Wanted::By(by)))
                            }
                            _ => Step::References(of, first, count, by),
                        });
                    }
                }
                Kind::Variant => {
                    if let (Some(of), Some(object)) = (target(0)?, target(pointer)?) {
                        self.left.push(Step::Type(of, Some(Wanted::By(to))));
                        if real(Some(of))? {
                            let by = Wanted::By(to.after(new));
                            self.left.push(Step::Object(of, object, Some(by)));
                        }
                    }
                }
                Kind::VariantArray => {
                    let (count, first) = (count(pointer)?, target(pointer + 4)?);
                    if let (Some(of), Some(first), true) = (target(0)?, first, count > 0)
                        && real(Some(of))?
                    {
                        room[new..][..4].copy_from_slice(&(count as u32).to_le_bytes());
                        self.left.push(Step::Type(of, Some(Wanted::By(to))));
                        let by = Wanted::By(to.after(new + 4));
                        self.left
                            .push(Step::Array(of, first, count, to.section, Some(by)));
                    }
                }
                Kind::Text => self.left.push(Step::Text(from, Some(Wanted::By(to)))),
                Kind::Empty => {}
                _ => room = self.tree.bytes(from, field.size)?.to_vec(),
            }
            if field.kind != Kind::Inline {
                data.extend(room);
            }
        }
        Ok(())
    }

    fn type_at(&mut self, of: Place) -> Result<Spot, FileError> {
        let of = self.standing_for(of)?;
        if let Some(&known) = self.written.get(&of) {
            return Ok(known);
        }
        let structure = self.tree.structure(of)?;
        let pointer = self.layout.platform.pointer_size;
        let entry = 20 + 3 * pointer;
        let mut data = vec![0; (structure.fields.len() + 1) * entry];
        let section = self.section(of).unwrap_or(self.layout.types);
        let to = self.room(section, 0, &data);
        self.written.insert(of, to);
        let old = 20 + 3 * self.tree.file().platform.pointer_size;
        for (i, field) in structure.fields.iter().enumerate() {
            let row = &mut data[i * entry..];
            row[..4].copy_from_slice(&field.kind.code().to_le_bytes());
            let [a, b, c] = field.extra;
            let numbers = [field.array_width as u32, a, b, c];
            row[4 + 2 * pointer..][..16]
                .copy_from_slice(numbers.map(u32::to_le_bytes).as_flattened());
            let at = to.after(i * entry);
            let name = moved(of, i * old + 4)?;
            self.left
                .push(Step::Text(name, Some(Wanted::By(at.after(4)))));
            let refers = [Kind::Inline, Kind::Reference, Kind::Array, Kind::References];
            if let (Some(inner), true) = (field.of, refers.contains(&field.kind)) {
                let by = Wanted::By(at.after(4 + pointer));
                self.left.push(Step::Type(inner, Some(by)));
            }
        }
        self.parts[section as usize][0][to.offset..][..data.len()].copy_from_slice(&data);
        Ok(to)
    }

    fn standing_for(&mut self, of: Place) -> Result<Place, FileError> {
        if let Some(&known) = self.same.get(&of) {
            return Ok(known);
        }
        let mut found = of;
        for &other in &self.kinds {
            if self.equal(of, other, &mut Vec::new())? {
                found = other;
                break;
            }
        }
        if found == of {
            self.kinds.push(of);
        }
        self.same.insert(of, found);
        Ok(found)
    }

    /// `seen` are pairs that are being compared already.
    fn equal(&self, a: Place, b: Place, seen: &mut Vec<(Place, Place)>) -> Result<bool, FileError> {
        if a == b || seen.contains(&(a, b)) || seen.contains(&(b, a)) {
            return Ok(true);
        }
        let (one, other) = (self.tree.structure(a)?, self.tree.structure(b)?);
        let alike = one.fields.len() == other.fields.len()
            && one.fields.iter().zip(&other.fields).all(|(a, b)| {
                (&a.name, a.kind, a.array_width) == (&b.name, b.kind, b.array_width)
                    && a.of.is_some() == b.of.is_some()
            });
        if !alike {
            return Ok(false);
        }
        seen.push((a, b));
        for (a, b) in one.fields.iter().zip(&other.fields) {
            if let (Some(a), Some(b)) = (a.of, b.of)
                && !self.equal(a, b, seen)?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn size(&self, of: &Rc<Type>) -> Result<usize, FileError> {
        let mut size = 0;
        for field in &of.fields {
            let one = match (field.kind, field.of) {
                (Kind::Inline, Some(inner)) => self.size(&self.tree.structure(inner)?)?,
                (kind, _) => kind.size(self.layout.platform.pointer_size),
            };
            size += one * field.width;
        }
        Ok(size)
    }

    /// The sizes of all numbers, or-ed.
    fn units(&self, of: &Rc<Type>) -> Result<usize, FileError> {
        let mut units = 0;
        for field in &of.fields {
            units |= match (field.kind, field.of) {
                (Kind::Inline, Some(inner)) => self.units(&self.tree.structure(inner)?)?,
                (Kind::Reference | Kind::Variant | Kind::Empty | Kind::Inline, _) => 0,
                (kind, _) => kind.number_size().unwrap_or(4),
            };
        }
        Ok(units)
    }

    fn has_pointers(&self, of: &Rc<Type>) -> Result<bool, FileError> {
        for field in &of.fields {
            let found = match (field.kind, field.of) {
                (Kind::Inline, Some(inner)) => self.has_pointers(&self.tree.structure(inner)?)?,
                (kind, _) => kind.refers(),
            };
            if found {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn place(&self, spot: Spot) -> Place {
        let before = &self.parts[spot.section as usize][..spot.part];
        let before: usize = before.iter().map(Vec::len).sum();
        Place {
            section: spot.section,
            offset: (before + spot.offset) as u32,
        }
    }

    fn sections(&self) -> Vec<Section> {
        let packings = self.layout.sections.iter();
        let sections = packings.enumerate().map(|(i, &(compression, alignment))| {
            let pointers = self.pointers[i].iter().map(|&(from, to)| Pointer {
                from: self.place(from).offset,
                to: self.place(to),
            });
            let mut pointers: Vec<_> = pointers.collect();
            pointers.sort_by_key(|pointer| pointer.from);
            let mixed = self.mixed[i].iter().map(|&(at, count, of)| Mixed {
                count,
                offset: self.place(at).offset,
                of: self.place(of),
            });
            let parts = &self.parts[i];
            Section {
                compression,
                alignment,
                stops: [parts[0].len(), parts[0].len() + parts[1].len()].map(|stop| stop as u32),
                data: parts.concat(),
                pointers,
                mixed: mixed.collect(),
            }
        });
        sections.collect()
    }
}
