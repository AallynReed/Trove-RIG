//! Files that keep their texts in a database next to them.

mod common;

use std::fs;

use trove_rig::build::{Builder, ObjectBuilder};
use trove_rig::{File, Layout, Limits, Platform, Strings, Types};

fn read(data: &[u8]) -> File {
    File::read(data, Limits::default()).unwrap()
}

/// The original's own database, and the files that go with it.
#[test]
#[ignore = "needs GRANNY_FILES with the string_table tutorial"]
fn makes_the_same_database() {
    let paths = common::files();
    let named = |name: &str| {
        let mut paths = paths.iter();
        let path = paths.find(|path| path.file_name().unwrap() == name);
        read(&fs::read(path.unwrap()).unwrap())
    };
    let theirs = Strings::read(&named("database.gsd")).unwrap();
    let sources = ["gryphon", "pixo_run"].map(|name| named(&format!("{name}.gr2")));
    let ours = Strings::gather(&sources).unwrap();
    // Theirs is from before the types got some more members.
    assert!(theirs.texts.iter().all(|text| ours.texts.contains(text)));
    assert!(theirs.texts[1..].is_sorted());
    for (name, source) in ["gryphon", "pixo_run"].into_iter().zip(&sources) {
        let packed = named(&format!("{name}_remap.gr2"));
        theirs.give_back(&packed, &Layout::of(&packed)).unwrap();
        let own = ours.take_from(source, &Layout::of(source)).unwrap();
        let back = ours.give_back(&own, &Layout::of(source)).unwrap();
        assert_eq!(back, Layout::of(source).apply(source).unwrap());
    }
}

#[cfg(windows)]
#[test]
#[ignore = "needs GRANNY_DLL and GRANNY_FILES"]
fn keeps_texts_like_the_original() {
    use common::both::numbered;
    use common::original::{Original, Tags};
    use trove_rig::Tree;

    let original = Original::load();
    let (mut good, mut bad, mut texts) = (0, Vec::new(), 0);
    for path in common::files() {
        let file = read(&fs::read(&path).unwrap());
        if numbered(&Tree::with_budget(&file, usize::MAX)) {
            continue;
        }
        let mut layout = Layout::of(&file);
        let mut tidy = layout.apply(&file).unwrap();
        // Some files have rubbish there.
        tidy.string_database_checksum = 0;
        let strings = Strings::gather([&file]).unwrap();
        texts += strings.texts.len();
        let database = strings.to_file().write().unwrap();
        assert_eq!(Strings::read(&read(&database)).unwrap(), strings);
        let tags = Tags {
            own: file.type_tag,
            extra: file.extra_tags,
            strings: 0,
        };
        let sections: Vec<_> = layout.sections.iter().map(|s| (0, s.1)).collect();
        let again = |loaded: &_| {
            original
                .write_again(loaded, &tags, &sections, true, 4)
                .unwrap()
        };
        let expected = again(&original.read(&tidy.write().unwrap()).unwrap());
        for (pointer, big_endian) in [(8, false), (4, false), (4, true), (8, true)] {
            layout.platform = Platform::new(pointer, big_endian);
            let packed = strings.take_from(&file, &layout).unwrap().write().unwrap();
            // The original loses the names in types when it makes pointers longer.
            if pointer == 8 {
                let database = original.read(&database).unwrap();
                let loaded = original.read(&packed).unwrap();
                match original.fill_texts(&loaded, &database) && again(&loaded) == expected {
                    true => good += 1,
                    false => bad.push((path.clone(), format!("{pointer} {big_endian}"))),
                }
            }
            layout.platform = file.platform;
            let back = strings.give_back(&read(&packed), &layout).unwrap();
            if back != tidy {
                bad.push((path.clone(), format!("{pointer} {big_endian} back")));
            }
        }
    }
    println!("{texts} texts");
    common::finish("without their texts", good, &bad);
}

#[test]
fn texts_there_and_back() {
    let mut types = Types::standard();
    let mut builder = Builder::new();
    let mut root = ObjectBuilder::new();
    root.text(&mut builder, "First", Some("one"))
        .text(&mut builder, "Second", None)
        .text(&mut builder, "Third", Some(""))
        .text(&mut builder, "Fourth", Some("\u{e9}"));
    let root = root.finish(&mut builder, &mut types);
    let of = builder.of(&types, root.of);
    let built = builder.finish(of, root.at);

    let strings = Strings::gather([&built]).unwrap();
    assert_eq!(strings.texts[..3], [&b""[..], b"", "\u{e9}".as_bytes()]);
    let mut layout = Layout::of(&built);
    let tidy = layout.apply(&built).unwrap();
    for (pointer, big_endian) in [(8, false), (4, false), (8, true), (4, true)] {
        layout.platform = Platform::new(pointer, big_endian);
        let packed = strings.take_from(&built, &layout).unwrap();
        let packed = read(&packed.write().unwrap());
        assert!(
            packed
                .sections
                .iter()
                .all(|s| !s.data.windows(3).any(|w| w == b"one"))
        );
        layout.platform = built.platform;
        assert_eq!(strings.give_back(&packed, &layout).unwrap(), tidy);
    }
    assert!(
        Strings::new(vec![Vec::new()])
            .take_from(&built, &layout)
            .is_err()
    );
}
