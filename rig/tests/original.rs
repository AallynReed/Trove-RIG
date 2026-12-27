#![cfg(windows)]

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use trove_rig::compression::Compression;
use trove_rig::tree::Type;
use trove_rig::{File, Kind, Limits, Place, Platform, Tree, checksum};

use common::original::{Original, Variant, bytes, pointer, text};

mod common;

type Address = *const u8;

/// Goes through a file as we read it and as the original did, side by side.
struct Both<'a> {
    tree: &'a Tree<'a>,
    pointer: usize,
    types: HashSet<(Place, Address)>,
    seen: HashMap<(Place, Place), Address>,
    left: Vec<(Place, Place, Variant)>,
    /// The file has numbers for texts. The original loses some when it changes the size of pointers.
    numbered: bool,
    structs: usize,
}

impl<'a> Both<'a> {
    fn compare(tree: &'a Tree<'a>, theirs: Variant, numbered: bool) -> Result<usize, String> {
        let file = tree.file();
        let mut both = Self {
            tree,
            pointer: file.platform.pointer_size,
            types: HashSet::new(),
            seen: HashMap::new(),
            left: vec![(file.root_type, file.root, theirs)],
            structs: 0,
            numbered,
        };
        while let Some((of, at, theirs)) = both.left.pop() {
            both.same_type(of, theirs.of)?;
            let structure = tree.structure(of).map_err(|e| e.to_string())?;
            both.fields(&structure, at, theirs)?;
        }
        Ok(both.structs)
    }

    fn same_type(&mut self, ours: Place, theirs: Address) -> Result<(), String> {
        if !self.types.insert((ours, theirs)) {
            return Ok(());
        }
        let structure = self.tree.structure(ours).map_err(|e| e.to_string())?;
        for (i, field) in structure.fields.iter().enumerate() {
            let entry = theirs.wrapping_add(i * 44);
            let word = |at| u32_at(unsafe { bytes(entry.wrapping_add(at), 4) });
            let name = unsafe { pointer(entry.wrapping_add(4)) };
            let of = unsafe { pointer(entry.wrapping_add(12)) };
            let name = (!self.numbered && !name.is_null()).then(|| unsafe { text(name) });
            let numbers = [word(0), word(20), word(24), word(28), word(32)];
            let [a, b, c] = field.extra;
            let own = [field.kind.code(), field.array_width as u32, a, b, c];
            if own != numbers
                || (!self.numbered && field.name.as_deref().map(str::as_bytes) != name)
            {
                return Err(format!("type {ours:?}, {field:?}: {name:?} {numbers:x?}"));
            }
            match (field.of, of.is_null()) {
                (Some(own), false) => self.same_type(own, of)?,
                (None, true) => {}
                _ => return Err(format!("type {ours:?}, {field:?}: refers to {of:?}")),
            }
        }
        let end = theirs.wrapping_add(structure.fields.len() * 44);
        match u32_at(unsafe { bytes(end, 4) }) {
            0 => Ok(()),
            code => Err(format!("type {ours:?} goes on with {code}")),
        }
    }

    fn follow(&mut self, of: Place, at: Place, theirs: Variant) -> Result<(), String> {
        match self.seen.insert((of, at), theirs.object) {
            None => self.left.push((of, at, theirs)),
            Some(known) if known == theirs.object => {}
            Some(_) => return Err(format!("{at:?} is one struct for us and two for them")),
        }
        Ok(())
    }

