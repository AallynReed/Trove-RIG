//! Writing files next to the original.

mod common;

use trove_rig::build::{Builder, ObjectBuilder};
use trove_rig::{File, Layout, Limits, Platform, Tree, Types, checksum};

/// Where two files differ first.
#[cfg(windows)]
fn difference(ours: &[u8], theirs: &[u8]) -> Option<String> {
    if ours == theirs {
        return None;
    }
    let word = |data: &[u8], i: usize| data.get(i * 4..i * 4 + 4).map(common::u32_at);
    let end = ours.len().max(theirs.len()).div_ceil(4);
    let mut places = (0..end).filter(|&i| word(ours, i) != word(theirs, i));
    let count = places.clone().count();
    let first = places.find(|&i| i > 10).unwrap_or(0);
    Some(format!(
        "{} instead of {} bytes, {count} words differ, at {:#x} {:x?} instead of {:x?}",
        ours.len(),
        theirs.len(),
        first * 4,
        word(ours, first),
        word(theirs, first)
    ))
}

#[cfg(windows)]
fn tags(file: &File) -> common::original::Tags {
    common::original::Tags {
        own: file.type_tag,
        extra: file.extra_tags,
        strings: file.string_database_checksum,
    }
}

#[cfg(windows)]
#[test]
#[ignore = "needs GRANNY_DLL and GRANNY_FILES"]
fn writes_like_the_original() {
    use std::fs;

    use common::both::numbered;
    use common::original::Original;
    use trove_rig::compression::Compression;

    let original = Original::load();
    let (mut good, mut bad, mut twice) = (0, Vec::new(), 0);
    for path in common::files() {
        let data = fs::read(&path).unwrap();
        let file = File::read(&data, Limits::default()).unwrap();
        if numbered(&Tree::with_budget(&file, usize::MAX)) {
            continue;
        }
        let loaded = original.read(&data).unwrap();
        let tags = tags(&file);
        for (keep, alignment) in [(true, 4), (false, 4), (true, 512)] {
            let mut layout = Layout::of(&file);
            layout.platform = Platform::new(8, false);
            layout.keep = keep;
            for section in &mut layout.sections {
                section.0 = Compression::None;
            }
            let ours = layout.apply(&file).unwrap();
            let written = ours.write_aligned(alignment).unwrap();
            let sections: Vec<_> = layout.sections.iter().map(|s| (s.0.code(), s.1)).collect();
            let theirs = original.write_again(&loaded, &tags, &sections, keep, alignment);
            let theirs = theirs.unwrap();
            // The original writes some types twice that are the same.
            let read = File::read(&theirs, Limits::default()).unwrap();
            let theirs = match read.sections.iter().map(|s| s.data.len()).sum::<usize>() {
                size if size > ours.sections.iter().map(|s| s.data.len()).sum() => {
                    twice += 1;
                    layout
                        .apply(&read)
                        .unwrap()
                        .write_aligned(alignment)
                        .unwrap()
                }
                _ => theirs,
            };
            match difference(&written, &theirs) {
                Some(problem) => bad.push((path.clone(), format!("{keep} {alignment} {problem}"))),
                None => good += 1,
            }
            if !checksum::matches(&written) {
                bad.push((path.clone(), "wrong checksum".to_string()));
            }

            // For another machine and back: both have to find the same in it.
            let native = layout.platform;
            for (pointer, big_endian) in [(4, false), (4, true), (8, true)] {
                layout.platform = Platform::new(pointer, big_endian);
                let other = layout
                    .apply(&file)
                    .unwrap()
                    .write_aligned(alignment)
                    .unwrap();
                let read = File::read(&other, Limits::default()).unwrap();
                layout.platform = native;
                let mut back = layout.clone();
                back.chosen.clear();
                let back = back.apply(&read).unwrap().write_aligned(alignment).unwrap();
                let Some(loaded) = original.read(&other) else {
                    bad.push((
                        path.clone(),
                        format!("{pointer} {big_endian} can't be read"),
                    ));
                    continue;
                };
                let reread = original.write_again(&loaded, &tags, &sections, keep, alignment);
                let tidy = |data: Vec<u8>| match data.len() == theirs.len() {
                    true => data,
                    false => {
                        let read = File::read(&data, Limits::default()).unwrap();
                        layout
                            .apply(&read)
                            .unwrap()
                            .write_aligned(alignment)
                            .unwrap()
                    }
                };
                for (who, data) in [("we", back), ("they", tidy(reread.unwrap()))] {
                    match difference(&data, &theirs) {
                        Some(problem) => {
                            bad.push((
                                path.clone(),
                                format!("{who} {pointer} {big_endian} {problem}"),
                            ));
                        }
                        None => good += 1,
                    }
                }
            }
        }
    }
    println!("{twice} with types twice");
    common::finish("written", good, &bad);
}

