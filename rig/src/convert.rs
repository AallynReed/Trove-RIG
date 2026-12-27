//! Turns structs of one type into another by the names of their members. This is how files from other versions are read.

use std::array;
use std::collections::HashMap;
use std::rc::Rc;

use crate::build::{Builder, POINTER, after};
use crate::compression::Compression;
use crate::error::{FileError, damaged};
use crate::file::{File, Place, Platform, Section};
use crate::tree::{Kind, Tree, half, moved};
use crate::types::{Member, TypeId, Types};

/// The kinds of curves, in the order of their format numbers.
const CURVES: [&str; 19] = [
    "CurveDataDaKeyframes32f",
    "CurveDataDaK32fC32f",
    "CurveDataDaIdentity",
    "CurveDataDaConstant32f",
    "CurveDataD3Constant32f",
    "CurveDataD4Constant32f",
    "CurveDataDaK16uC16u",
    "CurveDataDaK8uC8u",
    "CurveDataD4nK16uC15u",
    "CurveDataD4nK8uC7u",
    "CurveDataD3K16uC16u",
    "CurveDataD3K8uC8u",
    "CurveDataD9I1K16uC16u",
    "CurveDataD9I3K16uC16u",
    "CurveDataD9I1K8uC8u",
    "CurveDataD9I3K8uC8u",
    "CurveDataD3I1K32fC32f",
    "CurveDataD3I1K16uC16u",
    "CurveDataD3I1K8uC8u",
];

/// How deep to look for listed things in a type.
const MOST_NESTING: usize = 6;

/// The root of a file as one of the `standard` types, with everything it refers to.
///
/// Members are found by name. Those that `target` doesn't have are left out, and new ones are empty.
pub fn convert(tree: &Tree, standard: &Types, target: TypeId) -> Result<File, FileError> {
    convert_replacing(tree, standard, target, None)
}

/// Like `convert`, but what variants refer to is only there once if the root lists it too. The original makes copies.
pub(crate) fn convert_sharing(
    tree: &Tree,
    standard: &Types,
    target: TypeId,
) -> Result<File, FileError> {
    convert_all(tree, standard, target, None, true)
}

/// Says which type a variant's object should have instead of the one it has, if any.
pub type Replace<'a> = &'a dyn Fn(&Types, TypeId) -> Option<TypeId>;

/// Like `convert`, and also converts what variant members refer to where `replace` asks for it.
pub fn convert_replacing(
    tree: &Tree,
    standard: &Types,
    target: TypeId,
    replace: Option<Replace>,
) -> Result<File, FileError> {
    convert_all(tree, standard, target, replace, false)
}

fn convert_all(
    tree: &Tree,
    standard: &Types,
    target: TypeId,
    replace: Option<Replace>,
    share: bool,
) -> Result<File, FileError> {
    let mut types = standard.clone();
    let mut known = HashMap::new();
    let source = types.import(tree, tree.file().root_type, &mut known)?;
    let mut job = Job::new(tree, &types, known);
    job.replace = replace;
    if share {
        let old = job.types.members(source).iter();
        let lists = old.filter(|member| member.kind == Kind::References);
        let pairs = lists.filter_map(|own| {
            let mut new = job.types.members(target).iter();
            own.of.zip(new.find(|new| alike(own, new))?.of)
        });
        job.newer = pairs.collect();
    }
    let root = job.object(source, tree.file().root, target, Match::Names)?;
    while let Some(copy) = job.left.pop() {
        job.fill(copy)?;
    }
    for (curve, format) in std::mem::take(&mut job.formats) {
        job.out.put(curve, &[format]);
    }
    let root_type = job.out.of(&job.types, target);
    Ok(job.out.finish(root_type, root))
}

/// One struct on its own, with 64-bit pointers. What they lead to is lost.
pub fn convert_struct(
    types: &Types,
    source: TypeId,
    data: &[u8],
    target: TypeId,
) -> Result<Vec<u8>, FileError> {
    one_struct(types, source, data, target, None, None)
}

