//! Vertices, bindings and whole files next to the original.

#![cfg(windows)]

mod common;

use std::ffi::CString;
use std::{fs, ptr, slice};

use common::bench::{Address, Check, In, Ints, Out, pointer_at};
use common::both::numbered;
use common::original::{Original, call};
use common::random;
use trove_rig::convert::convert;
use trove_rig::matrix::{self, Matrix4};
use trove_rig::mesh::builder::{Corner, MeshBuilder, Tolerances};
use trove_rig::mesh::{BoneBinding, Mesh, MeshBinding};
use trove_rig::rows::{Column, Rows};
use trove_rig::scene::Scene;
use trove_rig::skeleton::{Bone, Skeleton};
use trove_rig::transform::{Similarity, Transform};
use trove_rig::{File, Kind, Limits, Tree, Types};

type Random = Box<dyn FnMut() -> f32>;

fn pick<T: Copy>(random: &mut Random, from: &[T]) -> T {
    from[(random() * from.len() as f32) as usize]
}

/// The type of a row, the way the original has it in memory.
struct Layout(Vec<u8>, #[allow(dead_code)] Vec<CString>);

impl Layout {
    fn new(columns: &[Column]) -> Self {
        let names = columns.iter().map(|c| CString::new(c.name.as_str()));
        let names: Vec<_> = names.map(Result::unwrap).collect();
        let mut out = Vec::new();
        for (column, name) in columns.iter().zip(&names) {
            out.extend(column.kind.code().to_le_bytes());
            out.extend((name.as_ptr() as usize).to_le_bytes());
            out.extend([0; 8]);
            let width = if column.width == 1 {
                0
            } else {
                column.width as u32
            };
            out.extend(width.to_le_bytes());
            out.extend([0; 20]);
        }
        out.extend([0; 44]);
        Self(out, names)
    }
}

const FLOATS: [Kind; 6] = [
    Kind::F32,
    Kind::F16,
    Kind::UnitI8,
    Kind::UnitU8,
    Kind::UnitI16,
    Kind::UnitU16,
];

fn some_columns(random: &mut Random, bones: usize) -> Vec<Column> {
    let mut columns = Vec::new();
    let mut add = |name: &str, kind, width| columns.push(Column::new(name, kind, width));
    add(
        "Position",
        pick(random, &[Kind::F32, Kind::F32, Kind::F16]),
        3,
    );
    if random() < 0.8 {
        add("BoneWeights", pick(random, &FLOATS), bones);
        let kinds = [Kind::U8, Kind::U16, Kind::I32, Kind::I16];
        add("BoneIndices", pick(random, &kinds), bones);
    }
    for name in ["Normal", "Tangent", "Binormal", "TangentBinormalCross"] {
        match (random() * 5.0) as usize {
            0 | 1 => add(name, Kind::F32, 3),
            2 => add(name, Kind::U32, 1),
            3 => add(name, pick(random, &FLOATS), 3),
            _ => {}
        }
    }
    for name in ["TextureCoordinates0", "DiffuseColor0"] {
        if random() < 0.6 {
            let width = 1 + (random() * 4.0) as usize;
            add(name, pick(random, &FLOATS), width);
        }
    }
    let first = (random() * columns.len() as f32) as usize;
    columns.rotate_left(first);
    columns
}

fn some_rows(random: &mut Random, columns: Vec<Column>) -> Rows {
    let mut rows = Rows::new(columns, 1 + (random() * 20.0) as usize);
    let step = rows.step();
    for i in 0..rows.len() {
        let mut at = i * step;
        for column in &rows.columns {
            let size = column.kind.size(0);
            for _ in 0..column.width {
                let bytes = match column.kind {
                    Kind::F32 if column.name == "BoneWeights" && random() < 0.3 => [0; 4],
                    Kind::F32 if column.name == "BoneWeights" => random().to_le_bytes(),
                    Kind::F32 => (random() * 4.0 - 2.0).to_le_bytes(),
                    Kind::F16 => {
                        let sign = if column.name != "BoneWeights" && random() < 0.5 {
                            0x8000
                        } else {
                            0
                        };
                        ((random() * 16384.0) as u32 | sign).to_le_bytes()
                    }
                    Kind::UnitI8 if column.name == "BoneWeights" => [(random() * 128.0) as u8; 4],
                    Kind::UnitI16 if column.name == "BoneWeights" => {
                        ((random() * 32768.0) as u32).to_le_bytes()
                    }
                    _ => std::array::from_fn(|_| (random() * 256.0) as u8),
                };
                rows.data[at..at + size].copy_from_slice(&bytes[..size]);
                at += size;
            }
        }
    }
    rows
}

fn some_change(random: &mut Random) -> Similarity {
    let size = [1.0, 0.01, 39.37][(random() * 3.0) as usize];
    let matrix = std::array::from_fn(|_| (random() * 2.0 - 1.0) * size);
    let offset = std::array::from_fn(|_| (random() * 2.0 - 1.0) * size);
    match matrix::invert3(&matrix) {
        Some(back) => Similarity {
            offset,
            matrix,
            back,
        },
        None => some_change(random),
    }
}

fn same_rows(check: &mut Check, what: &'static str, ours: &Rows, theirs: &[u8]) {
    let step = ours.step();
    let place = check.place.clone();
    for (i, (own, theirs)) in ours.data.chunks(step).zip(theirs.chunks(step)).enumerate() {
        let mut at = 0;
        for column in &ours.columns {
            let range = at..at + column.size();
            at = range.end;
            check.place = format!("{place} {i} {column:?}");
            let [own, theirs] = [&own[range.clone()], &theirs[range]];
            if column.kind == Kind::F32 {
                let [own, theirs] = [own, theirs].map(|bytes| {
                    let numbers = bytes.as_chunks().0.iter();
                    numbers.map(|v| f32::from_le_bytes(*v)).collect::<Vec<_>>()
                });
                check.floats(what, &own, &theirs);
            } else {
                check.that(what, own == theirs, || {
                    format!("{own:?} instead of {theirs:?}")
                });
            }
        }
    }
    check.place = place;
}

#[test]
#[ignore = "needs GRANNY_DLL"]
fn changes_vertices_like_the_original() {
    let original = Original::load();
    let mut random: Random = Box::new(random(3));
    let mut check = Check::default();
    for case in 0..20_000 {
        check.place = format!("case {case}");
        // With a single weight the original never ends.
        let bones = 2 + (random() * 7.0) as usize;
        let columns = some_columns(&mut random, bones);
        let layout = Layout::new(&columns);
        let of = layout.0.as_ptr();
        let rows = some_rows(&mut random, columns);
        let count = rows.len() as i32;

        let columns = some_columns(&mut random, bones);
        // The original only unpacks packed directions into floats.
        let odd = |column: &Column| {
            let old = rows.column(&column.name).map(|(old, _)| old.kind);
            let kinds = [old.unwrap_or(column.kind), column.kind];
            kinds[0] != kinds[1] && kinds.contains(&Kind::U32) && !kinds.contains(&Kind::F32)
        };
        let columns: Vec<_> = columns.into_iter().filter(|column| !odd(column)).collect();
        let other = Layout::new(&columns);
        let ours = rows.converted(columns);
        let mut theirs = vec![0u8; ours.data.len()];
        call!(&original, "GrannyConvertVertexLayouts", (
            count => i32, of => Address, rows.data.as_ptr() => Address, other.0.as_ptr() => Address, theirs.as_mut_ptr() => *mut u8
        ) -> ());
        same_rows(&mut check, "other layouts", &ours, &theirs);

        let mut ours = rows.clone();
        let mut theirs = rows.data.clone();
        ours.normalize_vertices();
        call!(&original, "GrannyNormalizeVertices", (count => i32, of => Address, theirs.as_mut_ptr() => *mut u8) -> ());
        same_rows(&mut check, "directions", &ours, &theirs);

        let by = some_change(&mut random);
        for (normalize, deltas) in [(false, false), (true, false), (false, true)] {
            let mut ours = rows.clone();
            let mut theirs = rows.data.clone();
            ours.change_vertices(&by, normalize, deltas);
            call!(&original, "GrannyTransformVertices", (
                count => i32, of => Address, theirs.as_mut_ptr() => *mut u8, by.offset.as_ptr() => In, by.matrix.as_ptr() => In,
                by.back.as_ptr() => In, normalize => bool, deltas => bool
            ) -> ());
            same_rows(&mut check, "changed", &ours, &theirs);
        }

        let mut ours = rows.clone();
        let mut theirs = rows.data.clone();
        ours.fix_weights();
        call!(&original, "GrannyOneNormalizeWeights", (count => i32, of => Address, theirs.as_mut_ptr() => *mut u8) -> ());
        same_rows(&mut check, "weights", &ours, &theirs);
        let bones = call!(&original, "GrannyGetVertexBoneCount", (of => Address) -> i32);
        check.that("bones", bones as usize == rows.bones_per_vertex(), || {
            format!("{bones}")
        });
    }
    check.finish();
}

#[test]
#[ignore = "needs GRANNY_DLL and GRANNY_FILES"]
fn changes_files_like_the_original() {
    let original = Original::load();
    let types = Types::standard();
    let info = types.named("FileInfo").unwrap();
    let target = original.exported_type("GrannyFileInfoType");
    let mut random: Random = Box::new(random(17));
    let mut check = Check::default();
    let offset = |of: &str, name: &str| {
        let of = types.named(of).unwrap();
        types.find(of, name, 8).unwrap().1
    };
    let count = |at: Address| unsafe { at.cast::<i32>().read_unaligned() } as usize;
    let mut shared = 0;
    for path in common::files() {
        let data = fs::read(&path).unwrap();
        let file = File::read(&data, Limits::default()).unwrap();
        let tree = Tree::with_budget(&file, usize::MAX);
        if path.extension().unwrap() != "gr2" || numbered(&tree) {
            continue;
        }
        let ours = convert(&tree, &types, info).unwrap();
        let ours = Tree::with_budget(&ours, usize::MAX);
        let mut scene = Scene::read(&ours.root().unwrap()).unwrap();
        let loaded = original.read(&data).unwrap();
        let theirs = original.convert_tree(loaded.root(), target);
        let meshes = theirs.object.wrapping_add(offset("FileInfo", "Meshes"));
        let listed = count(meshes);

        let by = some_change(&mut random);
        let uses = |of: &dyn Fn(&Mesh) -> Vec<Option<usize>>, one: Option<usize>| {
            let all = scene.meshes[..listed].iter().flat_map(of);
            all.filter(|own| *own == one).count()
        };
        let data_of = |mesh: &Mesh| {
            let morphs = mesh.morphs.iter().map(|morph| morph.vertices);
            morphs.chain([mesh.vertices]).collect::<Vec<_>>()
        };
        let alone: Vec<_> = scene.meshes[..listed]
            .iter()
            .map(|mesh| {
                let vertices = data_of(mesh).iter().all(|one| uses(&data_of, *one) == 1);
                (
                    vertices,
                    uses(&|mesh| vec![mesh.topology], mesh.topology) == 1,
                )
            })
            .collect();
        scene.change(&by, 1e-5).unwrap();
        call!(&original, "GrannyTransformFile", (
            theirs.object => Address, by.offset.as_ptr() => In, by.matrix.as_ptr() => In, by.back.as_ptr() => In,
            1e-5 => f32, 1e-5 => f32, 3 => u32
        ) -> ());
        for (i, mesh) in scene.meshes[..listed].iter().enumerate() {
            let at = pointer_at(pointer_at(meshes, 4), i * 8);
            check.place = format!("{}, {}", path.display(), mesh.name);
            for (b, bone) in mesh.bones.iter().enumerate() {
                let bones = pointer_at(at, offset("Mesh", "BoneBindings") + 4);
                let box_there = bones.wrapping_add(b * 44 + 8).cast::<[f32; 6]>();
                let own = [bone.least, bone.most].concat();
                check.floats("boxes", &own, &unsafe { box_there.read_unaligned() });
            }
            let same = |check: &mut Check, one: usize, at: Address| {
                let rows = &scene.vertices[one].rows;
                let there = pointer_at(at, offset("VertexData", "Vertices") + 12);
                let there = unsafe { slice::from_raw_parts(there, rows.data.len()) };
                if !rows.is_empty() {
                    same_rows(check, "vertices of files", rows, there);
                }
            };
            // The original changes what two meshes share twice.
            if alone[i].0 {
                if let Some(one) = mesh.vertices {
                    let at = pointer_at(at, offset("Mesh", "PrimaryVertexData"));
                    same(&mut check, one, at);
                }
                for (m, morph) in mesh.morphs.iter().enumerate() {
                    if let Some(one) = morph.vertices {
                        let morphs = pointer_at(at, offset("Mesh", "MorphTargets") + 4);
                        same(&mut check, one, pointer_at(morphs, m * 20 + 8));
                    }
                }
            }
            if let (Some(one), true) = (mesh.topology, alone[i].1) {
                let at = pointer_at(at, offset("Mesh", "PrimaryTopology"));
                let own = &scene.topologies[one];
                for (name, own) in [
                    ("Indices", &own.indices),
                    ("SideToNeighborMap", &own.neighbors),
                ] {
                    let at = at.wrapping_add(offset("TriTopology", name));
                    if count(at) != own.len() || own.is_empty() {
                        continue;
                    }
                    let theirs = pointer_at(at, 4).cast::<[u8; 4]>();
                    let theirs = unsafe { slice::from_raw_parts(theirs, own.len()) };
                    let theirs = theirs.iter().map(|v| i32::from_le_bytes(*v));
                    check.that("triangles", theirs.eq(own.iter().copied()), || {
                        name.to_string()
                    });
                }
            }
            shared += usize::from(alone[i] != (true, true));
        }
        original.free(theirs.object);
    }
    println!("only {shared} meshes share something");
    check.finish();
}

#[test]
#[ignore = "needs GRANNY_DLL"]
fn binds_like_the_original() {
    let original = Original::load();
    let mut random: Random = Box::new(random(9));
    let mut check = Check::default();
    for case in 0..2_000 {
        check.place = format!("case {case}");
        let mut skeleton = |names: &[CString]| {
            let mut there = vec![0u8; names.len() * 164];
            let bones = names
                .iter()
                .zip(there.chunks_mut(164))
                .map(|(name, there)| {
                    let inverse_world: Matrix4 = std::array::from_fn(|i| match i {
                        3 | 7 | 11 => 0.0,
                        15 => 1.0,
                        _ => random() * 4.0 - 2.0,
                    });
                    there[..8].copy_from_slice(&(name.as_ptr() as usize).to_le_bytes());
                    let bytes = inverse_world.map(f32::to_le_bytes);
                    there[80..144].copy_from_slice(bytes.as_flattened());
                    Bone {
                        name: name.to_str().unwrap().to_string(),
                        inverse_world,
                        parent: None,
                        local: Transform::IDENTITY,
                        lod_error: 0.0,
                        extra: None,
                    }
                });
            let own = Skeleton {
                bones: bones.collect(),
                ..Default::default()
            };
            let mut head = vec![0u8; 40];
            head[8..12].copy_from_slice(&(names.len() as i32).to_le_bytes());
            head[12..20].copy_from_slice(&(there.as_ptr() as usize).to_le_bytes());
            (own, head, there)
        };
        let names = |letters: &str| -> Vec<CString> {
            let names = letters.chars().map(|c| CString::new(format!("Bone{c}")));
            names.map(Result::unwrap).collect()
        };
        let [first, second, used] = ["abcdef", "fedCba", "bADxfc"].map(names);
        let (from, from_there, _bones) = skeleton(&first);
        let (to, to_there, _other_bones) = skeleton(&second);
        let mut bindings = Vec::new();
        for name in &used {
            bindings.extend((name.as_ptr() as usize).to_le_bytes());
            bindings.extend([0; 36]);
        }
        let types = Types::standard();
        let mesh_type = types.named("Mesh").unwrap();
        let mut mesh = vec![0u8; types.size(mesh_type, 8)];
        let at = types.find(mesh_type, "BoneBindings", 8).unwrap().1;
        mesh[at..at + 4].copy_from_slice(&(used.len() as i32).to_le_bytes());
        mesh[at + 4..at + 12].copy_from_slice(&(bindings.as_ptr() as usize).to_le_bytes());
        let own = Mesh {
            bones: used
                .iter()
                .map(|name| BoneBinding {
                    name: name.to_str().unwrap().to_string(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let (own, _) = MeshBinding::new(&own, &from, &to);
        let binding = call!(&original, "GrannyNewMeshBinding", (
            mesh.as_ptr() => Address, from_there.as_ptr() => Address, to_there.as_ptr() => Address
        ) -> Address);
        let ends = [
            (
                &own.from,
                call!(&original, "GrannyGetMeshBindingFromBoneIndices", (binding => Address) -> Ints),
            ),
            (
                &own.to,
                call!(&original, "GrannyGetMeshBindingToBoneIndices", (binding => Address) -> Ints),
            ),
        ];
        for (own, theirs) in ends {
            let theirs = unsafe { slice::from_raw_parts(theirs, own.len()) };
            let same = own.iter().zip(theirs).all(|(a, b)| *a as i32 == *b);
            check.that("bones", same, || format!("{own:?} instead of {theirs:?}"));
        }

        let world: Vec<Matrix4> = to
            .bones
            .iter()
            .rev()
            .map(|bone| bone.inverse_world)
            .collect();
        let pose = call!(&original, "GrannyNewWorldPose", (world.len() as i32 => i32) -> Address);
        let room =
            call!(&original, "GrannyGetWorldPose4x4Array", (pose => Address) -> *mut Matrix4);
        unsafe { ptr::copy_nonoverlapping(world.as_ptr(), room, world.len()) };
        #[repr(C, align(16))]
        struct Room([Matrix4; 6]);
        let mut theirs = Room([[0.0; 16]; 6]);
        call!(&original, "GrannyBuildMeshBinding4x4Array", (
            binding => Address, pose => Address, 0 => i32, 6 => i32, theirs.0.as_mut_ptr().cast() => Out
        ) -> ());
        check.matrices("matrices", &own.matrices(&from, &world), theirs.0.as_ptr());
        call!(&original, "GrannyFreeWorldPose", (pose => Address) -> ());
        call!(&original, "GrannyFreeMeshBinding", (binding => Address) -> ());
    }
    check.finish();
}

fn int_at(at: Address, by: usize) -> i32 {
    unsafe { at.wrapping_add(by).cast::<i32>().read_unaligned() }
}

fn some_direction(random: &mut Random) -> [f32; 3] {
    let v = std::array::from_fn(|_| (random() * 3.0) as i32 as f32 - 1.0);
    let length = v.iter().map(|v: &f32| v * v).sum::<f32>().sqrt().max(1.0);
    v.map(|v| v / length + random() * 0.0005)
}

#[test]
#[ignore = "needs GRANNY_DLL"]
fn builds_like_the_original() {
    let original = Original::load();
    let types = Types::standard();
    let [vertex_type, topology_type] =
        ["VertexData", "TriTopology"].map(|n| types.named(n).unwrap());
    let mut random: Random = Box::new(random(21));
    let mut check = Check::default();
    for case in 0..6_000 {
        let (points, bones) = (
            3 + (random() * 40.0) as usize,
            1 + (random() * 12.0) as usize,
        );
        let triangles = 1 + (random() * 60.0) as usize;
        let room = 2 + (random() * 5.0) as usize;
        let columns = some_columns(&mut random, room);
        let layout = Layout::new(&columns);
        let spatial = [
            "Position",
            "Normal",
            "Tangent",
            "Binormal",
            "TangentBinormalCross",
            "BoneWeights",
            "BoneIndices",
        ];
        let others = columns
            .iter()
            .filter(|c| !spatial.contains(&c.name.as_str()))
            .count();
        let mode = (random() * 4.0) as usize;
        let (keep_apart, tangents) = (mode == 0, mode > 1);
        let (keep_empty, split) = (random() < 0.3, random() < 0.7);
        let cosine = if random() < 0.5 { 0.25 } else { random() };
        let mut tolerances = Tolerances::default();
        if random() < 0.5 {
            tolerances.normal = random();
            tolerances.other = random();
            tolerances.tangent = random();
            tolerances.binormal = random();
            tolerances.cross = random();
        }
        check.place = format!("case {case}, {tangents} {split} {cosine} {columns:?}");

        let materials = 4;
        let there = call!(&original, "GrannyBeginMesh", (
            points as i32 => i32, triangles as i32 => i32, materials => i32, bones as i32 => i32, layout.0.as_ptr() => Address
        ) -> Address);
        for (function, tolerance) in [
            ("GrannySetNormalTolerance", tolerances.normal),
            ("GrannySetTangentTolerance", tolerances.tangent),
            ("GrannySetBinormalTolerance", tolerances.binormal),
            ("GrannySetTangentBinormalCrossTolerance", tolerances.cross),
        ] {
            call!(&original, function, (there => Address, tolerance => f32) -> ());
        }
        for i in 0..others {
            call!(&original, "GrannySetChannelTolerance", (there => Address, i as i32 => i32, tolerances.other => f32) -> ());
        }
        if keep_apart {
            call!(&original, "GrannyDisableVertexMerging", (there => Address) -> ());
        }
        if keep_empty {
            call!(&original, "GrannyPreserveEmptyMaterialGroups", (there => Address) -> ());
        }
        if !split {
            call!(&original, "GrannyDisableTangentVertexSplits", (there => Address) -> ());
        }
        call!(&original, "GrannySetTangentMergingTolerance", (there => Address, cosine => f32) -> ());

        let mut own = MeshBuilder::new(columns, &tolerances);
        (own.keep_apart, own.keep_empty) = (keep_apart, keep_empty);
        for _ in 0..points {
            let position: [f32; 3] =
                std::array::from_fn(|_| (random() * 20.0 - 10.0).round() / 2.0);
            let weights: Vec<(usize, f32)> = (0..(random() * 6.0) as usize)
                .map(|_| {
                    (
                        (random() * bones as f32) as usize,
                        (random() * 4.0).round() / 4.0 * random(),
                    )
                })
                .collect();
            let [x, y, z] = position;
            call!(&original, "GrannySetPosition", (there => Address, x => f32, y => f32, z => f32) -> ());
            for &(bone, weight) in &weights {
                call!(&original, "GrannyAddWeight", (there => Address, bone as i32 => i32, weight => f32) -> ());
            }
            call!(&original, "GrannyPushVertex", (there => Address) -> ());
            own.point(position, &weights).unwrap();
        }
        let mut materials_of = Vec::new();
        for t in 0..triangles {
            let material = (random() * materials as f32) as usize;
            let corners: [Corner; 3] = std::array::from_fn(|_| Corner {
                point: (random() * points as f32) as usize,
                normal: some_direction(&mut random),
                tangent: some_direction(&mut random),
                binormal: some_direction(&mut random),
                cross: some_direction(&mut random),
                others: (0..others)
                    .map(|_| std::array::from_fn(|_| (random() * 3.0).round() / 4.0))
                    .collect(),
            });
            for (i, corner) in corners.iter().enumerate() {
                let i = i as i32;
                call!(&original, "GrannySetVertexIndex", (there => Address, i => i32, corner.point as i32 => i32) -> ());
                call!(&original, "GrannySetPolygonIndexForVertex", (there => Address, i => i32, i => i32) -> ());
                let [x, y, z] = corner.normal;
                call!(&original, "GrannySetNormal", (there => Address, i => i32, x => f32, y => f32, z => f32) -> ());
                let [x, y, z] = corner.tangent;
                call!(&original, "GrannySetTangent", (there => Address, i => i32, x => f32, y => f32, z => f32) -> ());
                let [x, y, z] = corner.binormal;
                call!(&original, "GrannySetBinormal", (there => Address, i => i32, x => f32, y => f32, z => f32) -> ());
                let [x, y, z] = corner.cross;
                call!(&original, "GrannySetTangentBinormalCross", (there => Address, i => i32, x => f32, y => f32, z => f32) -> ());
                for (c, values) in corner.others.iter().enumerate() {
                    call!(&original, "GrannySetChannel", (there => Address, i => i32, c as i32 => i32, values.as_ptr() => In, 4 => i32) -> ());
                }
            }
            call!(&original, "GrannySetPolygonForVertex", (there => Address, t as i32 => i32) -> ());
            call!(&original, "GrannySetMaterial", (there => Address, material as i32 => i32) -> ());
            call!(&original, "GrannyPushTriangle", (there => Address) -> ());
            call!(&original, "GrannyPushPolygon", (there => Address) -> ());
            materials_of.push(material);
            let vertices = own.triangle(material, &corners).unwrap();
            own.outline(&vertices);
        }
        if tangents {
            own.find_tangents(split.then_some(cosine), cosine);
            call!(&original, "GrannyGenerateTangentSpaceFromUVs", (there => Address) -> ());
        }
        let last = own.point_of(own.vertex_count() - 1);
        let last_there = call!(&original, "GrannyGetOriginalVertex", (there => Address, own.vertex_count() as i32 - 1 => i32) -> i32);
        check.that("points", last as i32 == last_there, || {
            format!("{last} instead of {last_there}")
        });

        let mut ends = [ptr::null::<u8>(); 2];
        let [vertices, topology] = &mut ends;
        call!(&original, "GrannyEndMesh", (there => Address, vertices as *mut Address => *mut Address, topology as *mut Address => *mut Address) -> bool);
        let [vertices, topology] = ends;
        let (own_vertices, own_topology) =
            own.finish(if keep_empty { materials as usize } else { 0 });
        let count = int_at(
            vertices,
            types.find(vertex_type, "Vertices", 8).unwrap().1 + 8,
        );
        let rows = &own_vertices.rows;
        check.that("counts", rows.len() == count as usize, || {
            format!("{} instead of {count}", rows.len())
        });
        if rows.len() == count as usize {
            let data = pointer_at(
                vertices,
                types.find(vertex_type, "Vertices", 8).unwrap().1 + 12,
            );
            let data = unsafe { slice::from_raw_parts(data, rows.data.len()) };
            let what = if tangents {
                "vertices with tangents"
            } else {
                "vertices"
            };
            same_rows(&mut check, what, rows, data);
        }
        let groups: Vec<i32> = own_topology
            .groups
            .iter()
            .flat_map(|g| [g.material, g.first, g.count])
            .collect();
        let lists: [(&'static str, &[i32], usize); 7] = [
            ("Groups", &groups, 3),
            ("Indices", &own_topology.indices, 1),
            ("VertexToVertexMap", &own_topology.twins, 1),
            ("VertexToTriangleMap", &own_topology.triangles, 1),
            ("SideToNeighborMap", &own_topology.neighbors, 1),
            ("PolygonIndexStarts", &own_topology.polygon_starts, 1),
            ("PolygonIndices", &own_topology.polygons, 1),
        ];
        for (name, own, size) in lists {
            // Without merging the original's circles are broken.
            if keep_apart && name == "VertexToVertexMap" {
                continue;
            }
            let at = types.find(topology_type, name, 8).unwrap().1;
            let count = int_at(topology, at) as usize * size;
            let data = pointer_at(topology, at + 4);
            let mut theirs: Vec<i32> = (0..count).map(|i| int_at(data, i * 4)).collect();
            if name == "VertexToTriangleMap" {
                // The original's are from before it sorted the triangles by material.
                let mut order: Vec<usize> = (0..triangles).collect();
                order.sort_by_key(|&i| (materials_of[i], triangles - i));
                let new = |old: i32| {
                    order
                        .iter()
                        .position(|&i| i as i32 == old)
                        .map_or(-1, |i| i as i32)
                };
                theirs = theirs.into_iter().map(new).collect();
            }
            check.that(name, own == theirs, || {
                format!("{own:?} instead of {theirs:?}")
            });
        }
        let to: Vec<i32> = (0..own_topology.groups.len() as i32)
            .map(|i| i * 3 % 7)
            .collect();
        let mut own_topology = own_topology;
        own_topology.change_materials(&to);
        call!(&original, "GrannyRemapTopologyMaterials", (topology => Address, to.len() as i32 => i32, to.as_ptr() => Ints) -> ());
        let at = pointer_at(
            topology,
            types.find(topology_type, "Groups", 8).unwrap().1 + 4,
        );
        let good = own_topology.groups.iter().enumerate();
        let good = good
            .into_iter()
            .all(|(i, group)| group.material == int_at(at, i * 12));
        check.that("other materials", good, || {
            format!("{:?}", own_topology.groups)
        });

        // The triangles are in the same piece of memory.
        original.free(vertices);
    }
    check.finish();
}

/// The columns of a type in the original's memory.
fn columns_at(mut at: Address) -> Vec<Column> {
    let mut columns = Vec::new();
    while let Some(kind) = Kind::from_code(int_at(at, 0) as u32) {
        let name = unsafe { std::ffi::CStr::from_ptr(pointer_at(at, 4).cast()) };
        let width = int_at(at, 20).max(1) as usize;
        columns.push(Column::new(name.to_str().unwrap(), kind, width));
        at = at.wrapping_add(44);
    }
    columns
}

#[test]
#[ignore = "needs GRANNY_DLL"]
fn poses_like_the_original() {
    let original = Original::load();
    let mut random: Random = Box::new(random(33));
    let mut check = Check {
        rough: true,
        ..Default::default()
    };
    let kinds = [
        ("PN33", "PN33", 2),
        ("PNG333", "PNG333", 3),
        ("PNGB3333", "PNGB3333", 4),
        ("PWT322", "PT32", 1),
        ("PWN313", "PN33", 2),
        ("PWN323", "PN33", 2),
        ("PWN343", "PN33", 2),
        ("PWNG3133", "PNG333", 3),
        ("PWNG3233", "PNG333", 3),
        ("PWNG3433", "PNG333", 3),
        ("PWNGB31333", "PNGB3333", 4),
        ("PWNGB32333", "PNGB3333", 4),
        ("PWNGB34333", "PNGB3333", 4),
        ("PWNGBT343332", "PNGBT33332", 4),
    ];
    for (from, to, kind) in kinds {
        check.place = format!("{from} to {to}");
        let [from, to] =
            [from, to].map(|name| original.exported_type(&format!("Granny{name}VertexType")));
        let deformer = call!(&original, "GrannyNewMeshDeformer", (from => Address, to => Address, kind => i32, 0 => i32) -> Address);
        check.that("found", !deformer.is_null(), String::new);
        if deformer.is_null() {
            continue;
        }
        let (columns, new) = (columns_at(from), columns_at(to));
        for _ in 0..300 {
            let mut rows = some_rows(&mut random, columns.clone());
            let ids: Vec<[i32; 4]> = (0..rows.len())
                .map(|_| std::array::from_fn(|_| (random() * 8.0) as i32))
                .collect();
            rows.set_integers("BoneIndices", &ids);
            #[repr(C, align(16))]
            struct Bones([Matrix4; 8]);
            let bones = Bones(std::array::from_fn(|_| {
                std::array::from_fn(|i| match i {
                    3 | 7 | 11 => 0.0,
                    15 => 1.0,
                    _ => random() * 4.0 - 2.0,
                })
            }));
            let mut own = rows.clone();
            own.pose_vertices(&bones.0).unwrap();
            let own = own.converted(new.clone());
            // Here the original leaves out the texture coordinates.
            let end = if kind == 1 { 12 } else { own.step() };
            let mut theirs = vec![0u8; own.data.len() + 64];
            let start = theirs.as_ptr().align_offset(16);
            let mut source = vec![0u8; rows.data.len() + 64];
            let source_start = source.as_ptr().align_offset(16);
            source[source_start..][..rows.data.len()].copy_from_slice(&rows.data);
            let indices: [i32; 8] = std::array::from_fn(|i| i as i32);
            call!(&original, "GrannyDeformVertices", (
                deformer => Address, indices.as_ptr() => Ints, bones.0.as_ptr().cast() => In, rows.len() as i32 => i32,
                source[source_start..].as_ptr() => Address, theirs[start..].as_mut_ptr() => *mut u8
            ) -> ());
            let mut theirs = theirs[start..][..own.data.len()].to_vec();
            let rows = theirs
                .chunks_mut(own.step())
                .zip(own.data.chunks(own.step()));
            rows.for_each(|(theirs, own)| theirs[end..].copy_from_slice(&own[end..]));
            same_rows(&mut check, "posed", &own, &theirs);
        }
        call!(&original, "GrannyFreeMeshDeformer", (deformer => Address) -> ());
    }
    check.finish();
}

#[test]
#[ignore = "needs GRANNY_DLL and GRANNY_FILES"]
fn measures_tracks_like_the_original() {
    let original = Original::load();
    let types = Types::standard();
    let info = types.named("FileInfo").unwrap();
    let target = original.exported_type("GrannyFileInfoType");
    let mut check = Check::default();
    let list = |name: &str| types.find(info, name, 8).unwrap().1 + 4;
    let mut left = 400;
    for path in common::files() {
        let data = fs::read(&path).unwrap();
        let file = File::read(&data, Limits::default()).unwrap();
        let tree = Tree::with_budget(&file, usize::MAX);
        if path.extension().unwrap() != "gr2" || numbered(&tree) || left == 0 {
            continue;
        }
        let ours = convert(&tree, &types, info).unwrap();
        let ours = Tree::with_budget(&ours, usize::MAX);
        let scene = Scene::read(&ours.root().unwrap()).unwrap();
        let loaded = original.read(&data).unwrap();
        let theirs = original.convert_tree(loaded.root(), target);
        let there = |name: &str, i: usize| pointer_at(pointer_at(theirs.object, list(name)), i * 8);
        for (a, animation) in scene.animations.iter().enumerate() {
            for (m, model) in scene.models.iter().enumerate() {
                let (Some(group), Some(skeleton)) =
                    (animation.group_for_model(&model.name), model.skeleton)
                else {
                    continue;
                };
                let skeleton = &scene.skeletons[skeleton];
                // Each bone at each step takes all other bones.
                let steps = animation.duration / animation.time_step;
                if steps * (skeleton.bones.len() as f32).powi(2) > 1e6 {
                    continue;
                }
                for (b, mesh) in model.meshes.iter().enumerate() {
                    let Some(mesh) = mesh.map(|mesh| &scene.meshes[mesh]) else {
                        continue;
                    };
                    if left == 0 {
                        break;
                    }
                    left -= 1;
                    check.place = format!("{}, {}", path.display(), mesh.name);
                    let (binding, _) = MeshBinding::new(mesh, skeleton, skeleton);
                    let own = animation.lod_errors(group, skeleton, &[(mesh, binding.clone())]);

                    let model = there("Models", m);
                    let of = types.named("Model").unwrap();
                    let bindings = types.find(of, "MeshBindings", 8).unwrap().1 + 4;
                    let mesh = pointer_at(pointer_at(model, bindings), b * 8);
                    let bones = pointer_at(model, 8);
                    let binding = call!(&original, "GrannyNewMeshBinding", (mesh => Address, bones => Address, bones => Address) -> Address);
                    let animation = there("Animations", a);
                    let builder = call!(&original, "GrannyCalculateAnimationLODBegin", (animation => Address, 1.0 => f32) -> Address);
                    call!(&original, "GrannyCalculateAnimationLODAddMeshBinding", (
                        builder => Address, model => Address, binding => Address, 1.0 => f32
                    ) -> ());
                    call!(&original, "GrannyCalculateAnimationLODEnd", (builder => Address) -> ());
                    let group = pointer_at(pointer_at(animation, 24), group * 8);
                    let errors = pointer_at(group, 36);
                    let errors: Vec<f32> = (0..own.len())
                        .map(|i| f32::from_bits(int_at(errors, i * 4) as u32))
                        .collect();
                    for (i, (own, error)) in own.iter().zip(errors).enumerate() {
                        check.place = format!("{}, track {i}", path.display());
                        check.floats("errors", &[*own], &[error]);
                    }
                    call!(&original, "GrannyFreeMeshBinding", (binding => Address) -> ());
                }
            }
        }
    }
    println!("only {left} meshes left");
    check.finish();
}
