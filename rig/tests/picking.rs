//! What rays hit, next to the original.

use trove_rig::matrix::IDENTITY4;
use trove_rig::ray::Ray;

#[cfg(windows)]
mod common;

#[cfg(windows)]
#[test]
#[ignore = "needs GRANNY_DLL"]
fn hits_like_the_original() {
    use common::bench::{Check, In, Out};
    use common::original::{Original, call};
    use trove_rig::matrix::Matrix4;

    let original = Original::load();
    let mut check = Check::default();
    let mut random = common::random(15);
    for case in 0..1_000_000 {
        check.place = format!("case {case}");
        let straight = random() < 0.2;
        let mut some = |size: f32| {
            let v = [0; 3].map(|_| (random() - 0.5) * size);
            // Rays along a side.
            if straight {
                v.map(|v| (v * 2.0 / size).round() * size)
            } else {
                v
            }
        };
        let mut ray = Ray {
            from: some(6.0),
            along: some(2.0),
        };
        let (center, x, y) = (some(4.0), some(2.0), some(2.0));
        let corners = [some(4.0), some(4.0), some(4.0)];
        let (least, most) = (some(2.0).map(|v| -v.abs()), some(2.0).map(f32::abs));
        let offset = some(2.0)[0];
        let normal = some(2.0);
        let start = |ray: &Ray| (ray.from, ray.along);

        let (from, along) = start(&ray);
        let mut at = [0.0f32; 2];
        let kind = call!(&original, "GrannyRayIntersectsPlaneAt", (
            normal.as_ptr() => In, offset => f32, from.as_ptr() => In, along.as_ptr() => In, at.as_mut_ptr() => Out
        ) -> i32);
        let own = ray.plane(&normal, offset);
        check.that(
            "plane",
            own.map_or(0, |at| if at >= 0.0 { 1 } else { -1 }) == kind,
            || format!("{own:?} {kind}"),
        );
        if let Some(own) = own {
            check.floats("plane at", &[own], &at[..1]);
        }

        let mut hit = [0.0f32; 10];
        let kind = call!(&original, "GrannyRayIntersectsTriangleAt", (
            corners[0].as_ptr() => In, corners[1].as_ptr() => In, corners[2].as_ptr() => In,
            from.as_ptr() => In, along.as_ptr() => In, hit.as_mut_ptr() => Out
        ) -> i32);
        let own = ray.triangle(&corners);
        check.that(
            "triangle",
            own.map_or(0, |hit| if hit.at < 0.0 { -1 } else { 1 }) == kind,
            || format!("{own:?} {kind}"),
        );
        if let Some(own) = own {
            let behind = f32::from_bits(u32::from(own.from_behind));
            check.floats(
                "triangle at",
                &[own.at, own.part[0], own.part[1], behind],
                &[0, 1, 2, 9].map(|i| hit[i]),
            );
        }

        // Any matrix with axes that aren't 0, also with sizes.
        let z = [
            x[1] * y[2] - x[2] * y[1],
            x[2] * y[0] - x[0] * y[2],
            x[0] * y[1] - x[1] * y[0],
        ];
        let place: Matrix4 = [
            x[0], x[1], x[2], 0.0, y[0], y[1], y[2], 0.0, z[0], z[1], z[2], 0.0, center[0],
            center[1], center[2], 1.0,
        ];
        let mut hit = [0.0f32; 8];
        let good = call!(&original, "GrannyRayIntersectsBoxAt", (
            place.as_ptr() => In, least.as_ptr() => In, most.as_ptr() => In,
            from.as_ptr() => In, along.as_ptr() => In, hit.as_mut_ptr() => Out
        ) -> i32);
        let own = ray.cuboid(&place, &least, &most);
        check.that("box", own.is_some() == (good != 0), || {
            format!("{own:?} {good}")
        });
        if let Some([near, far]) = own {
            // The normal of a side that isn't there is left as it was.
            let own = [&[near.at][..], &near.normal, &[far.at], &far.normal].concat();
            check.floats("box at", &own, &hit);
        }
        let mut unit = IDENTITY4;
        unit[12..15].copy_from_slice(&center);
        let good = call!(&original, "GrannyRayIntersectsBox", (
            unit.as_ptr() => In, least.as_ptr() => In, most.as_ptr() => In, from.as_ptr() => In, along.as_ptr() => In
        ) -> i32);
        let own = ray.cuboid(&unit, &least, &most);
        check.that("box or not", own.is_some() == (good != 0), || {
            format!("{own:?} {good}")
        });

        let size = along.iter().map(|v| v * v).sum::<f32>().sqrt();
        ray.along = along.map(|v| v / size);
        let radius = offset.abs();
        let kind = call!(&original, "GrannyRayIntersectsSphereAt", (
            center.as_ptr() => In, radius => f32, from.as_ptr() => In, ray.along.as_ptr() => In,
            at.as_mut_ptr() => Out, at.as_mut_ptr().wrapping_add(1) => Out
        ) -> i32);
        let own = ray.sphere(&center, radius);
        if size > 0.0 {
            check.that(
                "sphere",
                own.map_or(0, |[a, b]| if a < 0.0 && b < 0.0 { -1 } else { 1 }) == kind,
                || format!("{own:?} {kind}"),
            );
            if let Some(own) = own {
                check.floats("sphere at", &own, &at);
            }
            let good = call!(&original, "GrannyRayIntersectsSphere", (
                center.as_ptr() => In, radius => f32, from.as_ptr() => In, ray.along.as_ptr() => In
            ) -> bool);
            check.that("sphere or not", own.is_some() == good, || {
                format!("{own:?} {good}")
            });
        }
    }
    check.finish();
}

#[test]
fn hits() {
    let ray = Ray {
        from: [0.0, 0.0, 5.0],
        along: [0.0, 0.0, -1.0],
    };
    assert_eq!(ray.plane(&[0.0, 0.0, 1.0], -1.0), Some(4.0));
    assert_eq!(ray.plane(&[1.0, 0.0, 0.0], 0.0), None);
    assert_eq!(ray.sphere(&[0.0; 3], 2.0), Some([3.0, 7.0]));
    assert_eq!(ray.sphere(&[3.0, 0.0, 0.0], 2.0), None);
    let [near, far] = ray.cuboid(&IDENTITY4, &[-1.0; 3], &[1.0; 3]).unwrap();
    assert_eq!((near.at, near.normal), (4.0, [0.0, 0.0, 1.0]));
    assert_eq!((far.at, far.normal), (6.0, [0.0, 0.0, -1.0]));
    let mut aside = IDENTITY4;
    aside[12] = 2.0;
    assert_eq!(ray.cuboid(&aside, &[-1.0; 3], &[1.0; 3]), None);
    let corners = [[-1.0, -1.0, 0.0], [3.0, -1.0, 0.0], [-1.0, 3.0, 0.0]];
    let hit = ray.triangle(&corners).unwrap();
    assert_eq!((hit.at, hit.part, hit.from_behind), (5.0, [0.25; 2], false));
    assert_eq!(ray.point(hit.at), [0.0; 3]);
    let [a, b, c] = corners;
    assert!(ray.triangle(&[a, c, b]).unwrap().from_behind);
}