/// Gets the two members, the old bytes and the room for the new ones. Returns whether it has taken care of them.
pub type Handler<'a> = &'a mut dyn FnMut(&Member, &[u8], &Member, &mut [u8]) -> bool;

/// Like `convert_struct`, but asks `handler` first about each member that isn't a struct itself.
pub fn convert_struct_with(
    types: &Types,
    source: TypeId,
    data: &[u8],
    target: TypeId,
    handler: Handler,
) -> Result<Vec<u8>, FileError> {
    one_struct(types, source, data, target, None, Some(handler))
}

/// Puts the members that both have into `onto`, and leaves its others alone. Pointers become empty.
pub fn merge_struct(
    types: &Types,
    source: TypeId,
    data: &[u8],
    target: TypeId,
    onto: &mut [u8],
    handler: Option<Handler>,
) -> Result<(), FileError> {
    if onto.len() < types.size(target, POINTER) {
        return damaged("the struct to merge into is too short");
    }
    let merged = one_struct(types, source, data, target, Some(onto), handler)?;
    onto[..merged.len()].copy_from_slice(&merged);
    Ok(())
}

fn one_struct(
    types: &Types,
    source: TypeId,
    data: &[u8],
    target: TypeId,
    onto: Option<&[u8]>,
    handler: Option<Handler>,
) -> Result<Vec<u8>, FileError> {
    let place = Place::default();
    let file = File {
        platform: Platform::new(POINTER, false),
        version: 7,
        type_tag: 0,
        extra_tags: [0; 4],
        string_database_checksum: 0,
        root_type: place,
        root: place,
        sections: vec![Section {
            compression: Compression::None,
            alignment: 4,
            stops: [0; 2],
            data: data.to_vec(),
            pointers: Vec::new(),
            mixed: Vec::new(),
        }],
    };
    let tree = Tree::new(&file);
    let mut job = Job::new(&tree, types, HashMap::new());
    job.handler = handler;
    let size = types.size(target, POINTER);
    let to = job.out.room(size);
    let by = match onto {
        Some(onto) => {
            job.out.put(to, &onto[..size]);
            Match::Merge
        }
        None => Match::Names,
    };
    job.fill(Copy {
        source,
        from: place,
        target,
        to,
        by,
    })?;
    Ok(job.out.bytes(to, size).to_vec())
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Match {
    Names,
    /// By names too, but what isn't found stays as it is.
    Merge,
    /// Both types look the same, so each member belongs to the one in the same place.
    Order,
    /// The same, and variants keep their types.
    Kept,
}

/// A struct in the source, and where it goes.
struct Copy {
    source: TypeId,
    from: Place,
    target: TypeId,
    to: Place,
    by: Match,
}

struct Job<'a, 'b> {
    tree: &'a Tree<'a>,
    /// Curves are always converted, because they can hide an old one.
    curve: Option<TypeId>,
    types: Types,
    known: HashMap<Place, TypeId>,
    out: Builder,
    done: HashMap<(Place, TypeId, Match, usize), Place>,
    left: Vec<Copy>,
    layouts: HashMap<(TypeId, usize), Layout>,
    pointers: HashMap<TypeId, bool>,
    /// Written last, over what the source has.
    formats: Vec<(Place, u8)>,
    /// The type and object of each variant, by where it is.
    variants: HashMap<Place, (TypeId, Place)>,
    replace: Option<Replace<'b>>,
    /// The types of what the root lists, and what they become in variants.
    newer: Vec<(TypeId, TypeId)>,
    renewed: HashMap<TypeId, TypeId>,
    handler: Option<Handler<'b>>,
}

type Layout = Rc<[(Member, usize)]>;

impl<'a> Job<'a, '_> {
    fn new(tree: &'a Tree<'a>, types: &Types, known: HashMap<Place, TypeId>) -> Self {
        Self {
            tree,
            curve: types.named("Curve2"),
            types: types.clone(),
            known,
            out: Builder::new(),
            done: HashMap::new(),
            left: Vec::new(),
            layouts: HashMap::new(),
            pointers: HashMap::new(),
            formats: Vec::new(),
            variants: HashMap::new(),
            replace: None,
            newer: Vec::new(),
            renewed: HashMap::new(),
            handler: None,
        }
    }

    fn object(
        &mut self,
        source: TypeId,
        from: Place,
        target: TypeId,
        by: Match,
    ) -> Result<Place, FileError> {
        self.array(source, from, target, by, 1)
    }

    fn array(
        &mut self,
        source: TypeId,
        from: Place,
        target: TypeId,
        by: Match,
        count: usize,
    ) -> Result<Place, FileError> {
        if let Some(&known) = self.done.get(&(from, target, by, count)) {
            return Ok(known);
        }
        let old = self.size(source, self.pointer());
        let new = self.size(target, POINTER);
        // Makes sure that the source has them before there is room for them.
        let bytes = self.tree.bytes(from, old.saturating_mul(count))?;
        let size = new.saturating_mul(count);
        self.tree.charge(size.saturating_add(count))?;
        if size.saturating_add(self.out.used()) > i32::MAX as usize {
            return damaged("it is too large to convert");
        }
        let to = self.out.room(new * count);
        self.done.insert((from, target, by, count), to);
        if matches!(by, Match::Order | Match::Kept) && old == new && !self.has_pointers(source) {
            self.out.put(to, bytes);
            return Ok(to);
        }
        for i in 0..count {
            self.left.push(Copy {
                source,
                from: moved(from, i * old)?,
                target,
                to: after(to, i * new),
                by,
            });
        }
        Ok(to)
    }

    /// The type with everything in it that the root lists in its new form.
    fn newer_type(&mut self, of: TypeId, depth: usize) -> TypeId {
        if self.newer.is_empty() || depth > MOST_NESTING {
            return of;
        }
        if let Some(&known) = self.renewed.get(&of) {
            return known;
        }
        // A type that refers to itself stays as it is in there.
        self.renewed.insert(of, of);
        let mut members = self.types.members(of).to_vec();
        let mut changed = false;
        for member in &mut members {
            let Some(inner) = member.of else { continue };
            let refers = matches!(member.kind, Kind::Reference | Kind::References);
            // A file can have the same type more than once.
            let mut listed = self.newer.iter();
            let listed = listed.find(|(old, _)| self.types.same(*old, inner, true));
            let new = match listed {
                Some(&(_, new)) if refers => new,
                Some(_) => inner,
                None => self.newer_type(inner, depth + 1),
            };
            changed |= new != inner;
            member.of = Some(new);
        }
        let new = match changed {
            true => self.types.add(members),
            false => of,
        };
        self.renewed.insert(of, new);
        new
    }

    fn pointer(&self) -> usize {
        self.tree.file().platform.pointer_size
    }

    fn fill(&mut self, copy: Copy) -> Result<(), FileError> {
        let old = self.layout(copy.source, self.pointer());
        let new = self.layout(copy.target, POINTER);
        self.tree.charge(new.len() + 1)?;
        for (i, (member, to)) in new.iter().enumerate() {
            let to = after(copy.to, *to);
            let found = match copy.by {
                Match::Order | Match::Kept => old.get(i),
                Match::Names | Match::Merge => old.iter().find(|(own, _)| alike(own, member)),
            };
            if copy.by == Match::Names {
                self.clear(member, to);
            }
            match found {
                Some((own, from)) => {
                    self.member(own, moved(copy.from, *from)?, member, to, copy.by)?
                }
                None if self.is_curve(&new[i..]) => self.old_curve(copy.source, copy.from, to)?,
                None => {}
            }
        }
        if copy.by == Match::Names && self.is_curve(&new) {
            self.set_format(copy.to);
        }
        Ok(())
    }

    fn layout(&mut self, of: TypeId, pointer: usize) -> Layout {
        if let Some(known) = self.layouts.get(&(of, pointer)) {
            return known.clone();
        }
        let mut at = 0;
        let members = self.types.members(of).to_vec().into_iter().map(|member| {
            let start = at;
            at += self.unit_size(&member, pointer) * member.count();
            (member, start)
        });
        let layout: Layout = members.collect();
        self.layouts.insert((of, pointer), layout.clone());
        layout
    }

    // These go through the layouts, so that no struct is measured twice.
    fn size(&mut self, of: TypeId, pointer: usize) -> usize {
        let layout = self.layout(of, pointer);
        layout.last().map_or(0, |(last, at)| {
            at + self.unit_size(last, pointer) * last.count()
        })
    }

    fn unit_size(&mut self, member: &Member, pointer: usize) -> usize {
        match (member.kind, member.of) {
            (Kind::Inline, of) => of.map_or(0, |of| self.size(of, pointer)),
            (kind, _) => kind.size(pointer),
        }
    }

    fn has_pointers(&mut self, of: TypeId) -> bool {
        if let Some(&known) = self.pointers.get(&of) {
            return known;
        }
        let found =
            self.layout(of, POINTER)
                .iter()
                .any(|(member, _)| match (member.kind, member.of) {
                    (Kind::Inline, Some(of)) => self.has_pointers(of),
                    _ => self.types.member_has_pointers(member),
                });
        self.pointers.insert(of, found);
        found
    }

    /// Everything is empty at 0, except a transform, which has to leave things in their place.
    fn clear(&mut self, member: &Member, to: Place) {
        let size = self.unit_size(member, POINTER);
        for i in 0..member.count() {
            let to = after(to, i * size);
            match (member.kind, member.of) {
                (Kind::Transform, _) => {
                    for one in [7, 8, 12, 16] {
                        self.out.put(after(to, one * 4), &1f32.to_le_bytes());
                    }
                }
                (Kind::Inline, Some(of)) => {
                    for (inner, at) in self.layout(of, POINTER).iter() {
                        self.clear(inner, after(to, *at));
                    }
                }
                _ => {}
            }
        }
    }

    fn member(
        &mut self,
        own: &Member,
        from: Place,
        member: &Member,
        to: Place,
        by: Match,
    ) -> Result<(), FileError> {
        let width = own.count().min(member.count());
        let old = self.unit_size(own, self.pointer());
        let new = self.unit_size(member, POINTER);
        if let Some(handler) = &mut self.handler
            && own.kind != Kind::Inline
        {
            let bytes = self.tree.bytes(from, old * own.count())?;
            let room = self.out.bytes(to, new * member.count());
            if handler(own, bytes, member, room) {
                return Ok(());
            }
        }
        match (own.kind, member.kind) {
            (Kind::Inline, Kind::Inline) => {
                let (Some(source), Some(target)) = (own.of, member.of) else {
                    return Ok(());
                };
                for i in 0..width {
                    self.fill(Copy {
                        source,
                        from: moved(from, i * old)?,
                        target,
                        to: after(to, i * new),
                        by,
                    })?;
                }
            }
            (Kind::Inline, _) | (_, Kind::Inline) => {}
            (a, b) if a == b && a.refers() => self.follow(own, from, member, to, by)?,
            (a, b) if a == b => {
                let bytes = self.tree.bytes(from, old * width)?;
                self.out.put(to, bytes);
            }
            (_, Kind::Text) => {
                if let Some(text) = self.number_text(own.kind, from)? {
                    let text = self.out.text(&text);
                    self.out.point(to, text);
                }
            }
            (_, kind) if kind.number_size().is_some() => {
                for i in 0..width {
                    let number = self.number(own.kind, moved(from, i * old)?)?;
                    self.out.put(after(to, i * new), &number.store(kind)[..new]);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Copies a pointer of the same kind and what it leads to.
    fn follow(
        &mut self,
        own: &Member,
        from: Place,
        member: &Member,
        to: Place,
        outer: Match,
    ) -> Result<(), FileError> {
        let pointer = self.pointer();
        let kept = own.kind == Kind::VariantArray || outer == Match::Kept;
        let (of, mut from, mut to) = match own.kind {
            Kind::Text => {
                if let Some(text) = self.tree.text(from)? {
                    let text = self.out.text(text);
                    self.out.point(to, text);
                }
                return Ok(());
            }
            Kind::Empty => return Ok(()),
            Kind::Variant | Kind::VariantArray => {
                let of = match self.tree.target(from) {
                    Some(of) => {
                        let of = self.types.import(self.tree, of, &mut self.known)?;
                        let full = self.tree.target(moved(from, pointer)?).is_some();
                        let other = match self.replace {
                            Some(replace) if full && !kept => replace(&self.types, of),
                            _ => None,
                        };
                        let new = match other {
                            Some(new) if !self.types.same(of, new, true) => new,
                            _ => self.newer_type(of, 0),
                        };
                        let at = self.out.of(&self.types, new);
                        self.out.point(to, at);
                        Some((of, new))
                    }
                    None => None,
                };
                (of, moved(from, pointer)?, after(to, POINTER))
            }
            _ => (own.of.zip(member.of), from, to),
        };
        let mut count = 1;
        if !matches!(own.kind, Kind::Reference | Kind::Variant) {
            let bytes = self.tree.bytes(from, 4)?;
            self.out.put(to, bytes);
            count = u32::from_le_bytes(array::from_fn(|i| bytes[i])) as usize;
            (from, to) = (moved(from, 4)?, after(to, 4));
        }
        let (Some((source, target)), Some(at)) = (of, self.tree.target(from)) else {
            return Ok(());
        };
        if count == 0 {
            return Ok(());
        }
        let variant = matches!(own.kind, Kind::Variant | Kind::VariantArray);
        let by = match source == target {
            true if kept => Match::Kept,
            true => Match::Order,
            false if variant => Match::Names,
            false => match self.types.same_without(source, target, false, self.curve) {
                true if kept => Match::Kept,
                // With replacing, the original goes by the names in lists.
                true if self.replace.is_none() || own.kind == Kind::Reference => Match::Order,
                _ => Match::Names,
            },
        };
        if own.kind != Kind::References {
            let data = self.array(source, at, target, by, count)?;
            self.out.point(to, data);
            if own.kind == Kind::Variant && self.curve.is_some() {
                let start = Place {
                    offset: to.offset - POINTER as u32,
                    ..to
                };
                self.variants.insert(start, (target, data));
            }
            return Ok(());
        }
        self.tree.bytes(at, count.saturating_mul(pointer))?;
        if count
            .saturating_mul(POINTER)
            .saturating_add(self.out.used())
            > i32::MAX as usize
        {
            return damaged("it is too large to convert");
        }
        let list = self.out.room(count * POINTER);
        self.out.point(to, list);
        for i in 0..count {
            if let Some(item) = self.tree.target(moved(at, i * pointer)?) {
                let item = self.object(source, item, target, by)?;
                self.out.point(after(list, i * POINTER), item);
            }
        }
        Ok(())
    }

    fn is_curve(&self, rest: &[(Member, usize)]) -> bool {
        let [(member, _)] = rest else {
            return false;
        };
        let of = (member.kind, member.width, member.of);
        member.name.as_deref() == Some("CurveData") && of == (Kind::Variant, 0, None)
    }

    /// Curves were once a degree, knots and controls. They become the kind that has them as they are.
    fn old_curve(&mut self, source: TypeId, from: Place, to: Place) -> Result<(), FileError> {
        let types = ["OldCurve", CURVES[1]].map(|name| self.types.named(name));
        let [Some(old), Some(new)] = types else {
            return Ok(());
        };
        let [old_size, new_size] = [old, new].map(|of| self.size(of, POINTER));
        let simple = Copy {
            source,
            from,
            target: old,
            to: self.out.room(old_size),
            by: Match::Names,
        };
        let at = simple.to;
        self.fill(simple)?;
        let word = |out: &mut Builder, by| {
            let bytes = out.bytes(after(at, by), 4);
            i32::from_le_bytes(array::from_fn(|i| bytes[i]))
        };
        let (degree, knots) = (word(&mut self.out, 0), word(&mut self.out, 4));
        let controls = match knots {
            1.. => word(&mut self.out, 8 + POINTER) / knots * knots,
            _ => 0,
        };
        let curve = self.out.room(new_size);
        self.out.put(curve, &[1, degree as u8]);
        self.out.put(after(curve, 4), &knots.to_le_bytes());
        self.out
            .put(after(curve, 8 + POINTER), &controls.to_le_bytes());
        self.out.copy_pointer(after(at, 8), after(curve, 8));
        self.out
            .copy_pointer(after(at, 12 + POINTER), after(curve, 12 + POINTER));
        let of = self.out.of(&self.types, new);
        self.out.point(to, of);
        self.out.point(after(to, POINTER), curve);
        Ok(())
    }

    /// The format in a curve follows from its type, whatever the file says.
    fn set_format(&mut self, to: Place) {
        let Some((of, curve)) = self.variants.get(&to).copied() else {
            return;
        };
        let format = CURVES.iter().position(|name| {
            let known = self.types.named(name);
            known.is_some_and(|known| self.types.same(known, of, true))
        });
        if let Some(format) = format {
            self.formats.push((curve, format as u8));
        }
    }

    fn number(&self, kind: Kind, at: Place) -> Result<Number, FileError> {
        if kind == Kind::Text {
            let text = self.tree.text(at)?.unwrap_or_default();
            return Ok(parse(text));
        }
        let bytes = self.tree.bytes(at, kind.number_size().unwrap_or(0))?;
        Ok(Number::load(kind, bytes))
    }

    fn number_text(&self, kind: Kind, at: Place) -> Result<Option<Vec<u8>>, FileError> {
        Ok(match kind {
            Kind::F32 | Kind::F16 | Kind::UnitI8 | Kind::UnitU8 | Kind::UnitI16 | Kind::UnitU16 => {
                Some(float_text(self.number(kind, at)?.float))
            }
            _ if kind.number_size().is_some() => {
                Some(self.number(kind, at)?.integer.to_string().into_bytes())
            }
            _ => None,
        })
    }
}

fn alike(a: &Member, b: &Member) -> bool {
    match (&a.name, &b.name) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// A number both ways, because neither follows from the other.
pub(crate) struct Number {
    pub float: f32,
    pub integer: i32,
}

impl Number {
    pub fn load(kind: Kind, bytes: &[u8]) -> Self {
        let [a, b, c, d] = array::from_fn(|i| bytes.get(i).copied().unwrap_or(0));
        let word = i32::from_le_bytes([a, b, c, d]);
        let (signed, unsigned) = (i16::from_le_bytes([a, b]), u16::from_le_bytes([a, b]));
        let real = |float| Self {
            float,
            integer: rounded(float),
        };
        let whole = |float, integer| Self { float, integer };
        // Halfway to the ends counts as a whole one.
        let unit = |float, value: i32, half| {
            whole(float, i32::from(value >= half) - i32::from(value <= -half))
        };
        match kind {
            Kind::F32 => real(f32::from_le_bytes([a, b, c, d])),
            Kind::F16 => real(half(unsigned)),
            // The original forgets the sign here, and has no floats for unsigned words.
            Kind::I8 => whole(f32::from(a), i32::from(a as i8)),
            Kind::U32 => whole(0.0, word),
            Kind::U8 => whole(f32::from(a), i32::from(a)),
            Kind::I16 => whole(f32::from(signed), i32::from(signed)),
            Kind::U16 => whole(f32::from(unsigned), i32::from(unsigned)),
            Kind::I32 => whole(word as f32, word),
            Kind::UnitI8 => unit(f32::from(a as i8) * (1.0 / 127.0), i32::from(a as i8), 64),
            Kind::UnitU8 => unit(f32::from(a) * (1.0 / 255.0), i32::from(a), 128),
            Kind::UnitI16 => unit(
                f32::from(signed) * (1.0 / 32767.0),
                i32::from(signed),
                0x4000,
            ),
            Kind::UnitU16 => unit(
                f32::from(unsigned) * (1.0 / 65535.0),
                i32::from(unsigned),
                0x8000,
            ),
            _ => whole(0.0, 0),
        }
    }

    pub fn store(&self, kind: Kind) -> [u8; 4] {
        match kind {
            Kind::F32 => self.float.to_le_bytes(),
            Kind::F16 => u32::from(to_half(self.float)).to_le_bytes(),
            Kind::UnitI8 => rounded(self.float * 127.0).to_le_bytes(),
            Kind::UnitU8 => rounded(self.float * 255.0).to_le_bytes(),
            Kind::UnitI16 => rounded(self.float * 32767.0).to_le_bytes(),
            Kind::UnitU16 => rounded(self.float * 65535.0).to_le_bytes(),
            _ => self.integer.to_le_bytes(),
        }
    }
}

/// Adds a half and cuts off the rest. What doesn't fit becomes the smallest number, as the processor has it.
fn rounded(value: f32) -> i32 {
    let value = value + 0.5;
    match (-2147483648.0..2147483648.0).contains(&value) {
        true => value as i32,
        false => i32::MIN,
    }
}

fn to_half(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = (bits >> 16) as u16 & 0x8000;
    let (raw, fraction) = (bits >> 23 & 255, bits & 0x7f_ffff);
    let exponent = raw as i32 - 112;
    sign | match exponent {
        31.. if raw == 255 && fraction != 0 => 0x7c00 | (fraction >> 13).max(1) as u16,
        31.. => 0x7c00,
        // A carry out of the fraction moves on into the exponent.
        1.. => (((exponent as u32) << 10) + ((fraction + 0x1000) >> 13)) as u16,
        -10..=0 => ((((fraction | 0x80_0000) >> (1 - exponent)) + 0x1000) >> 13) as u16,
        _ => 0,
    }
}

fn parse(text: &[u8]) -> Number {
    let (sign, text) = match text {
        [b'-', rest @ ..] => (-1.0, rest),
        [b'+', rest @ ..] => (1.0, rest),
        _ => (1.0, text),
    };
    let digits = |text: &[u8]| text.iter().take_while(|c| c.is_ascii_digit()).count();
    let (whole, rest) = text.split_at(digits(text));
    let digit = |c: &u8| f64::from(c - b'0');
    let whole = whole.iter().fold(0.0, |sum, c| sum * 10.0 + digit(c));
    let mut value = whole;
    if let [b'.', rest @ ..] = rest {
        let mut step = 0.1;
        for c in &rest[..digits(rest)] {
            value += digit(c) * step;
            step *= 0.1;
        }
    }
    Number {
        float: (value * sign) as f32,
        integer: rounded((whole * sign) as f32),
    }
}

/// Six places after the point, worked out digit by digit like the original does.
fn float_text(value: f32) -> Vec<u8> {
    if value.is_nan() {
        return b"0.000000".into();
    }
    if value.is_infinite() {
        let name = if value < 0.0 {
            "(-infinity)"
        } else {
            "(infinity)"
        };
        return name.into();
    }
    let digit = |value: f64| {
        let value = value as f32;
        let rest = value - ((0.1 * value) as i32 as f32) * 10.0;
        b'0' + (rest as u8).min(9)
    };
    let mut whole = Vec::new();
    let mut left = f64::from(value).abs();
    while left >= 1.0 {
        whole.push(digit(left));
        left *= 0.1;
    }
    if whole.is_empty() {
        whole.push(b'0');
    }
    if value < 0.0 {
        whole.push(b'-');
    }
    whole.reverse();
    whole.push(b'.');
    let mut left = f64::from(value - (value as i32 as f32)).abs();
    for _ in 0..6 {
        left *= 10.0;
        whole.push(digit(left));
    }
    whole
}
