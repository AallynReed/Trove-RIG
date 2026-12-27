//! Changing units and axes next to the original.

#![cfg(windows)]

mod common;

use std::fs;

use common::bench::{Address, BONE, Check, In, Out, pointer_at};
use common::both::numbered;
use common::original::{Original, call};
use common::random;
use trove_rig::animation::{Animation, PeriodicLoop, Track, TrackGroup};
use trove_rig::axes::Axes;
use trove_rig::convert::convert;
use trove_rig::curve::Format;
use trove_rig::matrix::{self, Matrix3};
use trove_rig::transform::{Similarity, Transform};
use trove_rig::{Curve, File, Limits, Skeleton, Tree, Types};

fn some_change(random: &mut impl FnMut() -> f32) -> Similarity {
    let mut matrix = [0.0; 9];
    let size = [1.0, 0.01, 39.37, random() + 0.1][(random() * 4.0) as usize];
    if random() < 0.6 {
        let first = (random() * 3.0) as usize;
        let step = 1 + (random() * 2.0) as usize;
        for row in 0..3 {
            matrix[row * 3 + (first + row * step) % 3] = if random() < 0.5 { -size } else { size };
        }
        if random() < 0.3 {
            matrix
                .iter_mut()
                .for_each(|v| *v += (random() - 0.5) * 1e-6);
        }
    } else {
        matrix.fill_with(|| (random() * 2.0 - 1.0) * size);
    }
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

fn numbers(t: &Transform) -> Vec<f32> {
    let mut all = vec![t.parts as f32];
    all.extend(t.position);
    all.extend(t.orientation);
    all.extend(t.scale_shear);
    all
}

fn at<T: Copy>(address: Address, by: usize) -> T {
    unsafe { address.wrapping_add(by).cast::<T>().read_unaligned() }
}

fn same_curve(
    original: &Original,
    check: &mut Check,
    what: &'static str,
    ours: &Curve,
    theirs: Address,
) {
    if ours.is_identity() {
        return;
    }
    let mut nothing = vec![0.0; ours.dimension()];
    trove_rig::curve::identity(&mut nothing);
    let (knots, controls) = original.curve(theirs).values(ours.len(), &nothing);
    let place = check.place.clone();
    check
        .place
        .push_str(&format!(", {:?} with {} knots", ours.format(), ours.len()));
    let own: Vec<f32> = (0..ours.len())
        .flat_map(|i| ours.control(i))
        .copied()
        .collect();
    check.floats(what, &own, &controls);
    if !ours.is_keyframed() && !ours.is_constant() {
        let own: Vec<f32> = (0..ours.len()).map(|i| ours.knot(i)).collect();
        check.floats("knots", &own, &knots);
    }
    check.place = place;
}

fn same_group(original: &Original, check: &mut Check, ours: &TrackGroup, theirs: Address) {
    for (i, track) in ours.tracks.iter().enumerate() {
        let theirs = pointer_at(theirs, 24).wrapping_add(i * 60);
        same_curve(
            original,
            check,
            "positions",
            &track.position,
            theirs.wrapping_add(28),
        );
        same_curve(
            original,
            check,
            "orientations",
            &track.orientation,
            theirs.wrapping_add(12),
        );
        same_curve(
            original,
            check,
            "scales",
            &track.scale_shear,
            theirs.wrapping_add(44),
        );
    }
    check.floats(
        "placements",
        &numbers(&ours.placement),
        &numbers(&at(theirs, 56)),
    );
    check.floats(
        "loop translations",
        &ours.loop_translation,
        &at::<[f32; 3]>(theirs, 128),
    );
    if let Some(own) = &ours.periodic_loop {
        let theirs: PeriodicLoopThere = at(pointer_at(theirs, 140), 0);
        let own = [[own.radius, own.angle, own.climb], own.x, own.y, own.axis];
        check.floats("periodic loops", own.as_flattened(), &theirs);
    }
}

type PeriodicLoopThere = [f32; 12];

#[test]
#[ignore = "needs GRANNY_DLL and GRANNY_FILES"]
fn changes_like_the_original() {
    let original = Original::load();
    let types = Types::standard();
    let info = types.named("FileInfo").unwrap();
    let target = original.exported_type("GrannyFileInfoType");
    let mut random = random(11);
    let mut check = Check::default();
    let mut snapped = 0;
    for path in common::files() {
        let data = fs::read(&path).unwrap();
        let file = File::read(&data, Limits::default()).unwrap();
        let tree = Tree::with_budget(&file, usize::MAX);
        if path.extension().unwrap() != "gr2" || numbered(&tree) {
            continue;
        }
        let ours = convert(&tree, &types, info).unwrap();
        let ours = Tree::with_budget(&ours, usize::MAX);
        let root = ours.root().unwrap();
        let loaded = original.read(&data).unwrap();
        let theirs = original.convert_tree(loaded.root(), target);
        let place = |name: &str| {
            theirs
                .object
                .wrapping_add(types.find(info, name, 8).unwrap().1)
        };
        check.place = path.display().to_string();

        if let Some(axes) = Axes::read(&root).unwrap() {
            let mut v = [0.0f32; 13];
            v.fill_with(|| random() * 2.0 - 1.0);
            let units = v[12].abs() * 100.0;
            let part = |i: usize| [v[i], v[i + 1], v[i + 2]];
            let to = Axes {
                units_per_meter: units,
                origin: part(0),
                right: part(3),
                up: part(6),
                back: part(9),
            };
            let mut out = [0.0f32; 21];
            call!(&original, "GrannyComputeBasisConversion", (
                theirs.object => Address, units => f32, v.as_ptr() => In, v[3..].as_ptr() => In, v[6..].as_ptr() => In, v[9..].as_ptr() => In,
                out.as_mut_ptr() => Out, out[3..].as_mut_ptr() => Out, out[12..].as_mut_ptr() => Out
            ) -> bool);
            if let Some(own) = axes.change_to(&to) {
                let own = [&own.offset[..], &own.matrix, &own.back].concat();
                check.floats("changes between axes", &own, &out);
            }
        }

        let mut by = some_change(&mut random);
        let tolerance = 1e-5;
        let mut theirs_by = by;
        let needs = call!(&original, "GrannyBasisConversionRequiresCurveDecompression", (
            by.offset.as_ptr() => In, theirs_by.matrix.as_mut_ptr() => Out, theirs_by.back.as_mut_ptr() => Out,
            tolerance => f32, tolerance => f32, true => bool
        ) -> bool);
        let snaps = by.snap(tolerance);
        snapped += usize::from(snaps);
        check.that("only swaps", snaps != needs, || format!("{snaps}"));
        check.floats("snapped", &by.matrix, &theirs_by.matrix);
        check.floats("snapped back", &by.back, &theirs_by.back);
        let [offset, matrix, back] = [by.offset.as_ptr(), by.matrix.as_ptr(), by.back.as_ptr()];

        for (i, skeleton) in root.list("Skeletons").unwrap().iter().enumerate() {
            let mut skeleton = Skeleton::read(&skeleton.unwrap()).unwrap();
            let theirs = pointer_at(pointer_at(place("Skeletons"), 4), i * 8);
            call!(&original, "GrannyTransformSkeleton", (
                theirs => Address, offset => In, matrix => In, back => In, tolerance => f32, tolerance => f32, 0 => u32
            ) -> ());
            skeleton.change(&by);
            for (i, bone) in skeleton.bones.iter().enumerate() {
                let theirs = pointer_at(theirs, 12).wrapping_add(i * BONE);
                check.floats("bones", &numbers(&bone.local), &numbers(&at(theirs, 12)));
                check.floats(
                    "inverses",
                    &bone.inverse_world,
                    &at::<[f32; 16]>(theirs, 80),
                );
            }
        }
        for (i, animation) in root.list("Animations").unwrap().iter().enumerate() {
            let mut animation = Animation::read(&animation.unwrap()).unwrap();
            let theirs = pointer_at(pointer_at(place("Animations"), 4), i * 8);
            check.place = format!("{}, animation {i}, {:?}", path.display(), by.matrix);
            let periodic: Vec<PeriodicLoopThere> = animation
                .groups
                .iter()
                .map(|_| std::array::from_fn(|_| random() * 2.0 - 1.0))
                .collect();
            for (g, group) in animation.groups.iter_mut().enumerate() {
                let theirs = pointer_at(pointer_at(theirs, 24), g * 8).cast_mut();
                if group.periodic_loop.is_none() && random() < 0.5 {
                    let v = &periodic[g];
                    let part = |i: usize| [v[i], v[i + 1], v[i + 2]];
                    group.periodic_loop = Some(PeriodicLoop {
                        radius: v[0],
                        angle: v[1],
                        climb: v[2],
                        x: part(3),
                        y: part(6),
                        axis: part(9),
                    });
                    unsafe {
                        theirs
                            .add(140)
                            .cast::<*const f32>()
                            .write_unaligned(v.as_ptr())
                    };
                }
                if group.lod_errors.is_empty() {
                    group.lod_errors = group.tracks.iter().map(|_| random()).collect();
                    unsafe {
                        theirs
                            .add(36)
                            .cast::<*const f32>()
                            .write_unaligned(group.lod_errors.clone().leak().as_ptr())
                    };
                }
            }
            call!(&original, "GrannyTransformAnimation", (
                theirs => Address, offset => In, matrix => In, back => In, tolerance => f32, tolerance => f32, 0 => u32
            ) -> ());
            animation.change(&by, tolerance).unwrap();
            for (g, group) in animation.groups.iter().enumerate() {
                same_group(
                    &original,
                    &mut check,
                    group,
                    pointer_at(pointer_at(theirs, 24), g * 8),
                );
            }

            call!(&original, "GrannyResortAllAnimationTrackGroups", (theirs => Address) -> ());
            for (g, group) in animation.groups.iter_mut().enumerate() {
                group.sort();
                let theirs = pointer_at(pointer_at(theirs, 24), g * 8);
                let names = (0..group.tracks.len()).all(|i| {
                    let name = pointer_at(pointer_at(theirs, 24), i * 60);
                    let name = unsafe { std::ffi::CStr::from_ptr(name.cast()) };
                    let error: f32 = at(pointer_at(theirs, 36), i * 4);
                    name.to_str() == Ok(&group.tracks[i].name) && error == group.lod_errors[i]
                });
                check.that("sorted", names, || group.name.clone());
                check.that("flags", group.flags == at(theirs, 124), || {
                    format!("{:x}", group.flags)
                });
                same_group(&original, &mut check, group, theirs);
            }
        }
        original.free(theirs.object);
    }
    println!("{snapped} changes only swap axes");
    check.finish();
}

#[test]
#[ignore = "needs GRANNY_DLL"]
fn takes_the_start_like_the_original() {
    let original = Original::load();
    let types = Types::standard();
    let plain = original.copy_types(&types)[&types.named("CurveDataDaK32fC32f").unwrap()];
    let mut random = random(5);
    let mut check = Check::default();
    for _ in 0..5_000 {
        let mut theirs = [0u32; 15];
        let mut made = [3, 4, 9].map(|dimension| {
            let count = 1 + (random() * 9.0) as usize;
            let knots: Vec<f32> = (0..count).map(|i| i as f32).collect();
            let controls: Vec<f32> = (0..count * dimension)
                .map(|_| random() * 2.0 - 1.0)
                .collect();
            let curve = original.build_curve(plain, 2, dimension, count, &knots, &controls);
            let ours = Curve::new(Format::K32fC32f, 2, dimension, &knots, &controls).unwrap();
            Some((ours, curve))
        });
        let start = theirs.as_mut_ptr().cast::<u8>();
        for (offset, made) in [28, 12, 44].into_iter().zip(&made) {
            let (_, curve) = made.as_ref().unwrap();
            unsafe { curve.copy_to_nonoverlapping(start.add(offset), 16) };
        }
        let [position, orientation, scale_shear] =
            made.each_mut().map(|made| made.take().unwrap().0);
        let mut track = Track {
            name: String::new(),
            flags: 0,
            position,
            orientation,
            scale_shear,
        };
        call!(&original, "GrannyRemoveTrackInitialTransform", (start.cast_const() => Address) -> ());
        if track.take_start().unwrap().is_some() {
            let start = start.cast_const();
            same_curve(
                &original,
                &mut check,
                "positions",
                &track.position,
                start.wrapping_add(28),
            );
            same_curve(
                &original,
                &mut check,
                "orientations",
                &track.orientation,
                start.wrapping_add(12),
            );
            same_curve(
                &original,
                &mut check,
                "scales",
                &track.scale_shear,
                start.wrapping_add(44),
            );
        }
    }
    check.finish();
}

#[test]
fn comes_back() {
    let blender = Axes {
        units_per_meter: 1.0,
        origin: [0.0; 3],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
        back: [0.0, -1.0, 0.0],
    };
    let game = Axes {
        units_per_meter: 10.0,
        origin: [0.0; 3],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        back: [0.0, 0.0, 1.0],
    };
    let there = blender.change_to(&game).unwrap();
    assert!(there.swaps(1e-5));
    assert_eq!(there.position(&[1.0, 2.0, 3.0]), [10.0, 30.0, -20.0]);
    let back = game.change_to(&blender).unwrap();
    let round: Matrix3 = matrix::multiply3(&there.matrix, &back.matrix);
    assert!(
        round
            .iter()
            .enumerate()
            .all(|(i, v)| (v - f32::from(u8::from(i % 4 == 0))).abs() < 1e-6)
    );
}