    fn fields(&mut self, of: &Type, at: Place, theirs: Variant) -> Result<(), String> {
        self.structs += 1;
        let tree = self.tree;
        let mut object = theirs.object;
        for (i, field) in of.fields.iter().enumerate() {
            let start = after(at, field.offset);
            let wrong = |what: &str| Err(format!("{:?} at {start:?}: {what}", field.name));
            let entry = theirs.of.wrapping_add(i * 44);
            let inner = unsafe { pointer(entry.wrapping_add(12)) };
            let size = match field.kind {
                Kind::Inline => their_size(tree, field.of.unwrap())?,
                kind => kind.size(8),
            };
            let own_target = |by| tree.target(after(start, by));
            let their_target = |by| unsafe { pointer(object.wrapping_add(by)) };
            let count = |ours, theirs| {
                let own = tree.bytes(after(start, ours), 4).map(u32_at).unwrap();
                let other = u32_at(unsafe { bytes(object.wrapping_add(theirs), 4) });
                (own == other).then_some(own as usize)
            };
            let pointer_size = self.pointer;
            let single = match field.kind {
                Kind::Inline => {
                    let own = tree.structure(field.of.unwrap()).unwrap();
                    for i in 0..field.width {
                        let theirs = Variant {
                            of: inner,
                            object: object.wrapping_add(i * size),
                        };
                        self.fields(&own, after(start, i * own.size), theirs)?;
                    }
                    None
                }
                Kind::Text if self.numbered => None,
                Kind::Text => {
                    let own = tree.text(start).unwrap();
                    let other = their_target(0);
                    let other = (!other.is_null()).then(|| unsafe { text(other) });
                    if own != other {
                        return wrong("another text");
                    }
                    None
                }
                Kind::Empty => None,
                Kind::Reference => Some((field.of, 1, own_target(0), inner, their_target(0))),
                Kind::Variant => Some((
                    own_target(0),
                    1,
                    own_target(pointer_size),
                    their_target(0),
                    their_target(8),
                )),
                Kind::Array | Kind::References => {
                    let Some(count) = count(0, 0) else {
                        return wrong("another count");
                    };
                    Some((field.of, count, own_target(4), inner, their_target(4)))
                }
                Kind::VariantArray => {
                    let Some(count) = count(pointer_size, 8) else {
                        return wrong("another count");
                    };
                    let own = own_target(pointer_size + 4);
                    Some((own_target(0), count, own, their_target(0), their_target(12)))
                }
                _ => {
                    let own = tree.bytes(start, field.size).unwrap();
                    if own != unsafe { bytes(object, field.size) } {
                        return wrong("another value");
                    }
                    None
                }
            };
            object = object.wrapping_add(match field.kind.refers() {
                true => size,
                false => size * field.width,
            });
            let Some((of, count, at, their_of, object)) = single else {
                continue;
            };
            if count == 0 {
                continue;
            }
            if at.is_none() != object.is_null() || of.is_none() != their_of.is_null() {
                return wrong(&format!("{of:?} {at:?}, but {their_of:?} {object:?}"));
            }
            let (Some(of), Some(at)) = (of, at) else {
                continue;
            };
            self.same_type(of, their_of)?;
            let (own_step, their_step) = match field.kind {
                Kind::References => (pointer_size, 8),
                _ => (tree.structure(of).unwrap().size, their_size(tree, of)?),
            };
            for i in 0..count {
                let mut own = Some(after(at, i * own_step));
                let mut other = object.wrapping_add(i * their_step);
                if field.kind == Kind::References {
                    own = own.and_then(|own| tree.target(own));
                    other = unsafe { pointer(other) };
                }
                match own {
                    Some(own) if !other.is_null() => {
                        let theirs = Variant {
                            of: their_of,
                            object: other,
                        };
                        self.follow(of, own, theirs)?;
                    }
                    None if other.is_null() => {}
                    _ => return wrong("only one has an entry"),
                }
            }
        }
        Ok(())
    }
}

fn their_size(tree: &Tree, of: Place) -> Result<usize, String> {
    let of = tree.structure(of).map_err(|e| e.to_string())?;
    of.fields.iter().try_fold(0, |size, field| {
        let one = match field.kind {
            Kind::Inline => their_size(tree, field.of.unwrap())?,
            kind => kind.size(8),
        };
        Ok(size + one * field.width)
    })
}

fn after(at: Place, by: usize) -> Place {
    Place {
        offset: at.offset + by as u32,
        ..at
    }
}

