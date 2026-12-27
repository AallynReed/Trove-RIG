use trove_rig::build::{Builder, POINTER};
use trove_rig::convert::convert;
use trove_rig::{File, Kind, Member, Place, Tree, TypeId, Types};

fn member(name: &str, kind: Kind, of: Option<TypeId>, width: i32) -> Member {
    Member {
        name: Some(name.into()),
        kind,
        of,
        width,
        extra: [0; 3],
    }
}

fn after(at: Place, by: usize) -> Place {
    Place {
        offset: at.offset + by as u32,
        ..at
    }
}

/// A group of one track from before curves had formats: a degree, knots and controls.
fn old_animation() -> File {
    let mut types = Types::standard();
    let curve = types.named("OldCurve").unwrap();
    let track = types.add(vec![
        member("name", Kind::Text, None, 0),
        member("PositionCurve", Kind::Inline, Some(curve), 0),
        member("Flags", Kind::U8, None, 0),
        member("Dropped", Kind::F32, None, 3),
    ]);
    let group = types.add(vec![
        member("TransformTracks", Kind::Array, Some(track), 0),
        member("Name", Kind::Text, None, 0),
    ]);
    let root = types.add(vec![member(
        "TrackGroups",
        Kind::References,
        Some(group),
        0,
    )]);

    let mut out = Builder::new();
    let numbers = |out: &mut Builder, numbers: &[f32]| {
        let at = out.room(numbers.len() * 4);
        for (i, number) in numbers.iter().enumerate() {
            out.put(after(at, i * 4), &number.to_le_bytes());
        }
        at
    };
    let knots = numbers(&mut out, &[0.0, 1.0]);
    let controls = numbers(&mut out, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    let one = out.room(types.size(track, POINTER));
    let name = out.text(b"arm");
    out.point(one, name);
    out.put(after(one, 8), &[2]);
    out.put(after(one, 12), &[2]);
    out.point(after(one, 16), knots);
    out.put(after(one, 24), &[6]);
    out.point(after(one, 28), controls);
    out.put(after(one, 36), &[5]);
    let tracks = out.room(types.size(group, POINTER));
    out.put(tracks, &[1]);
    out.point(after(tracks, 4), one);
    let list = out.room(POINTER);
    out.point(list, tracks);
    let object = out.room(types.size(root, POINTER));
    out.put(object, &[1]);
    out.point(after(object, 4), list);
    let of = out.of(&types, root);
    out.finish(of, object)
}

#[test]
fn converts_an_old_animation() {
    let types = Types::standard();
    let old = old_animation();
    let new = convert(&Tree::new(&old), &types, types.named("FileInfo").unwrap()).unwrap();
    let tree = Tree::new(&new);
    let root = tree.root().unwrap();
    assert!(root.object("ArtToolInfo").unwrap().is_none());
    assert!(root.list("Meshes").unwrap().is_empty());
    let group = root
        .list("TrackGroups")
        .unwrap()
        .iter()
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(group.text("Name").unwrap(), None);
    // An empty transform changes nothing.
    let (_, placement) = group.transform("InitialPlacement").unwrap();
    assert_eq!(placement[6..11], [1.0, 1.0, 0.0, 0.0, 0.0]);
    let track = group
        .list("TransformTracks")
        .unwrap()
        .iter()
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(track.text("Name").unwrap().as_deref(), Some("arm"));
    assert_eq!(track.integer("Flags").unwrap(), 5);
    let curve = track.object("PositionCurve").unwrap().unwrap();
    let data = curve.object("CurveData").unwrap().unwrap();
    let header = data.object("CurveDataHeader_DaK32fC32f").unwrap().unwrap();
    assert_eq!(header.integer("Format").unwrap(), 1);
    assert_eq!(header.integer("Degree").unwrap(), 2);
    assert_eq!(data.list("Knots").unwrap().len(), 2);
    assert_eq!(
        data.list("Controls").unwrap().bytes().unwrap()[20..],
        6f32.to_le_bytes()
    );
}

/// Any byte can be wrong, and nothing worse than an error comes of it.
#[test]
fn survives_damage() {
    let types = Types::standard();
    let target = types.named("FileInfo").unwrap();
    let whole = old_animation();
    for section in 0..whole.sections.len() {
        for at in 0..whole.sections[section].data.len() {
            for value in [1, 7, 0x7f, 0xff] {
                let mut file = whole.clone();
                file.sections[section].data[at] = value;
                let _ = convert(&Tree::new(&file), &types, target);
            }
        }
        for i in 0..whole.sections[section].pointers.len() {
            for to in [0, 4, 64, 1 << 20] {
                let mut file = whole.clone();
                file.sections[section].pointers[i].to.offset = to;
                let _ = convert(&Tree::new(&file), &types, target);
            }
        }
    }
}
