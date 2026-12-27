//! Turning bones to reach something, and cameras, next to the original's.

#![cfg(windows)]

mod common;

use std::collections::HashSet;
use std::ffi::{CString, c_char};
use std::{fs, ptr};

use common::bench::{Address, Aligned, Bench, Check, In, Ints, Out, TheirPose, pointer_at};
use common::both::numbered;
use common::original::{Original, call};
use common::random;
use trove_rig::camera::{Camera, Depth, View, allowed_error, likely_shape};
use trove_rig::convert::convert;
use trove_rig::ik::{Aim, Bend, Posing, Reach};
use trove_rig::material::{Material, Surface, map_named};
use trove_rig::matrix::Matrix4;
use trove_rig::{File, Limits, Skeleton, Tree, Types, WorldPose, quaternion};

struct Pair<'a> {
    pose: trove_rig::Pose,
    world: WorldPose,
    root: Aligned,
    their_pose: TheirPose<'a>,
    their_world: Address,
}

impl<'a> Pair<'a> {
    fn new(bench: &mut Bench<'a>, skeleton: &Skeleton, theirs: Address) -> Self {
        let count = skeleton.bones.len();
        let original = bench.original;
        let root = bench.some_root();
        let (mut pose, their_pose) = bench.some_pose(skeleton, theirs, None);
        if (bench.random)() < 0.5 {
            pose.rest(skeleton, 0..count);
            call!(original, "GrannyBuildRestLocalPose", (theirs => Address, 0 => i32, count as i32 => i32, their_pose.1 => Address) -> ());
        }
        let mut world = WorldPose::new(count);
        world.build(skeleton, &pose, &root.0, 0..count);
        let their_world = call!(original, "GrannyNewWorldPose", (count as i32 => i32) -> Address);
        call!(original, "GrannyBuildWorldPose", (
            theirs => Address, 0 => i32, count as i32 => i32, their_pose.1 => Address,
            root.0.as_ptr() => In, their_world => Address
        ) -> ());
        Self {
            pose,
            world,
            root,
            their_pose,
            their_world,
        }
    }

    fn check(&self, bench: &mut Bench, what: &'static str) {
        let original = bench.original;
        let matrices = call!(original, "GrannyGetWorldPose4x4Array", (self.their_world => Address) -> *const Matrix4);
        // The original has its own cosine, which has another last bit for a few angles.
        bench.check.rough = true;
        bench.check.pose(what, &self.pose, &self.their_pose);
        bench.check.matrices(what, &self.world.bones, matrices);
        call!(original, "GrannyFreeWorldPose", (self.their_world => Address) -> ());
    }

    fn posing<'b>(&'b mut self, skeleton: &'b Skeleton) -> Posing<'b> {
        Posing {
            skeleton,
            pose: &mut self.pose,
            world: &mut self.world,
            root: self.root.0,
        }
    }
}

