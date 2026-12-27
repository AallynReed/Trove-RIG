#![cfg(windows)]

use std::collections::HashMap;
use std::fs;

use trove_rig::build::{Builder, ObjectBuilder};
use trove_rig::{File, Limits, Tree, TypeId, Types};

use common::both::Both;
use common::original::Original;

mod common;

const VERTICES: [&str; 29] = [
    "P3",
    "PN33",
    "PNG333",
    "PNGB3333",
    "PNGBT33332",
    "PNGBT33333",
    "PNGT3332",
    "PNT332",
    "PNT333",
    "PNTG3323",
    "PT32",
    "PWN313",
    "PWN323",
    "PWN343",
    "PWNG3133",
    "PWNG3233",
    "PWNG3433",
    "PWNGB31333",
    "PWNGB32333",
    "PWNGB34333",
    "PWNGBT313332",
    "PWNGBT323332",
    "PWNGBT343332",
    "PWNGT32332",
    "PWNGT34332",
    "PWNT3132",
    "PWNT3232",
    "PWNT3432",
    "PWT322",
];

#[test]
#[ignore = "needs GRANNY_DLL"]
fn has_the_types_of_the_original() {
    let original = Original::load();
    let mut types = Types::standard();
    let mut ours = Vec::new();
    for name in original.type_names() {
        let short = name.strip_prefix("Granny").unwrap();
        let short = short.strip_suffix("Type").unwrap();
        let id = types.named(short).or_else(|| {
            let vertex = short.strip_suffix("Vertex")?;
            // The original has 3 numbers for the texture coordinates of this one, against its name.
            let vertex = match vertex {
                "PWNGT31332" => "PWNGT31333",
                other => other,
            };
            types.add_vertex(vertex)
        });
        ours.push((id.expect(&name), name));
    }
    assert_eq!(ours.len(), 106);
    let copies = original.copy_types(&types);
    for (id, name) in &ours {
        let theirs = original.exported_type(name);
        assert!(original.same_types(copies[id], theirs, true), "{name}");
    }
}

/// Every pair of types, those of the original and those in the files.
#[test]
#[ignore = "needs GRANNY_FILES and GRANNY_DLL"]
fn judges_types_like_the_original() {
    let original = Original::load();
    let mut types = Types::standard();
    for name in VERTICES {
        types.add_vertex(name).unwrap();
    }
    // One of each kind is enough, most files have the same ones.
    let mut kept: Vec<TypeId> = types.ids().collect();
    for path in common::files() {
        let file = File::read(&fs::read(&path).unwrap(), Limits::default()).unwrap();
        let tree = Tree::new(&file);
        let mut fresh = types.clone();
        let root = fresh
            .import(&tree, file.root_type, &mut HashMap::new())
            .unwrap();
        if kept.iter().any(|&id| fresh.same(id, root, true)) {
            continue;
        }
        kept.extend(fresh.ids().skip(types.ids().count()));
        types = fresh;
    }
    println!("{} types", kept.len());
    let copies = original.copy_types(&types);
    let (mut alike, mut starts) = (0, 0);
    for &a in &kept {
        let one = copies[&a];
        assert_eq!(types.size(a, 8), original.type_size(one));
        assert_eq!(types.units(a).0, original.type_units(one));
        assert_eq!(types.has_pointers(a), original.type_has_pointers(one));
        assert_eq!(types.units(a).mixed(), original.is_mixed(types.units(a).0));
        for (i, member) in types.members(a).iter().enumerate() {
            let entry = one.wrapping_add(i * 44);
            let theirs = original.member(entry);
            let ours = (
                types.unit_size(member, 8),
                types.member_size(member, 8),
                member.count(),
                types.member_units(member).0,
                types.member_has_pointers(member),
            );
            assert_eq!(ours, theirs, "{member:?}");
        }
        for &b in &kept {
            let other = copies[&b];
            for names in [false, true] {
                let same = types.same(a, b, names);
                assert_eq!(same, original.same_types(one, other, names), "{a:?} {b:?}");
                alike += usize::from(same && a != b);
            }
            for partly in [false, true] {
                let start = types.begins_with(a, b, partly);
                assert_eq!(start, original.begins_with(one, other, partly));
                starts += usize::from(start.is_some() && a != b);
            }
        }
    }
    println!("{alike} alike, {starts} beginnings");
}

/// Empty structs, turned around, and with members taken out.
#[test]
#[ignore = "needs GRANNY_DLL"]
fn changes_structs_like_the_original() {
    let original = Original::load();
    let mut types = Types::standard();
    for name in VERTICES {
        types.add_vertex(name).unwrap();
    }
    for (place, name) in original.numbered_types() {
        let of = types.numbered(place).expect(&name);
        let copies = original.copy_types(&types);
        assert!(original.same_types(copies[&of], original.numbered_type(place), true));
    }
    assert_eq!(original.numbered_types().len(), 30);
    assert_eq!(
        [0, 0x1_000f, 0x1_0021].map(|i| types.numbered(i)),
        [None; 3]
    );

    let copies = original.copy_types(&types);
    let mut removed = 0;
    for of in types.ids() {
        let empty = types.empty(of, 8);
        assert_eq!(empty.len(), types.size(of, 8));
        assert_eq!(empty, original.empty(copies[&of], empty.len()));
        let mut data: Vec<u8> = (0..empty.len() * 3).map(|i| (i * 37) as u8).collect();
        let theirs = original.reverse(copies[&of], 3, &data);
        types.reverse(of, &mut data, 8);
        assert_eq!(data, theirs);
        let names = types.members(of).iter().map(|m| m.name.clone().unwrap());
        for name in names.chain(["nothing".into()]) {
            let mut fewer = types.clone();
            let mut one = data[..empty.len()].to_vec();
            let one_copy = original.copy_types(&types)[&of];
            let place = types.find(of, &name.to_uppercase(), 8).map(|found| found.1);
            assert_eq!(place, original.find(copies[&of], &name));
            let found = fewer.remove(of, &mut one, &name, 8);
            let theirs = original.remove(one_copy, &data[..empty.len()], &name);
            assert_eq!(found, theirs.is_some());
            let Some(theirs) = theirs else {
                continue;
            };
            assert_eq!(one, theirs[..one.len()]);
            let copy = original.copy_types(&fewer)[&of];
            assert!(original.same_types(copy, one_copy, true));
            removed += 1;
        }
    }
    println!("{removed} members removed");
}

/// An object made of one member of every sort.
#[test]
#[ignore = "needs GRANNY_DLL"]
fn builds_objects_like_the_original() {
    let original = Original::load();
    let mut types = Types::standard();
    let float = types.named("Real32").unwrap();
    let mut out = Builder::new();
    let numbers = out.room(12);
    out.put(numbers, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    let mut object = ObjectBuilder::new();
    object.integer("Whole", -5).unsigned("Word", 0xffff_fff0);
    object.float("Part", 1.25).integers("Many", &[1, -2, 3]);
    object.floats("Parts", &[0.5, -0.5]);
    object.text(&mut out, "Text", Some("some text"));
    object.reference("One", float, Some(numbers));
    object.array("List", float, Some(numbers), 3);
    let made = object.finish(&mut out, &mut types);
    let of = out.of(&types, made.of);
    let file = out.finish(of, made.at);
    let theirs = original.build_object();
    let structs = Both::compare(&Tree::new(&file), theirs, false).unwrap();
    assert!(structs >= 4);
}
