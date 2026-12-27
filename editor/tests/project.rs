use trove_rig::Transform;
use trove_rig_editor::keys::{Channel, Keys};
use trove_rig_editor::project::{Document, Project, Rig, rest_world};

const RIG: Rig = Rig {
    document: 0,
    skeleton: 0,
};

fn arm() -> Project {
    let mut project = Project::with(Document::new());
    let upper = project.add_bone(RIG, Some(0)).unwrap();
    let lower = project.add_bone(RIG, Some(upper)).unwrap();
    project.rename_bone(RIG, upper, "upper", None).unwrap();
    project.rename_bone(RIG, lower, "lower", None).unwrap();
    project
}

fn names(project: &Project) -> Vec<&str> {
    let skeleton = project.skeleton(RIG).unwrap();
    skeleton
        .bones
        .iter()
        .map(|bone| bone.name.as_str())
        .collect()
}

#[test]
fn builds_a_rig_and_goes_back() {
    let mut project = arm();
    assert_eq!(names(&project), ["root", "upper", "lower"]);
    assert!(project.rename_bone(RIG, 2, "UPPER", None).is_err());
    assert!(project.hang_bone(RIG, 1, Some(2)).is_err());

    let before = rest_world(project.skeleton(RIG).unwrap())[2];
    assert_eq!(before.position, [0.0, 2.0, 0.0]);
    let lower = project.hang_bone(RIG, 2, Some(0)).unwrap();
    assert_eq!(
        rest_world(project.skeleton(RIG).unwrap())[lower].position,
        before.position
    );
    assert!(project.undo());

    let mut there = Transform::IDENTITY;
    there.position = [3.0, 0.0, 0.0];
    for x in 1..4 {
        there.position[0] = x as f32;
        project.place_bone(RIG, 1, there, Some(7));
    }
    let skeleton = project.skeleton(RIG).unwrap();
    assert_eq!(skeleton.bones[2].inverse_world[12..15], [-3.0, -1.0, 0.0]);
    assert!(project.undo());
    assert_eq!(
        rest_world(project.skeleton(RIG).unwrap())[2].position,
        before.position
    );
    assert!(project.redo());

    assert_eq!(project.remove_bone(RIG, 1).unwrap(), Some(0));
    assert_eq!(names(&project), ["root", "lower"]);
    assert_eq!(
        rest_world(project.skeleton(RIG).unwrap())[1].position,
        [3.0, 1.0, 0.0]
    );
    while project.undo() {}
    assert!(!project.has_changes());
    assert_eq!(names(&project), ["root"]);
}

#[test]
fn animates_and_survives_a_file() {
    let mut project = arm();
    let clip = project.add_animation(RIG).unwrap();
    let turned = trove_rig_editor::keys::from_angles(&[0.0, 0.0, 90.0]);
    for (time, value) in [(0.0, [0.0, 0.0, 0.0, 1.0]), (1.0, turned)] {
        let key = (Channel::Rotation, time);
        project
            .set_key(RIG, clip, 1, key, value.to_vec(), None)
            .unwrap();
    }
    project.rename_bone(RIG, 1, "arm", None).unwrap();
    let data = project.documents[0].to_bytes().unwrap();
    let read = Project::with(Document::from_bytes(&data, None, "again").unwrap());
    for project in [&project, &read] {
        let mut world = project.pose(RIG, Some((clip, 1.0, false)));
        trove_rig::skeleton::chain_up(&mut world, |i| i.checked_sub(1));
        let [x, y, z] = world[2].position;
        assert!(
            (x + 1.0).abs() < 1e-5 && (y - 1.0).abs() < 1e-5 && z == 0.0,
            "{x} {y} {z}"
        );
        let track = project.track(RIG, clip, 1).unwrap();
        assert_eq!(track.name, "arm");
        let keys = Keys::of(
            &track.orientation,
            Channel::Rotation,
            project.animation(clip).unwrap(),
        );
        assert_eq!(keys.times, [0.0, 1.0]);
    }
}

/// Every file has to come out as it went in, apart from what was changed.
#[test]
#[ignore = "needs GRANNY_FILES"]
fn keeps_what_it_does_not_touch() {
    let folders = std::env::var("GRANNY_FILES").expect("GRANNY_FILES names no folders");
    let mut stack: Vec<_> = folders.split(';').map(std::path::PathBuf::from).collect();
    let (mut good, mut other) = (0, 0);
    while let Some(folder) = stack.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if !path
                .extension()
                .is_some_and(|own| own.eq_ignore_ascii_case("gr2"))
            {
                continue;
            }
            let Ok(document) = Document::open(&path) else {
                other += 1;
                continue;
            };
            let again = Document::from_bytes(&document.to_bytes().unwrap(), None, "").unwrap();
            let same = document.scene() == again.scene()
                && document.skeletons == again.skeletons
                && document.animations == again.animations;
            assert!(same, "{}", path.display());

            let mut project = Project::with(document);
            if let Some(clip) = project.clips().first().copied()
                && let Some(rig) = project.rigs().first().copied()
            {
                let key = (Channel::Position, 0.0);
                project
                    .set_key(rig, clip, 0, key, vec![1.0, 2.0, 3.0], None)
                    .unwrap();
                project.documents[0].to_bytes().unwrap();
            }
            good += 1;
        }
    }
    println!("{good} files came out the same, {other} were not models or animations");
}
