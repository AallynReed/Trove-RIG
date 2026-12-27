#![cfg(windows)]

use std::ffi::CString;
use std::fs;

use trove_rig::build::Builder;
use trove_rig::convert::{convert, convert_struct};
use trove_rig::{File, Kind, Limits, Member, Tree, TypeId, Types};

use common::both::{Both, numbered};
use common::original::{Original, Variant, bytes, pointer};

mod common;

/// The root of every file as the version of the original that we compare with has it.
#[test]
#[ignore = "needs GRANNY_FILES and GRANNY_DLL"]
fn converts_files_like_the_original() {
    let original = Original::load();
    let types = Types::standard();
    let (mut good, mut bad) = (0, Vec::new());
    for path in common::files() {
        let data = fs::read(&path).unwrap();
        let file = File::read(&data, Limits::default()).unwrap();
        let tree = Tree::with_budget(&file, usize::MAX);
        let extension = path.extension().unwrap().to_ascii_lowercase();
        let target = match extension.to_str().unwrap() {
            "gr2" => types.named("FileInfo").unwrap(),
            "gsd" => types.named("StringDatabase").unwrap(),
            _ => continue,
        };
        if numbered(&tree) {
            continue;
        }
        let ours = convert(&tree, &types, target).unwrap();
        let loaded = original.read(&data).unwrap();
        // The original's own table, because it knows its curves by their address.
        let name = if extension == "gr2" {
            "GrannyFileInfoType"
        } else {
            "GrannyStringDatabaseType"
        };
        let theirs = original.convert_tree(loaded.root(), original.exported_type(name));
        match Both::compare(&Tree::with_budget(&ours, usize::MAX), theirs, false) {
            Ok(_) => good += 1,
            Err(problem) => bad.push((path, problem)),
        }
        original.free(theirs.object);
    }
    common::finish("converted files", good, &bad);
}

/// Every kind of number to every other, with all sorts of values and widths.
#[test]
#[ignore = "needs GRANNY_DLL"]
fn converts_numbers_like_the_original() {
    let original = Original::load();
    let kinds: Vec<_> = (9..=21).filter_map(Kind::from_code).collect();
    let mut random = random();
    let special = [
        0u32,
        0x3f80_0000,
        0xbf80_0000,
        0x3f00_0000,
        0xbf00_0000,
        0x7f80_0000,
        0xff80_0000,
        0x7fc0_0000,
        0x7f80_0001,
        0x4f00_0000,
        0xcf00_0000,
        0x3380_0000,
        0x4777_ff80,
        0x7f7f_7f7f,
        0x8080_8080,
        0xffff_ffff,
        0x4040_4040,
        0xc0c0_c0c0,
        0x7fff_7fff,
        0x8000_8000,
    ];
    let mut count = 0;
    for &from in &kinds {
        for &to in &kinds {
            for round in 0..2000 {
                let mut types = Types::new();
                let mut one = |kind, width| {
                    types.add(vec![Member {
                        name: Some("Value".into()),
                        kind,
                        of: None,
                        width,
                        extra: [0; 3],
                    }])
                };
                let widths = [random() % 5, random() % 5].map(|width| width as i32);
                // The original only fills the first of several transforms.
                let widths = match from == Kind::Transform || to == Kind::Transform {
                    true => widths.map(|width| width.min(1)),
                    false => widths,
                };
                let (a, b) = (one(from, widths[0]), one(to, widths[1]));
                let mut data = Vec::new();
                while data.len() < 4 * 68 {
                    let word = match round % 4 {
                        0 => special[random() as usize % special.len()],
                        // Floats of a usual size
                        1 => ((random() % 4_000_000) as f32 / 1000.0 - 2000.0).to_bits(),
                        2 => ((random() % 4_000_000) as f32 / 1_000_000.0 - 2.0).to_bits(),
                        _ => random(),
                    };
                    data.extend(word.to_le_bytes());
                }
                let theirs = original.convert_struct(&types, a, b, &data);
                let ours = convert_struct(&types, a, &data[..types.size(a, 8)], b).unwrap();
                assert_eq!(ours, theirs, "{from:?} {widths:?} to {to:?}, {data:x?}");
                count += 1;
            }
        }
    }
    println!("{count} structs");
}