#[cfg(windows)]
#[test]
#[ignore = "needs GRANNY_DLL and GRANNY_FILES"]
fn packs_for_the_original() {
    use std::fs;

    use common::both::numbered;
    use common::original::Original;
    use trove_rig::compression::Compression;

    let original = Original::load();
    let (mut good, mut bad) = (0, Vec::new());
    let mut sizes = [[0usize; 3]; 3];
    let mut time = std::time::Duration::ZERO;
    for path in common::files() {
        let data = fs::read(&path).unwrap();
        let file = File::read(&data, Limits::default()).unwrap();
        if numbered(&Tree::with_budget(&file, usize::MAX)) {
            continue;
        }
        let kinds = [
            Compression::Oodle1,
            Compression::BitKnit,
            Compression::BitKnit2,
        ];
        for (kind, sizes) in kinds.into_iter().zip(&mut sizes) {
            for (pointer, big_endian) in [(8, false), (4, false), (4, true)] {
                let mut layout = Layout::of(&file);
                layout.platform = Platform::new(pointer, big_endian);
                layout.sections.iter_mut().for_each(|s| s.0 = kind);
                let mut plain = layout.apply(&file).unwrap();
                let start = std::time::Instant::now();
                let packed = plain.write().unwrap();
                time += start.elapsed();
                plain
                    .sections
                    .iter_mut()
                    .for_each(|s| s.compression = Compression::None);
                let same = plain.write().unwrap();
                let sections: Vec<_> = layout.sections.iter().map(|s| (0, s.1)).collect();
                let again = |data: &[u8]| {
                    let loaded = original.read(data)?;
                    original.write_again(&loaded, &tags(&file), &sections, true, 4)
                };
                match (again(&packed), again(&same)) {
                    (Some(a), Some(b)) if a == b => good += 1,
                    (a, b) => {
                        let problem = format!(
                            "{kind:?} {pointer} {big_endian} {:?} {:?}",
                            a.is_some(),
                            b.is_some()
                        );
                        bad.push((path.clone(), problem));
                    }
                }
                if pointer == 8 {
                    let loaded = original.read(&data).unwrap();
                    let sections: Vec<_> =
                        layout.sections.iter().map(|s| (kind.code(), s.1)).collect();
                    let theirs = original.write_again(&loaded, &tags(&file), &sections, true, 4);
                    let theirs = theirs.unwrap().len();
                    for (sum, size) in sizes.iter_mut().zip([same.len(), packed.len(), theirs]) {
                        *sum += size;
                    }
                }
            }
        }
    }
    println!("sizes plain, ours and theirs: {sizes:?}, {time:?}");
    common::finish("packed", good, &bad);
}

#[test]
fn stays_the_same() {
    let mut types = Types::standard();
    let mut builder = Builder::new();
    let mut inner = ObjectBuilder::new();
    inner
        .integer("Count", 3)
        .text(&mut builder, "Name", Some("a name"));
    let inner = inner.finish(&mut builder, &mut types);
    // The same type once more, and an object that two refer to.
    let mut twin = ObjectBuilder::new();
    twin.integer("Count", 4)
        .text(&mut builder, "Name", Some("a name"));
    let twin = twin.finish(&mut builder, &mut types);
    let mut root = ObjectBuilder::new();
    root.floats("Numbers", &[1.5, -2.0])
        .reference("First", inner.of, Some(inner.at))
        .reference("Second", twin.of, Some(twin.at))
        .array("Third", inner.of, Some(inner.at), 1);
    let root = root.finish(&mut builder, &mut types);
    let of = builder.of(&types, root.of);
    let built = builder.finish(of, root.at);

    let mut layout = Layout::of(&built);
    layout.keep = false;
    for (pointer, big_endian) in [(8, false), (4, false), (8, true), (4, true)] {
        layout.platform = Platform::new(pointer, big_endian);
        let file = layout.apply(&built).unwrap();
        let data = file.write().unwrap();
        assert!(checksum::matches(&data));
        let read = File::read(&data, Limits::default()).unwrap();
        assert_eq!(read.write().unwrap(), data);
        assert_eq!(layout.apply(&read).unwrap(), file);

        let tree = Tree::new(&read);
        let root = tree.root().unwrap();
        let object = |name| root.object(name).unwrap().unwrap();
        assert_eq!(root.floats::<2>("Numbers").unwrap(), [1.5, -2.0]);
        assert_eq!(object("First").integer("Count").unwrap(), 3);
        assert_eq!(object("Second").text("Name").unwrap().unwrap(), "a name");
        let third = root.list("Third").unwrap().iter().next().unwrap().unwrap();
        assert_eq!(third.place(), object("First").place());
        let of = |name| {
            let fields = &root.structure().fields;
            fields
                .iter()
                .find(|f| f.name.as_deref() == Some(name))
                .unwrap()
                .of
        };
        assert_eq!(of("First"), of("Second"));
    }
}