fn bones(bench: &mut Bench, skeleton: &Skeleton, theirs: Address) {
    let original = bench.original;
    let count = skeleton.bones.len();
    let end = (0..20)
        .map(|_| bench.pick(count))
        .max_by_key(|&bone| skeleton.upwards(bone, None).count())
        .unwrap();
    let all: Vec<_> = skeleton.upwards(end, None).collect();
    let mut row = |scale: f32| [0; 3].map(|_| ((bench.random)() * 2.0 - 1.0) * scale);
    let (offset, near) = (row(1.0), row(8.0));
    let [direction, normal, up, level] = [row(1.0), row(1.0), row(1.0), row(1.0)].map(|v| {
        let length = v.iter().map(|v| v * v).sum::<f32>().sqrt();
        v.map(|v| v / length)
    });
    let target_from = |pair: &Pair| [0, 1, 2].map(|i| pair.world.bones[end][12 + i] + near[i]);

    if all.len() > 1 {
        let links = 1 + bench.pick(all.len() - 1);
        let chain = &all[..=links];
        let numbers: Vec<_> = chain.iter().map(|&i| i as i32).collect();
        let every: Vec<_> = all.iter().map(|&i| i as i32).collect();
        for kind in 0..3 {
            let mut pair = Pair::new(bench, skeleton, theirs);
            let reach = Reach {
                offset: if kind == 2 { [0.0; 3] } else { offset },
                target: target_from(&pair),
                // The oldest one rounds the parts of the way differently.
                rounds: if kind == 2 {
                    1 << bench.pick(4)
                } else {
                    1 + bench.pick(9)
                },
                gradual: kind == 2 || bench.pick(2) == 1,
            };
            let (pose, world, root) = (pair.their_pose.1, pair.their_world, pair.root.0.as_ptr());
            let mut posing = pair.posing(skeleton);
            let (name, detailed) =
                [("IK", true), ("IK, one chain", true), ("IK, simple", false)][kind];
            if kind == 1 {
                posing.reach_in_chain(&reach, chain, &all);
                call!(original, "GrannyIKUpdateChainDetailed", (
                    numbers.len() as i32 => i32, numbers.as_ptr() => Ints, every.len() as i32 => i32, every.as_ptr() => Ints,
                    offset.as_ptr() => In, reach.target.as_ptr() => In, i32::from(reach.gradual) => i32, reach.rounds as i32 => i32,
                    theirs => Address, root => In, pose => Address, world => Address
                ) -> ());
            } else {
                posing.reach(&reach, chain);
                if detailed {
                    call!(original, "GrannyIKUpdateDetailed", (
                        numbers.len() as i32 => i32, numbers.as_ptr() => Ints, offset.as_ptr() => In, reach.target.as_ptr() => In,
                        i32::from(reach.gradual) => i32, reach.rounds as i32 => i32, theirs => Address, root => In,
                        pose => Address, world => Address
                    ) -> ());
                } else {
                    call!(original, "GrannyIKUpdate", (
                        links as i32 => i32, end as i32 => i32, reach.target.as_ptr() => In, reach.rounds as i32 => i32,
                        theirs => Address, root => In, pose => Address, world => Address
                    ) -> ());
                }
            }
            pair.check(bench, name);
        }
    }
    if all.len() > 2 {
        for near in [false, true] {
            let mut pair = Pair::new(bench, skeleton, theirs);
            let mut target = target_from(&pair);
            if near {
                let upper = pair.world.bones[all[2]];
                target = [0, 1, 2].map(|i| (target[i] - upper[12 + i]) * 0.2 + upper[12 + i]);
            }
            let bend = Bend {
                target,
                normal,
                slow_from: (bench.random)() * 0.2,
                slow_by: (bench.random)(),
            };
            let own = pair.posing(skeleton).bend(&bend, end);
            let good = call!(original, "GrannyIKUpdate2Bone", (
                end as i32 => i32, bend.target.as_ptr() => In, normal.as_ptr() => In, theirs => Address,
                pair.root.0.as_ptr() => In, pair.their_pose.1 => Address, pair.their_world => Address,
                bend.slow_from => f32, bend.slow_by => f32
            ) -> bool);
            bench
                .check
                .that("bending", own == good, || format!("{own}"));
            pair.check(bench, "bent");
        }
    }
    let mut pair = Pair::new(bench, skeleton, theirs);
    let target = target_from(&pair);
    pair.posing(skeleton).point_at(end, &direction, &target);
    call!(original, "GrannyIKOrientTowards", (
        end as i32 => i32, direction.as_ptr() => In, target.as_ptr() => In, theirs => Address, pair.their_pose.1 => Address,
        pair.root.0.as_ptr() => In, pair.their_world => Address
    ) -> bool);
    pair.check(bench, "pointed");

    let mut pair = Pair::new(bench, skeleton, theirs);
    let to = quaternion::to_matrix(&quaternion::around(&direction, near[0]));
    pair.posing(skeleton).orient(end, &to);
    call!(original, "GrannyIKOrientMatch", (
        end as i32 => i32, to.as_ptr() => In, theirs => Address, pair.their_pose.1 => Address,
        pair.root.0.as_ptr() => In, pair.their_world => Address
    ) -> bool);
    // It leaves the matrices to the caller.
    call!(original, "GrannyUpdateWorldPoseChildren", (
        theirs => Address, end as i32 => i32, pair.their_pose.1 => Address, pair.root.0.as_ptr() => In, pair.their_world => Address
    ) -> ());
    pair.check(bench, "oriented");

    // The original wants more bones before the head than it turns.
    let most = all.len().min(end.saturating_sub(1)).min(32);
    if most > 0 {
        let mut pair = Pair::new(bench, skeleton, theirs);
        let links = 1 + bench.pick(most);
        let forward = if bench.pick(8) == 0 {
            offset
        } else {
            direction
        };
        let aim = Aim {
            links,
            still: bench.pick(links),
            offset: if bench.pick(4) == 0 {
                [0.0; 3]
            } else {
                offset.map(|v| v * 0.3)
            },
            forward,
            level,
            up,
            target: [0, 1, 2].map(|i| pair.world.bones[end][12 + i] + near[i] * 3.0),
        };
        let own = pair.posing(skeleton).aim(&aim, end);
        let good = call!(original, "GrannyIKAimAt", (
            end as i32 => i32, links as i32 => i32, aim.still as i32 => i32, aim.offset.as_ptr() => In, forward.as_ptr() => In,
            level.as_ptr() => In, up.as_ptr() => In, aim.target.as_ptr() => In, theirs => Address,
            pair.their_pose.1 => Address, pair.root.0.as_ptr() => In, pair.their_world => Address
        ) -> bool);
        // The original divides 0 by 0 where the last bones have no length.
        let lost = all[..links].iter().any(|&bone| {
            let turn = pair.their_pose.bone(bone).1.orientation;
            turn.iter().any(|v| v.is_nan())
        });
        if !lost {
            bench
                .check
                .that("aiming", own == good, || format!("{own}, {good}, {aim:?}"));
        }
        if own && good && !lost {
            pair.check(bench, "aimed");
        } else {
            call!(original, "GrannyFreeWorldPose", (pair.their_world => Address) -> ());
        }
    }
}

