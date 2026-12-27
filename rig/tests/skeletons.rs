//! Arranging bones next to the original.

mod common;

use trove_rig::Transform;
use trove_rig::matrix::IDENTITY4;
use trove_rig::skeleton::{Bone, Skeleton};

fn bone(name: &str, parent: Option<usize>, length: f32) -> Bone {
    Bone {
        name: name.to_string(),
        parent,
        local: Transform::new(
            [length, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
            trove_rig::matrix::IDENTITY3,
        ),
        inverse_world: IDENTITY4,
        lod_error: 0.0,
        extra: None,
    }
}

#[test]
fn arranges_bones() {
    let mut skeleton = Skeleton {
        bones: vec![
            bone("finger", Some(1), 1.0),
            bone("hand", Some(3), 2.0),
            bone("root", None, 9.0),
            bone("arm", Some(2), 4.0),
        ],
        ..Default::default()
    };
    assert_eq!(skeleton.arrange().unwrap(), [3, 2, 0, 1]);
    let names: Vec<_> = skeleton.bones.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["root", "arm", "hand", "finger"]);
    let errors: Vec<_> = skeleton.bones.iter().map(|b| b.lod_error).collect();
    assert_eq!(errors, [4.0, 2.0, 1.0, 0.5]);

    assert!(skeleton.find_inverses().is_empty());
    assert_eq!(skeleton.bones[3].inverse_world[12], -16.0);

    let same = skeleton.clone();
    assert_eq!(skeleton.arrange().unwrap(), [0, 1, 2, 3]);
    assert_eq!(skeleton, same);

    skeleton.bones[0].parent = Some(2);
    assert!(skeleton.arrange().is_err());
    skeleton.bones[0].parent = Some(9);
    assert!(skeleton.arrange().is_err());
}

#[cfg(windows)]
#[test]
#[ignore = "needs GRANNY_DLL"]
fn arranges_like_the_original() {
    use std::ffi::{CStr, CString, c_char};

    use common::bench::{BONE, Check, some_transform};
    use common::original::{Original, call, pointer};
    use trove_rig::skeleton::{ESTIMATED, MEASURED};

    type Address = *const u8;
    let original = Original::load();
    let mut random = common::random(5);
    let mut check = Check::default();
    for round in 0..20_000 {
        let count = 1 + (random() * 40.0) as usize;
        let measured = round % 3 == 1;
        // Give each bone a parent that comes earlier in some mixed up order.
        let mut order: Vec<usize> = (0..count).collect();
        for i in 1..count {
            order.swap(i, (random() * (i + 1) as f32) as usize % (i + 1));
        }
        let flat = round % 7 == 0;
        let mut bones: Vec<_> = (0..count)
            .map(|i| bone(&format!("bone {i}"), None, 0.0))
            .collect();
        for i in 0..count {
            let new = &mut bones[order[i]];
            new.local = some_transform(&mut random);
            if flat {
                new.local.position = [0.0; 3];
            }
            new.local.find_parts();
            new.lod_error = -1.0;
            if measured && random() < 0.4 {
                new.lod_error = (random() * 8.0).floor();
            }
            if i > 0 && random() < 0.95 {
                new.parent = Some(order[(random() * i as f32) as usize % i]);
            }
        }
        let mut skeleton = Skeleton {
            bones,
            lod_type: if measured { MEASURED } else { ESTIMATED },
            ..Default::default()
        };
        check.place = format!("round {round}");

        // The builder only keeps where the names are.
        let mut names = Vec::new();
        let builder = call!(original, "GrannyBeginSkeleton", (count as i32 => i32) -> Address);
        for (i, bone) in skeleton.bones.iter_mut().enumerate() {
            let world = some_transform(&mut random);
            names.push(CString::new(bone.name.as_str()).unwrap());
            let name = names.last().unwrap();
            let local = &bone.local;
            call!(original, "GrannyAddBone", (
                builder => Address, name.as_ptr() => *const c_char,
                local.position.as_ptr() => *const f32, local.orientation.as_ptr() => *const f32, local.scale_shear.as_ptr() => *const f32,
                world.position.as_ptr() => *const f32, world.orientation.as_ptr() => *const f32, world.scale_shear.as_ptr() => *const f32
            ) -> bool);
            let mut alone = Skeleton {
                bones: vec![Bone {
                    local: world,
                    ..bone.clone()
                }],
                ..Default::default()
            };
            alone.bones[0].local.find_parts();
            alone.bones[0].parent = None;
            assert!(alone.find_inverses().is_empty());
            bone.inverse_world = alone.bones[0].inverse_world;
            call!(original, "GrannySetBoneParent", (builder => Address, i as i32 => i32, bone.parent.map_or(-1, |p| p as i32) => i32) -> ());
            if bone.lod_error >= 0.0 {
                call!(original, "GrannySetBoneLODError", (builder => Address, i as i32 => i32, bone.lod_error => f32) -> ());
            }
        }
        let mut places = vec![0i32; count];
        let theirs = call!(original, "GrannyEndSkeleton", (builder => Address, places.as_mut_ptr() => *mut i32) -> Address);
        let ours = skeleton.arrange().unwrap();
        check.that(
            "places",
            ours.iter().zip(&places).all(|(&a, &b)| a as i32 == b),
            || format!("{ours:?} instead of {places:?}"),
        );
        let number = |at: usize| unsafe { theirs.add(at).cast::<i32>().read_unaligned() };
        check.that("sort of errors", skeleton.lod_type == number(20), || {
            format!("{} instead of {}", skeleton.lod_type, number(20))
        });
        let list = unsafe { pointer(theirs.add(12)) };
        for (i, bone) in skeleton.bones.iter().enumerate() {
            let at = unsafe { list.add(i * BONE) };
            let name = unsafe { CStr::from_ptr(pointer(at).cast()) };
            check.that("names", name.to_str() == Ok(&bone.name), || {
                format!("{} instead of {name:?}", bone.name)
            });
            let parent = unsafe { at.add(8).cast::<i32>().read_unaligned() };
            let own = bone.parent.map_or(-1, |p| p as i32);
            check.that("parents", own == parent, || {
                format!("{own} instead of {parent}")
            });
            let local = unsafe { at.add(12).cast::<Transform>().read_unaligned() };
            check.that("transforms", local == bone.local, || {
                format!("{:?} instead of {local:?}", bone.local)
            });
            let floats = |by: usize, count: usize| -> Vec<f32> {
                (0..count)
                    .map(|n| unsafe { at.add(by + n * 4).cast::<f32>().read_unaligned() })
                    .collect()
            };
            check.floats("inverses", &bone.inverse_world, &floats(80, 16));
            check.floats("errors", &[bone.lod_error], &floats(144, 1));
        }
        call!(original, "GrannyFreeBuilderResult", (theirs => Address) -> ());
    }
    check.finish();
}
