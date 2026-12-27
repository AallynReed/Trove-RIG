#![cfg(windows)]

use std::fs;

use trove_rig::compression::Compression;
use trove_rig::{File, Limits, Platform, Tree, checksum};

use common::both::{Both, numbered};
use common::original::Original;
use common::{finish, u32_at};

mod common;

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