#[test]
#[ignore = "needs GRANNY_DLL and GRANNY_FILES"]
fn moves_like_the_original() {
    let original = Original::load();
    let types = Types::standard();
    let info = types.named("FileInfo").unwrap();
    let target = original.exported_type("GrannyFileInfoType");
    let mut bench = Bench {
        original: &original,
        check: Check::default(),
        random: Box::new(random(11)),
    };
    let mut seen = HashSet::new();
    for path in common::files() {
        let data = fs::read(&path).unwrap();
        let file = File::read(&data, Limits::default()).unwrap();
        let tree = Tree::with_budget(&file, usize::MAX);
        if path.extension().unwrap() != "gr2" || numbered(&tree) {
            continue;
        }
        let ours = convert(&tree, &types, info).unwrap();
        let ours = Tree::with_budget(&ours, usize::MAX);
        let list = ours.root().unwrap().list("Skeletons").unwrap();
        if list.is_empty() {
            continue;
        }
        let loaded = original.read(&data).unwrap();
        let theirs = original.convert_tree(loaded.root(), target);
        let (_, at) = types.find(info, "Skeletons", 8).unwrap();
        let skeletons = pointer_at(theirs.object, at + 4);
        for (i, object) in list.iter().enumerate() {
            bench.check.place = format!("{}, skeleton {i}", path.display());
            let skeleton = Skeleton::read(&object.unwrap()).unwrap();
            if skeleton.bones.is_empty() || !seen.insert(format!("{skeleton:?}")) {
                continue;
            }
            for _ in 0..10 {
                bones(&mut bench, &skeleton, pointer_at(skeletons, i * 8));
            }
        }
        original.free(theirs.object);
    }
    println!("{} skeletons", seen.len());
    let all: usize = bench.check.counts.values().map(|counts| counts[0]).sum();
    assert!(bench.check.only_close < all / 1000);
    bench.check.finish();
}

/// The numbers of a camera the way the original has them.
fn words(camera: &Camera, view: &View) -> Vec<u32> {
    let mut all: Vec<f32> = vec![
        camera.screen,
        camera.resolution,
        camera.window,
        camera.angle,
        camera.near,
        camera.far,
        camera.depth_offset,
    ];
    let number = |v: i32| f32::from_bits(v as u32);
    all.extend([number(camera.depth as i32), 0.0, 0.0, 0.0, 0.0, 1.0]);
    all.extend(camera.orientation);
    all.extend(camera.position);
    all.extend(camera.turn);
    all.extend(camera.offset);
    for m in [
        view.view,
        view.inverse_view,
        view.projection,
        view.inverse_projection,
    ] {
        all.extend(m);
    }
    all.extend(camera.mirror.map(|mirror| number(mirror.into())));
    all.iter().map(|v| v.to_bits()).collect()
}