fn single(types: &mut Types, kind: Kind) -> TypeId {
    types.add(vec![Member {
        name: Some("Value".into()),
        kind,
        of: None,
        width: 0,
        extra: [0; 3],
    }])
}

/// Numbers written as texts, and texts read as numbers.
#[test]
#[ignore = "needs GRANNY_DLL"]
fn converts_texts_like_the_original() {
    let original = Original::load();
    let mut types = Types::new();
    let text = single(&mut types, Kind::Text);
    let numbers = [Kind::F32, Kind::I32, Kind::I8, Kind::UnitI16, Kind::F16];
    let numbers = numbers.map(|kind| (kind, single(&mut types, kind)));
    let copies = original.copy_types(&types);
    let build = |of, value: &[u8], as_text: bool| {
        let mut out = Builder::new();
        let object = out.room(8);
        match as_text {
            true => {
                let text = out.text(value);
                out.point(object, text);
            }
            false => out.put(object, value),
        }
        let of = out.of(&types, of);
        out.finish(of, object)
    };
    let mut random = random();
    let mut count = 0;
    for round in 0..100_000 {
        for (kind, number) in numbers {
            let mut value = match round % 3 {
                0 => ((random() % 4_000_000) as f32 / 1000.0 - 2000.0).to_bits(),
                1 => ((random() % 4_000_000) as f32 / 1_000_000.0 - 2.0).to_bits(),
                _ => random() | 1,
            };
            // The original makes too little room for "0.000000" and writes past the end. From large floats it reads past its digits.
            let float = f32::from_bits(value);
            if kind == Kind::F32 && !(1e-30..1e6).contains(&float.abs()) && float.is_finite() {
                value = 0x4048_f5c3;
            }
            if kind != Kind::F32 && value & 0xff == 0 {
                value |= 1;
            }
            let value = value.to_le_bytes();
            let file = build(number, &value, false);
            let ours = convert(&Tree::new(&file), &types, text).unwrap();
            let ours = Tree::new(&ours);
            let ours = ours.root().unwrap().text("Value").unwrap().unwrap();
            let root = Variant {
                of: copies[&number],
                object: value.as_ptr(),
            };
            let theirs = original.convert_tree(root, copies[&text]);
            // It doesn't always end them either.
            let end = unsafe { bytes(pointer(theirs.object), ours.len()) };
            assert_eq!(ours.as_bytes(), end, "{kind:?} {value:x?}, {ours}");
            original.free(theirs.object);
            count += 1;
        }
        let symbols = b"0123456789012345678901234567890123456789..-+ aAfe";
        let length = random() as usize % 12;
        let word: Vec<u8> = (0..length)
            .map(|_| symbols[random() as usize % symbols.len()])
            .collect();
        let file = build(text, &word, true);
        let word = CString::new(word).unwrap();
        let address = (word.as_ptr() as usize).to_le_bytes();
        for (kind, number) in numbers {
            let size = kind.number_size().unwrap();
            let ours = convert(&Tree::new(&file), &types, number).unwrap();
            let ours = Tree::new(&ours).bytes(ours.root, size).unwrap();
            let root = Variant {
                of: copies[&text],
                object: address.as_ptr(),
            };
            let theirs = original.convert_tree(root, copies[&number]);
            assert_eq!(
                ours,
                unsafe { bytes(theirs.object, size) },
                "{word:?} as {kind:?}"
            );
            original.free(theirs.object);
            count += 1;
        }
    }
    println!("{count} texts");
}

fn random() -> impl FnMut() -> u32 {
    let mut state = 1u32;
    move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    }
}
