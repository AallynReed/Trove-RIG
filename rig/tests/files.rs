use std::collections::HashSet;
use std::path::PathBuf;
use std::{env, fs};

use trove_rig::tree::Type;
use trove_rig::{File, FileError, Kind, Limits, Place, Strings, Tree, checksum};

mod common;

/// Follows every pointer from the root and counts the structs.
struct Walk<'a> {
    tree: &'a Tree<'a>,
    pointer: usize,
    seen: HashSet<(Place, Place)>,
    structs: usize,
}

impl Walk<'_> {
    fn visit(&mut self, of: Place, at: Place) -> Result<(), FileError> {
        if !self.seen.insert((of, at)) {
            return Ok(());
        }
        let structure = self.tree.structure(of)?;
        self.fields(&structure, at)
    }

    fn fields(&mut self, of: &Type, at: Place) -> Result<(), FileError> {
        self.structs += 1;
        self.tree.bytes(at, of.size)?;
        for field in &of.fields {
            let start = after(at, field.offset);
            let target = |by| self.tree.target(after(start, by));
            let count = |by| -> Result<usize, FileError> {
                let bytes = self.tree.bytes(after(start, by), 4)?;
                Ok(u32::from_le_bytes(bytes.try_into().unwrap()) as usize)
            };
            let pointer = self.pointer;
            let (of, count, to) = match field.kind {
                Kind::Inline => {
                    let inner = self.tree.structure(field.of.unwrap())?;
                    for i in 0..field.width {
                        self.fields(&inner, after(start, i * inner.size))?;
                    }
                    continue;
                }
                Kind::Text => {
                    if self.tree.file().string_database_checksum == 0 || target(0).is_some() {
                        self.tree.text(start)?;
                    }
                    continue;
                }
                Kind::Reference => (field.of, 1, target(0)),
                Kind::Variant => (target(0), 1, target(pointer)),
                Kind::Array => (field.of, count(0)?, target(4)),
                Kind::VariantArray => (target(0), count(pointer)?, target(pointer + 4)),
                Kind::References => {
                    let Some(list) = target(4) else { continue };
                    for i in 0..count(0)? {
                        let to = self.tree.target(after(list, i * pointer));
                        if let (Some(of), Some(to)) = (field.of, to) {
                            self.visit(of, to)?;
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            let (Some(of), Some(to)) = (of, to) else {
                continue;
            };
            let size = self.tree.structure(of)?.size;
            for i in 0..count {
                self.visit(of, after(to, i * size))?;
            }
        }
        Ok(())
    }
}

fn after(at: Place, by: usize) -> Place {
    Place {
        offset: at.offset + by as u32,
        ..at
    }
}

#[test]
#[ignore = "needs GRANNY_FILES"]
fn reads_everything_in_every_file() {
    let (mut structs, mut wrong) = (0, Vec::new());
    let files = common::files();
    for path in &files {
        let data = fs::read(path).unwrap();
        let file = File::read(&data, Limits::default()).unwrap_or_else(|e| panic!("{path:?}: {e}"));
        if !checksum::matches(&data) {
            wrong.push(path);
        }
        let tree = Tree::new(&file);
        let mut walk = Walk {
            tree: &tree,
            pointer: file.platform.pointer_size,
            seen: HashSet::new(),
            structs: 0,
        };
        let result = walk.visit(file.root_type, file.root);
        result.unwrap_or_else(|e| panic!("{path:?}: {e}"));
        structs += walk.structs;
    }
    println!(
        "{} files, {structs} structs, wrong checksums: {wrong:?}",
        files.len()
    );
}

/// `GRANNY_SECTIONS` holds sections as another reader unpacked them, named `<file>.<section>.bin`.
#[test]
#[ignore = "needs GRANNY_FILES and GRANNY_SECTIONS"]
fn unpacks_sections_like_another_reader() {
    let folder = PathBuf::from(env::var_os("GRANNY_SECTIONS").expect("GRANNY_SECTIONS is not set"));
    let mut same = 0;
    for path in common::files() {
        let file = File::read(&fs::read(&path).unwrap(), Limits::default()).unwrap();
        let name = path.file_name().unwrap().to_str().unwrap();
        for (i, section) in file.sections.iter().enumerate() {
            if let Ok(expected) = fs::read(folder.join(format!("{name}.{i}.bin"))) {
                assert!(section.data == expected, "{name}, section {i}");
                same += 1;
            }
        }
    }
    println!("{same} sections are the same");
    assert!(same > 0);
}

/// Files with a string database have the same names as the files they were made from.
#[test]
#[ignore = "needs GRANNY_FILES with the string_table tutorial"]
fn looks_up_names_in_a_database() {
    let paths = common::files();
    let read = |name: &str| {
        let path = paths
            .iter()
            .find(|path| path.file_name().unwrap() == name)
            .unwrap();
        File::read(&fs::read(path).unwrap(), Limits::default()).unwrap()
    };
    let strings = Strings::read(&read("database.gsd")).unwrap();
    assert_eq!(strings, Strings::new(strings.texts.clone()));
    let mut count = 0;
    for name in ["gryphon", "pixo_run"] {
        let (packed, source) = (
            read(&format!("{name}_remap.gr2")),
            read(&format!("{name}.gr2")),
        );
        assert!(names(&Tree::new(&packed)).is_err());
        let found = names(&Tree::new(&packed).with_strings(&strings).unwrap()).unwrap();
        assert!(found.iter().all(|name| name.is_some()));
        count += found.len();
        assert_eq!(found, names(&Tree::new(&source)).unwrap());
    }
    println!("{count} names");
    assert!(count > 50);
}

fn names(tree: &Tree) -> Result<Vec<Option<String>>, FileError> {
    let root = tree.root()?;
    let mut names = Vec::new();
    for (list, inner) in [
        ("Models", None),
        ("Meshes", None),
        ("Skeletons", Some("Bones")),
        ("TrackGroups", Some("TransformTracks")),
        ("Animations", None),
    ] {
        for item in root.list(list)?.iter() {
            let item = item?;
            names.push(item.text("Name")?);
            if let Some(inner) = inner {
                for part in item.list(inner)?.iter() {
                    names.push(part?.text("Name")?);
                }
            }
        }
    }
    Ok(names)
}