#[test]
#[ignore = "needs GRANNY_DLL"]
fn looks_like_the_original() {
    let original = Original::load();
    let mut check = Check::default();
    let mut random = random(3);
    let floats = |words: &[u32]| words.iter().map(|&v| f32::from_bits(v)).collect::<Vec<_>>();
    let mut theirs = vec![0u32; 98];
    call!(&original, "GrannyInitializeDefaultCamera", (theirs.as_mut_ptr() => *mut u32) -> ());
    let camera = Camera::default();
    let mut ours = words(&camera, &camera.view());
    ours[8] = 1;
    check.floats("camera", &floats(&ours), &floats(&theirs));
    for case in 0..20000 {
        check.place = format!("case {case}");
        let mut row = |scale: f32| [0; 3].map(|_| (random() * 2.0 - 1.0) * scale);
        let (axis, point, by) = (row(1.0), row(200.0), row(5.0));
        let length = axis.iter().map(|v| v * v).sum::<f32>().sqrt();
        let normal = axis.map(|v| v / length);
        let mut camera = Camera {
            orientation: quaternion::to_matrix(&quaternion::around(&normal, by[0])),
            position: row(50.0),
            turn: row(3.0),
            offset: row(20.0),
            ..Camera::default()
        };
        camera.mirror = row(1.0).map(|v| v > 0.6);
        camera.screen = 0.5 + random() * 2.0;
        camera.resolution = 0.5 + random() * 2.0;
        camera.window = 0.5 + random() * 2.0;
        camera.angle = 0.2 + random() * 2.0;
        camera.near = 0.1 + random() * 5.0;
        camera.far = if random() < 0.2 {
            0.0
        } else {
            100.0 + random() * 1000.0
        };
        camera.depth_offset = random() * 0.01;
        camera.depth = [
            Depth::ZeroToOne,
            Depth::MinusOneToOne,
            Depth::MinusOneToZero,
        ][(random() * 3.0) as usize];
        if camera.depth == Depth::MinusOneToZero && camera.far == 0.0 {
            continue;
        }
        let view = camera.view();
        let mut theirs = words(
            &camera,
            &View {
                view: [0.0; 16],
                inverse_view: [0.0; 16],
                projection: [0.0; 16],
                inverse_projection: [0.0; 16],
                ..view
            },
        );
        call!(&original, "GrannyBuildCameraMatrices", (theirs.as_mut_ptr() => *mut u32) -> ());
        check.floats("view", &floats(&words(&camera, &view)), &floats(&theirs));
        let at: In = theirs.as_ptr().cast();
        let [width, height] = [100.0 + random() * 2000.0, 100.0 + random() * 1000.0];
        let mouse = [random() * width, random() * height, random()];
        let mut out = [[0.0f32; 3]; 2];
        call!(&original, "GrannyWorldSpaceToWindowSpace", (at => In, width => f32, height => f32, point.as_ptr() => In, out[0].as_mut_ptr() => Out) -> ());
        check.floats(
            "to a window",
            &view.to_window([width, height], point),
            &out[0],
        );
        call!(&original, "GrannyWindowSpaceToWorldSpace", (at => In, width => f32, height => f32, mouse.as_ptr() => In, out[0].as_mut_ptr() => Out) -> ());
        check.floats(
            "from a window",
            &view.from_window([width, height], mouse),
            &out[0],
        );
        call!(&original, "GrannyGetPickingRay", (
            at => In, width => f32, height => f32, mouse[0] => f32, mouse[1] => f32, out[0].as_mut_ptr() => Out, out[1].as_mut_ptr() => Out
        ) -> ());
        check.floats(
            "ray",
            &[
                view.position(),
                view.ray([width, height], [mouse[0], mouse[1]]),
            ]
            .concat(),
            &out.concat(),
        );
        for through in [None, Some(&point)] {
            call!(&original, "GrannyGetCameraRelativePlanarBases", (
                at => In, through.is_some() => bool, normal.as_ptr() => In, point.as_ptr() => In, out[0].as_mut_ptr() => Out, out[1].as_mut_ptr() => Out
            ) -> ());
            check.floats(
                "on a plane",
                &view.on_plane(&normal, through).concat(),
                &out.concat(),
            );
        }
        let minus = |v: [f32; 3]| v.map(|v| -v);
        for (name, own) in [
            ("GrannyGetCameraLocation", view.position()),
            ("GrannyGetCameraRight", view.right()),
            ("GrannyGetCameraLeft", minus(view.right())),
            ("GrannyGetCameraUp", view.up()),
            ("GrannyGetCameraDown", minus(view.up())),
            ("GrannyGetCameraBack", view.back()),
            ("GrannyGetCameraForward", minus(view.back())),
        ] {
            call!(&original, name, (at => In, out[0].as_mut_ptr() => Out) -> ());
            check.floats("directions", &own, &out[0]);
        }
        let at: Out = theirs.as_mut_ptr().cast();
        camera.include(&point);
        call!(&original, "GrannyEnsureCameraSeesPoint", (at => Out, point.as_ptr() => In) -> ());
        check.floats(
            "sees a point",
            &floats(&words(&camera, &view)),
            &floats(&theirs),
        );
        // Going uses the matrices as they are.
        call!(&original, "GrannyBuildCameraMatrices", (at => Out) -> ());
        let view = camera.view();
        camera.go(by);
        call!(&original, "GrannyMoveCameraRelative", (at => Out, by[0] => f32, by[1] => f32, by[2] => f32) -> ());
        check.floats("going", &floats(&words(&camera, &view)), &floats(&theirs));
        let pixels = random() * 4.0;
        let error = call!(&original, "GrannyFindAllowedLODError", (pixels => f32, height as i32 => i32, camera.angle => f32, width => f32) -> f32);
        check.floats(
            "allowed error",
            &[allowed_error(pixels, height as usize, camera.angle, width)],
            &[error],
        );
        let shape = call!(&original, "GrannyGetMostLikelyPhysicalAspectRatio", (width as i32 => i32, height as i32 => i32) -> f32);
        check.floats(
            "shape",
            &[likely_shape(width as usize, height as usize)],
            &[shape],
        );
    }
    check.finish();
}

