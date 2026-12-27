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
