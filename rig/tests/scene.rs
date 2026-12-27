//! Reading everything in a file and writing it again.

mod common;

use std::collections::{BTreeMap, HashSet};
use std::fs;

use common::u32_at;
use trove_rig::animation::{Animation, Track, TrackGroup};
use trove_rig::compression::Compression;
use trove_rig::convert::convert;
use trove_rig::curve::{Curve, Format};
use trove_rig::extra::{Column, Rows};
use trove_rig::material::{Material, Texture};
use trove_rig::mesh::{Mesh, Topology, Vertices};
use trove_rig::scene::{Model, Scene};
use trove_rig::skeleton::{Bone, Skeleton};
use trove_rig::{File, Kind, Layout, Limits, Place, Platform, Transform, Tree, Types, matrix};

/// Whether two files say the same, whatever the order of what is in them.
struct Same<'a> {
    a: &'a Tree<'a>,
    b: &'a Tree<'a>,
    seen: HashSet<(Place, Place, Place)>,
    left: Vec<(Place, Place, Place, Place, usize, String)>,
    listed: usize,
}

impl Same<'_> {
    fn check(a: &Tree, b: &Tree) -> Result<usize, String> {
        let (seen, left) = (HashSet::new(), Vec::new());
        let mut same = Same {
            a,
            b,
            seen,
            left,
            listed: 0,
        };
        let (one, other) = (a.file(), b.file());
        same.left.push((
            one.root_type,
            one.root,
            other.root_type,
            other.root,
            1,
            String::new(),
        ));
        while let Some((of, at, other_of, other_at, count, path)) = same.left.pop() {
            if same.seen.insert((of, at, other_at)) {
                let size =
                    [(a, of), (b, other_of)].map(|(t, of)| t.structure(of).unwrap().size as u32);
                for i in 0..count as u32 {
                    let at = after(at, i * size[0]);
                    let other_at = after(other_at, i * size[1]);
                    let path = if count > 1 {
                        format!("{path}[{i}]")
                    } else {
                        path.clone()
                    };
                    same.structs(of, at, other_of, other_at, &path)?;
                }
            }
        }
        Ok(same.listed)
    }

    fn structs(
        &mut self,
        of: Place,
        at: Place,
        other_of: Place,
        other_at: Place,
        path: &str,
    ) -> Result<(), String> {
        let (a, b) = (self.a, self.b);
        let types = [a.structure(of).unwrap(), b.structure(other_of).unwrap()];
        let differ = |what: &str| Err(format!("{path}: {what}"));
        if types[0].fields.len() != types[1].fields.len() {
            return differ("other fields");
        }
        for (one, other) in types[0].fields.iter().zip(&types[1].fields) {
            let name = one.name.as_deref().unwrap_or("?");
            // Bytes without a meaning, and the size of a curve that is always the identity.
            if name == "Padding" || name == "Dimension" && path.ends_with(".CurveData") {
                continue;
            }
            let path = format!("{path}.{name}");
            let differ = |what: &str| Err(format!("{path}: {what}"));
            if (&one.name, one.kind, one.width) != (&other.name, other.kind, other.width) {
                return differ("another field");
            }
            let at = [
                after(at, one.offset as u32),
                after(other_at, other.offset as u32),
            ];
            let bytes = [
                a.bytes(at[0], one.size).unwrap(),
                b.bytes(at[1], other.size).unwrap(),
            ];
            let target = |by: u32| [a.target(after(at[0], by)), b.target(after(at[1], by))];
            let mut follow =
                |of: [Option<Place>; 2], to: [Option<Place>; 2], count: usize| match (of, to) {
                    ([Some(of), Some(other_of)], [Some(at), Some(other_at)]) => {
                        self.left
                            .push((of, at, other_of, other_at, count, path.clone()));
                        Ok(())
                    }
                    (_, [None, None]) => Ok(()),
                    _ => Err(format!("{path}: only one is there")),
                };
            let fixed = [one.of, other.of];
            match one.kind {
                Kind::Inline => follow(fixed, at.map(Some), one.width)?,
                Kind::Reference => follow(fixed, target(0), 1)?,
                Kind::Text => {
                    let [a, b] =
                        [a.text(at[0]), b.text(at[1])].map(|t| t.unwrap().unwrap_or_default());
                    if a != b {
                        return differ("another text");
                    }
                }
                Kind::Array | Kind::References | Kind::VariantArray => {
                    let start = if one.kind == Kind::VariantArray { 8 } else { 0 };
                    let count = bytes.map(|bytes| u32_at(&bytes[start as usize..]) as usize);
                    // The root lists everything that is referred to, even if it didn't before.
                    let more = path.matches('.').count() == 1 && count[0] < count[1];
                    self.listed += usize::from(more);
                    if count[0] != count[1] && !more {
                        return differ(&format!("{count:?} entries"));
                    }
                    let of = if start == 8 { target(0) } else { fixed };
                    let to = target(start + 4);
                    if count[0] == 0 {
                    } else if one.kind == Kind::References {
                        let [Some(one), Some(other)] = to else {
                            return differ("no list");
                        };
                        for i in 0..count[0] as u32 {
                            let to = [a.target(after(one, i * 8)), b.target(after(other, i * 8))];
                            follow(of, to, 1)?;
                        }
                    } else {
                        follow(of, to, count[0])?;
                    }
                }
                Kind::Variant => {
                    if target(8) != [None, None] {
                        follow(target(0), target(8), 1)?;
                    }
                }
                Kind::Empty => {}
                _ if bytes[0] != bytes[1] => {
                    return differ(&format!(
                        "{:x?} and {:x?}",
                        &bytes[0][..bytes[0].len().min(8)],
                        &bytes[1][..bytes[1].len().min(8)]
                    ));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn after(at: Place, by: u32) -> Place {
    Place {
        offset: at.offset + by,
        ..at
    }
}

#[test]
#[ignore = "needs GRANNY_FILES"]
fn writes_what_it_reads() {
    let types = Types::standard();
    let info = types.named("FileInfo").unwrap();
    let (mut good, mut bad, mut more) = (0, Vec::new(), 0);
    let mut kinds = BTreeMap::<String, usize>::new();
    for path in common::files() {
        let data = fs::read(&path).unwrap();
        let file = File::read(&data, Limits::default()).unwrap();
        let tree = Tree::with_budget(&file, usize::MAX);
        if !path.extension().unwrap().eq_ignore_ascii_case("gr2") {
            continue;
        }
        let Ok(file) = convert(&tree, &types, info) else {
            continue;
        };
        let tree = Tree::with_budget(&file, usize::MAX);
        let check = || {
            let scene = Scene::read(&tree.root().unwrap()).map_err(|e| e.to_string())?;
            let built = scene.build().map_err(|e| e.to_string())?;
            let mut layout = Layout::of(&built);
            layout.keep = false;
            let written = layout.apply(&built).unwrap().write().unwrap();
            let read = File::read(&written, Limits::default()).unwrap();
            let again = Tree::with_budget(&read, usize::MAX);
            let listed = Same::check(&tree, &again)?;
            match Scene::read(&again.root().unwrap()).unwrap() == scene {
                true => Ok(listed),
                false => Err("it reads another way".to_string()),
            }
        };
        match check() {
            Ok(listed) => {
                good += 1;
                more += usize::from(listed > 0);
            }
            Err(problem) => {
                let short: String = problem
                    .chars()
                    .filter(|c| !c.is_ascii_digit())
                    .take(70)
                    .collect();
                *kinds.entry(short).or_default() += 1;
                bad.push((path, problem));
            }
        }
    }
    println!("{kinds:#?}, {more} list more than before");
    common::finish("scenes", good, &bad);
}

#[test]
fn keeps_what_it_is_given() {
    let bone = |name: &str, parent| Bone {
        name: name.to_string(),
        parent,
        local: Transform::new([0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0], matrix::IDENTITY3),
        inverse_world: matrix::IDENTITY4,
        lod_error: 0.5,
        extra: None,
    };
    let curve = |dimension: usize| {
        let controls: Vec<f32> = (0..3 * dimension).map(|i| i as f32).collect();
        Curve::new(Format::K32fC32f, 2, dimension, &[0.0, 0.5, 1.0], &controls).unwrap()
    };
    let track = Track {
        name: "arm".to_string(),
        flags: 0,
        position: curve(3),
        orientation: curve(4),
        scale_shear: Curve::new(Format::Identity, 0, 9, &[], &[]).unwrap(),
    };
    let column = |name: &str, width| Column {
        name: name.to_string(),
        kind: Kind::F32,
        width,
        extra: [0; 3],
    };
    let vertices = Rows {
        columns: vec![column("Position", 3), column("TextureCoordinates0", 2)],
        data: (0..15).flat_map(|i| (i as f32).to_le_bytes()).collect(),
    };
    let scene = Scene {
        source: "arm.blend".to_string(),
        textures: vec![Texture::default()],
        materials: vec![Material {
            name: "skin".to_string(),
            maps: vec![
                ("Diffuse Color".to_string(), Some(0)),
                (String::new(), None),
            ],
            texture: Some(0),
            extra: None,
        }],
        skeletons: vec![Skeleton {
            name: "arm".to_string(),
            bones: vec![bone("shoulder", None), bone("arm", Some(0))],
            ..Default::default()
        }],
        vertices: vec![Vertices {
            rows: vertices,
            ..Default::default()
        }],
        topologies: vec![Topology {
            indices: vec![0, 1, 2],
            ..Default::default()
        }],
        meshes: vec![Mesh {
            name: "arm".to_string(),
            vertices: Some(0),
            topology: Some(0),
            materials: vec![Some(0)],
            ..Default::default()
        }],
        models: vec![Model {
            skeleton: Some(0),
            meshes: vec![Some(0)],
            ..Default::default()
        }],
        animations: vec![Animation {
            name: "wave".to_string(),
            duration: 1.0,
            groups: vec![TrackGroup {
                tracks: vec![track],
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let positions = scene.vertices[0].rows.floats::<3>("position").unwrap();
    assert_eq!(positions[1], [5.0, 6.0, 7.0]);

    let built = scene.build().unwrap();
    let mut layout = Layout::of(&built);
    layout.keep = false;
    layout
        .sections
        .iter_mut()
        .for_each(|s| s.0 = Compression::BitKnit2);
    layout.platform = Platform::new(4, false);
    let written = layout.apply(&built).unwrap().write().unwrap();
    let read = File::read(&written, Limits::default()).unwrap();
    let tree = Tree::new(&read);
    assert_eq!(Scene::read(&tree.root().unwrap()).unwrap(), scene);

    let mut wrong = scene;
    wrong.models[0].skeleton = Some(1);
    assert!(wrong.build().is_err());
}

/// The original has to find in a built file what is in it, and write it the same way.
#[cfg(windows)]
#[test]
#[ignore = "needs GRANNY_DLL and GRANNY_FILES"]
fn builds_for_the_original() {
    use common::original::{Original, Tags};

    let original = Original::load();
    let types = Types::standard();
    let info = types.named("FileInfo").unwrap();
    let (mut good, mut bad) = (0, Vec::new());
    for path in common::files() {
        if !path.extension().unwrap().eq_ignore_ascii_case("gr2") {
            continue;
        }
        let file = File::read(&fs::read(&path).unwrap(), Limits::default()).unwrap();
        let tree = Tree::with_budget(&file, usize::MAX);
        let Ok(file) = convert(&tree, &types, info) else {
            continue;
        };
        let tree = Tree::with_budget(&file, usize::MAX);
        let scene = Scene::read(&tree.root().unwrap()).unwrap();
        let built = scene.build().unwrap();
        let mut layout = Layout::of(&built);
        layout.keep = false;
        let ours = layout.apply(&built).unwrap();
        let written = ours.write().unwrap();
        let tags = Tags {
            own: ours.type_tag,
            extra: ours.extra_tags,
            strings: ours.string_database_checksum,
        };
        let sections: Vec<_> = layout.sections.iter().map(|s| (s.0.code(), s.1)).collect();
        let theirs = original
            .read(&written)
            .and_then(|loaded| original.write_again(&loaded, &tags, &sections, false, 4));
        match theirs {
            Some(theirs) if theirs == written => good += 1,
            Some(theirs) => bad.push((
                path,
                format!("{} instead of {} bytes", written.len(), theirs.len()),
            )),
            None => bad.push((path, "can't be read".to_string())),
        }
    }
    common::finish("built", good, &bad);
}