#[test]
#[ignore = "needs GRANNY_DLL"]
fn finds_textures_like_the_original() {
    let original = Original::load();
    let mut check = Check::default();
    let mut random = random(8);
    let all = [
        Surface::Ambient,
        Surface::Diffuse,
        Surface::Specular,
        Surface::Glow,
        Surface::Opacity,
        Surface::Bump,
        Surface::Reflection,
        Surface::Refraction,
        Surface::Displacement,
    ];
    let names: Vec<_> = all
        .iter()
        .flat_map(|surface| surface.names())
        .chain(&["other"])
        .collect();
    for case in 0..20000 {
        check.place = format!("case {case}");
        let mut pick = |count: usize| (random() * count as f32) as usize;
        let count = 1 + pick(6);
        let materials: Vec<_> = (0..count)
            .map(|i| Material {
                maps: (0..pick(4))
                    .map(|_| {
                        let name = names[pick(names.len())];
                        let name = if pick(3) == 0 {
                            name.to_uppercase()
                        } else {
                            name.to_string()
                        };
                        // In a circle, the original may find another one.
                        (
                            name,
                            (i + 1 < count && pick(6) > 0).then(|| i + 1 + pick(count - i - 1)),
                        )
                    })
                    .collect(),
                texture: (pick(3) == 0).then_some(i),
                ..Material::default()
            })
            .collect();
        // A material: name, number of maps, maps, texture and more. Only the address of a texture is looked at.
        let mut blocks = vec![[0u8; 44]; count];
        let start = blocks.as_mut_ptr();
        let address = |i: usize| start.wrapping_add(i).cast::<u8>().cast_const();
        let mut kept = Vec::new();
        for (i, material) in materials.iter().enumerate() {
            let mut maps = Vec::new();
            for (name, map) in &material.maps {
                let name = CString::new(name.as_str()).unwrap();
                maps.extend([name.as_ptr().cast(), map.map_or(ptr::null(), address)]);
                kept.push(name);
            }
            let block = &mut blocks[i];
            block[8..12].copy_from_slice(&(material.maps.len() as i32).to_le_bytes());
            block[12..20].copy_from_slice(&(maps.leak().as_ptr() as usize).to_le_bytes());
            block[20..28].copy_from_slice(
                &material
                    .texture
                    .map_or(0, |i| address(i) as usize)
                    .to_le_bytes(),
            );
        }
        let place = |found: Address| (0..count).find(|&i| address(i) == found);
        let first = address(0);
        for (i, &surface) in all.iter().enumerate() {
            let found = call!(&original, "GrannyGetMaterialTextureByType", (first => Address, i as i32 + 1 => i32) -> Address);
            let own = map_named(&materials, 0, |name| surface.is_called(name));
            check.that("texture by kind", own == place(found), || {
                format!("{surface:?} {own:?} {:?} {materials:?}", place(found))
            });
        }
        let name = names[pick(names.len())];
        let text = CString::new(*name).unwrap();
        for function in [
            "GrannyGetTexturedMaterialByChannelName",
            "GrannyGetMaterialTextureByChannelName",
        ] {
            let found = call!(&original, function, (first => Address, text.as_ptr() => *const c_char) -> Address);
            let own = map_named(&materials, 0, |other| other.eq_ignore_ascii_case(name));
            check.that("texture by name", own == place(found), || {
                format!("{name} {own:?} {:?} {materials:?}", place(found))
            });
        }
    }
    check.finish();
}
