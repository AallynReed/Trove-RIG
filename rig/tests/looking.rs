//! Cameras, and arms that reach for something.

use trove_rig::camera::{Camera, Depth};
use trove_rig::ik::{Bend, Posing, Reach};
use trove_rig::matrix::IDENTITY4;
use trove_rig::skeleton::Bone;
use trove_rig::transform::{POSITION, Transform};
use trove_rig::{Pose, Skeleton, WorldPose};

/// Bones of length 1, a bit bent.
fn arm(bones: usize) -> Skeleton {
    let bone = |i: usize| Bone {
        name: i.to_string(),
        parent: i.checked_sub(1),
        local: Transform {
            parts: POSITION,
            position: [1.0, 0.2 * (i % 2) as f32, 0.0],
            ..Transform::IDENTITY
        },
        inverse_world: IDENTITY4,
        lod_error: 0.0,
        extra: None,
    };
    Skeleton {
        bones: (0..bones).map(bone).collect(),
        ..Skeleton::default()
    }
}

fn moved(bones: usize, by: impl Fn(&mut Posing)) -> [f32; 3] {
    let skeleton = arm(bones);
    let mut pose = Pose::at_rest(&skeleton);
    let mut world = WorldPose::new(bones);
    world.build(&skeleton, &pose, &IDENTITY4, 0..bones);
    by(&mut Posing {
        skeleton: &skeleton,
        pose: &mut pose,
        world: &mut world,
        root: IDENTITY4,
    });
    let mut again = WorldPose::new(bones);
    again.build(&skeleton, &pose, &IDENTITY4, 0..bones);
    assert_eq!(world, again);
    let end = world.bones[bones - 1];
    [end[12], end[13], end[14]]
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-2)
}

#[test]
fn reaches() {
    let target = [2.0, 2.0, 1.0];
    let end = moved(6, |posing| {
        let reach = Reach {
            offset: [0.0; 3],
            target,
            rounds: 200,
            gradual: true,
        };
        posing.reach(&reach, &[5, 4, 3, 2, 1, 0]);
    });
    assert!(close(end, target), "{end:?}");
}

#[test]
fn bends() {
    let target = [1.5, 1.0, 0.0];
    let end = moved(3, |posing| {
        let bend = Bend {
            target,
            normal: [0.0, 0.0, 1.0],
            slow_from: 0.0,
            slow_by: 1.0,
        };
        assert!(posing.bend(&bend, 2));
        assert!(!posing.bend(&bend, 1));
    });
    assert!(close(end, target), "{end:?}");
}

#[test]
fn sees_as_far_across() {
    let mut camera = Camera {
        screen: 1.6,
        resolution: 1.6,
        window: 1.5,
        ..Camera::default()
    };
    camera.set_angle_across(1.2);
    let edge = camera.view().ray([300.0, 200.0], [300.0, 100.0]);
    assert!((edge[0].atan2(-edge[2]) - 0.6).abs() < 1e-5, "{edge:?}");
}

#[test]
fn windows_there_and_back() {
    for depth in [
        Depth::ZeroToOne,
        Depth::MinusOneToOne,
        Depth::MinusOneToZero,
    ] {
        for far in [0.0, 500.0] {
            let camera = Camera {
                depth,
                far,
                position: [1.0, 2.0, 30.0],
                turn: [0.2, 0.4, 0.1],
                ..Camera::default()
            };
            let view = camera.view();
            let point = [3.0, -4.0, 5.0];
            let size = [800.0, 600.0];
            let back = view.from_window(size, view.to_window(size, point));
            assert!(
                point.iter().zip(back).all(|(a, b)| (a - b).abs() < 1e-2),
                "{depth:?} {far} {back:?}"
            );
        }
    }
}