fn u32_at(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

/// Whether numbers stand for the texts. The checksum alone doesn't say: some files have rubbish there.
fn numbered(tree: &Tree) -> bool {
    let file = tree.file();
    file.string_database_checksum != 0 && tree.target(after(file.root_type, 4)).is_none()
}

fn compare(original: &Original, data: &[u8]) -> Result<usize, String> {
    let theirs = original.read(data).ok_or("the original refuses it")?;
    let file = File::read(data, Limits::default()).map_err(|e| e.to_string())?;
    if file.type_tag != theirs.type_tag() {
        return Err("another type tag".into());
    }
    if checksum::matches(data) != original.checksum_matches(data) {
        return Err("another verdict on the checksum".into());
    }
    let tree = Tree::with_budget(&file, usize::MAX);
    let numbered = numbered(&tree);
    Both::compare(&tree, theirs.root(), numbered)
}

/// Prints the first few problems and fails if there are any.
fn finish(what: &str, good: usize, bad: &[(PathBuf, String)]) {
    println!("{what}: {good} good, {} bad", bad.len());
    for (path, problem) in bad.iter().take(20) {
        println!("  {}: {problem}", path.display());
    }
    assert!(bad.is_empty() && good > 0, "{what}");
}

#[test]
#[ignore = "needs GRANNY_FILES and GRANNY_DLL"]
fn unpacks_sections_like_the_original() {
    let original = Original::load();
    let (mut good, mut bad) = (0, Vec::new());
    for path in common::files() {
        let data = fs::read(&path).unwrap();
        let file = File::read(&data, Limits::default()).unwrap();
        assert!(!file.platform.big_endian);
        let word = |at: usize| u32_at(&data[at..]) as usize;
        for (i, section) in file.sections.iter().enumerate() {
            if section.data.is_empty() {
                continue;
            }
            let entry = 32 + word(44) + i * 44;
            let packed = &data[word(entry + 4)..][..word(entry + 8)];
            let (kind, size) = (section.compression.code(), section.data.len());
            let theirs = match section.compression {
                Compression::BitKnit2 => original.unpack_stream(kind, packed, size),
                _ => original.unpack(kind, packed, size, section.stops.map(|stop| stop as usize)),
            };
            if theirs.as_ref() == Some(&section.data) {
                good += 1;
            } else {
                bad.push((path.clone(), format!("section {i}")));
            }
        }
    }
    finish("sections", good, &bad);
}

#[test]
#[ignore = "needs GRANNY_FILES and GRANNY_DLL"]
fn reads_files_like_the_original() {
    let original = Original::load();
    let (mut good, mut structs, mut bad) = (0, 0, Vec::new());
    for path in common::files() {
        match compare(&original, &fs::read(&path).unwrap()) {
            Ok(count) => (good, structs) = (good + 1, structs + count),
            Err(problem) => bad.push((path, problem)),
        }
    }
    println!("{structs} structs");
    finish("files", good, &bad);
}

/// Every file, written again by the original for each kind of machine and with each compression it can write.
#[test]
#[ignore = "needs GRANNY_FILES and GRANNY_DLL"]
fn reads_what_the_original_writes() {
    let original = Original::load();
    let (mut good, mut bad) = ([0; 8], Vec::new());
    for path in common::files() {
        let data = fs::read(&path).unwrap();
        for (i, (size, big)) in [(4, false), (4, true), (8, false), (8, true)]
            .into_iter()
            .enumerate()
        {
            let Some(converted) = original.convert(&data, Platform::new(size, big), None) else {
                bad.push((path.clone(), format!("not converted to {size}, {big}")));
                continue;
            };
            match compare(&original, &converted) {
                Ok(_) => good[i] += 1,
                Err(problem) => bad.push((path.clone(), format!("{size}, {big}: {problem}"))),
            }
        }
        for (i, kind) in [0, 2, 3, 4].into_iter().enumerate() {
            let platform = Platform::new([8, 4][i % 2], i > 1);
            let Some(packed) = original.convert(&data, platform, Some(kind)) else {
                bad.push((path.clone(), format!("not packed with {kind}")));
                continue;
            };
            match compare(&original, &packed) {
                Ok(_) => good[4 + i] += 1,
                Err(problem) => bad.push((path.clone(), format!("kind {kind}: {problem}"))),
            }
        }
    }
    println!("{good:?}");
    finish("rewritten files", good.iter().sum(), &bad);
}
