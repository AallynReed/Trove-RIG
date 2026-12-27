#![cfg(windows)]

use std::ffi::CString;
use std::fs;

use trove_rig::build::Builder;
use trove_rig::convert::{
    convert, convert_replacing, convert_struct, convert_struct_with, merge_struct,
};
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

type Callback = extern "system" fn(*const u8, *const u8) -> *const u8;

/// The types that variants get in place of their own, for the callback: curves without knots for those with floats, and
/// something without a member in common for all the rest.
static REPLACEMENTS: std::sync::OnceLock<[usize; 5]> = std::sync::OnceLock::new();

extern "system" fn replace(of: *const u8, _: *const u8) -> *const u8 {
    let [same, floats, frames, header, other] = *REPLACEMENTS.get().unwrap();
    let same: extern "system" fn(*const u8, *const u8) -> bool =
        unsafe { std::mem::transmute(same) };
    if same(of, floats as _) {
        return frames as _;
    }
    let inner = unsafe { pointer(of.wrapping_add(12)) };
    match !inner.is_null() && same(inner, header as _) {
        true => std::ptr::null(),
        false => other as _,
    }
}

#[test]
#[ignore = "needs GRANNY_FILES and GRANNY_DLL"]
fn replaces_variants_like_the_original() {
    let original = Original::load();
    let types = Types::standard();
    let ids = [
        "CurveDataDaK32fC32f",
        "CurveDataDaKeyframes32f",
        "CurveDataHeader",
        "PixelLayout",
    ];
    let ids = ids.map(|name| types.named(name).unwrap());
    let [floats, frames, header, other] = ids;
    let copies = original.copy_types(&types);
    let same = original.address("GrannyDataTypesAreEqualWithNames") as usize;
    let [a, b, c, d] = ids.map(|id| copies[&id] as usize);
    REPLACEMENTS.set([same, a, b, c, d]).unwrap();
    let ours = |types: &Types, of: TypeId| {
        if types.same(of, floats, true) {
            return Some(frames);
        }
        let first = types.members(of).first().and_then(|member| member.of);
        match first.is_some_and(|first| types.same(first, header, true)) {
            true => None,
            false => Some(other),
        }
    };
    let (mut good, mut bad) = (0, Vec::new());
    for path in common::files() {
        let data = fs::read(&path).unwrap();
        let file = File::read(&data, Limits::default()).unwrap();
        let tree = Tree::with_budget(&file, usize::MAX);
        if path.extension().unwrap() != "gr2" || numbered(&tree) {
            continue;
        }
        let target = types.named("FileInfo").unwrap();
        let ours = convert_replacing(&tree, &types, target, Some(&ours)).unwrap();
        let loaded = original.read(&data).unwrap();
        let target = original.exported_type("GrannyFileInfoType");
        let theirs =
            original.convert_tree_replacing(loaded.root(), target, replace as Callback as _);
        match Both::compare_copies(&Tree::with_budget(&ours, usize::MAX), theirs) {
            Ok(_) => good += 1,
            Err(problem) => bad.push((path, problem)),
        }
        original.free(theirs.object);
    }
    common::finish("files with other variants", good, &bad);
}

/// Takes care of every 32-bit word itself, by turning its bits around.
extern "system" fn invert(from: *const u8, old: *const u8, _: *const u8, new: *mut u8) -> bool {
    let kind = unsafe { bytes(from, 4) }[0];
    if kind == 20 {
        let word = unsafe { old.cast::<u32>().read_unaligned() };
        unsafe { new.cast::<u32>().write_unaligned(!word) };
    }
    kind == 20
}

/// Structs with some members in common and some not, merged and with a handler.
#[test]
#[ignore = "needs GRANNY_DLL"]
fn merges_structs_like_the_original() {
    let original = Original::load();
    let mut random = random();
    let kinds: Vec<_> = (10..=21).filter_map(Kind::from_code).collect();
    let mut count = 0;
    for _ in 0..50_000 {
        let mut types = Types::new();
        let mut make = |types: &mut Types, inner: Option<TypeId>| {
            let mut members = Vec::new();
            for name in ["A", "b", "C", "D", "Inner"] {
                if random().is_multiple_of(4) {
                    continue;
                }
                let inline = name == "Inner" && inner.is_some();
                members.push(Member {
                    name: Some(name.into()),
                    kind: match inline {
                        true => Kind::Inline,
                        false => kinds[random() as usize % kinds.len()],
                    },
                    of: inner.filter(|_| inline),
                    width: (random() % 4) as i32,
                    extra: [0; 3],
                });
            }
            types.add(members)
        };
        let inner = [(); 2].map(|_| make(&mut types, None));
        let [a, b] = inner.map(|inner| make(&mut types, Some(inner)));
        let mut noise = |len| -> Vec<u8> { (0..len).map(|_| random() as u8).collect() };
        let data = noise(types.size(a, 8));
        let onto = noise(types.size(b, 8));
        for handled in [false, true] {
            let handler = handled.then_some(invert as *const u8);
            let mut ours_handler = |from: &Member, old: &[u8], _: &Member, new: &mut [u8]| {
                if from.kind == Kind::U32 && handled {
                    // Too little room is the handler's own business, the original doesn't check.
                    let len = new.len().min(4);
                    old[..len]
                        .iter()
                        .zip(new)
                        .for_each(|(old, new)| *new = !old);
                }
                from.kind == Kind::U32 && handled
            };
            // The handler of the test writes whole words.
            let words = types.members(b).iter().chain(types.members(inner[1]));
            let words = words.filter(|m| m.kind != Kind::Inline);
            if handled && words.clone().any(|m| types.member_size(m, 8) < 4) {
                continue;
            }
            let mut merged = onto.clone();
            merge_struct(&types, a, &data, b, &mut merged, Some(&mut ours_handler)).unwrap();
            let theirs = original.merge_struct(&types, a, b, &data, &onto, handler);
            assert_eq!(
                merged,
                theirs,
                "{:?} {:?}",
                types.members(a),
                types.members(b)
            );
            let made = convert_struct_with(&types, a, &data, b, &mut ours_handler).unwrap();
            let theirs = original.convert_struct_with(&types, a, b, &data, handler);
            assert_eq!(made, theirs);
            count += 1;
        }
    }
    println!("{count} structs");
}
