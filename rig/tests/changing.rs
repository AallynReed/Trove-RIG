//! Changes to whole scenes.

use trove_rig::build::{Builder, ObjectBuilder};
use trove_rig::compression::Compression;
use trove_rig::curve::{Curve, Format};
use trove_rig::extra::Link;
use trove_rig::graph::{Source, checksum_of};
use trove_rig::material::{Level, Material, PixelLayout, Texture};
use trove_rig::mesh::{BoneBinding, Group, Mesh, Morph, Topology, Vertices};
use trove_rig::rows::{Column, Rows};
use trove_rig::scene::{Model, Part, Scene};
use trove_rig::skeleton::{Bone, Skeleton};
use trove_rig::{
    Animation, Extra, Kind, Transform, Types, animation::Track, animation::TrackGroup, matrix,
};

const BONES: usize = 6;

/// A strip of squares, where each bone moves the next two rows.
fn strip() -> Scene {
    let bones = (0..BONES).map(|i| Bone {
        name: format!("bone{i}"),
        parent: i.checked_sub(1),
        local: Transform::new([0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0], matrix::IDENTITY3),
        inverse_world: {
            let mut inverse = matrix::IDENTITY4;
            inverse[13] = -(i as f32 + 1.0);
            inverse
        },
        lod_error: 0.0,
        extra: None,
    });
    let columns = vec![
        Column::new("Position", Kind::F32, 3),
        Column::new("BoneWeights", Kind::UnitU8, 2),
        Column::new("BoneIndices", Kind::U8, 2),
        Column::new("Normal", Kind::F32, 3),
        Column::new("TextureCoordinates0", Kind::F32, 2),
    ];
    // One more than there are corners.
    let count = (BONES + 1) * 2 + 1;
    let mut rows = Rows::new(columns, count);
    let at = |v: usize| [(v % 2) as f32, (v / 2) as f32, 0.0];
    let own = |v: usize| (v / 2).min(BONES - 1) as i32;
    let each = 0..count;
    rows.set_floats("Position", &each.clone().map(at).collect::<Vec<_>>());
    rows.set_floats("BoneWeights", &vec![[1.0, 0.0]; count]);
    let indices: Vec<_> = each.clone().map(|v| [own(v); 2]).collect();
    rows.set_integers("BoneIndices", &indices);
    rows.set_floats("Normal", &vec![[0.0, 0.0, 1.0]; count]);
    let uv: Vec<_> = each.map(|v| [at(v)[0], at(v)[1]]).collect();
    rows.set_floats("TextureCoordinates0", &uv);
    let mut morph = Rows::new(rows.columns.clone(), count);
    morph.set_floats("Position", &vec![[0.0, 0.0, 0.5]; count]);
    let square = |y: usize| {
        let v = y as i32 * 2;
        [v, v + 1, v + 2, v + 1, v + 3, v + 2]
    };
    let vertices = |rows| Vertices {
        rows,
        ..Vertices::default()
    };
    Scene {
        materials: vec![Material::default()],
        skeletons: vec![Skeleton {
            name: "strip".to_string(),
            bones: bones.collect(),
            ..Skeleton::default()
        }],
        vertices: vec![vertices(rows), vertices(morph)],
        topologies: vec![Topology {
            groups: vec![Group {
                material: 0,
                first: 0,
                count: BONES as i32 * 2,
            }],
            indices: (0..BONES).flat_map(square).collect(),
            ..Topology::default()
        }],
        meshes: vec![Mesh {
            name: "strip".to_string(),
            vertices: Some(0),
            topology: Some(0),
            morphs: vec![Morph {
                name: "raised".to_string(),
                vertices: Some(1),
                deltas: true,
            }],
            materials: vec![Some(0)],
            bones: (0..BONES)
                .map(|i| BoneBinding {
                    name: format!("bone{i}"),
                    ..BoneBinding::default()
                })
                .collect(),
            extra: None,
        }],
        models: vec![Model {
            name: "strip".to_string(),
            skeleton: Some(0),
            meshes: vec![Some(0)],
            ..Model::default()
        }],
        ..Scene::default()
    }
}

/// The corners of all triangles with the names of the bones that move them, in no order.
fn triangles(scene: &Scene) -> Vec<String> {
    let mut all = Vec::new();
    for mesh in &scene.meshes {
        let rows = &scene.vertices[mesh.vertices.unwrap()].rows;
        let positions = rows.floats::<3>("Position").unwrap();
        let bones = rows.integers::<2>("BoneIndices").unwrap();
        let indices = &scene.topologies[mesh.topology.unwrap()].indices;
        for corners in indices.as_chunks::<3>().0 {
            all.push(format!(
                "{:?}",
                corners.map(|v| {
                    let v = v as usize;
                    (positions[v], &mesh.bones[bones[v][0] as usize].name)
                })
            ));
        }
    }
    all.sort();
    all
}

#[test]
fn breaks_meshes_apart() {
    let old = strip();
    let mut new = old.clone();
    new.split_meshes(3, true).unwrap();
    assert!(new.meshes.len() > 1);
    assert!(new.meshes.iter().all(|mesh| mesh.bones.len() <= 3));
    assert_eq!(new.meshes[1].name, "strip_1");
    assert_eq!(triangles(&old), triangles(&new));
    let count = new.meshes.len();
    assert_eq!(
        new.models[0].meshes,
        (0..count).map(Some).collect::<Vec<_>>()
    );
    // Each has vertices of its own and as many for its morph, and the old ones are gone.
    assert_eq!(
        (new.vertices.len(), new.topologies.len()),
        (count * 2, count)
    );
    for mesh in &new.meshes {
        let len = |place: Option<usize>| new.vertices[place.unwrap()].rows.len();
        assert_eq!(len(mesh.vertices), len(mesh.morphs[0].vertices));
        // Bones are one above the row that they move.
        assert!(mesh.bones.iter().all(|bone| bone.least[1] == -1.0));
    }
    new.build().unwrap();

    let mut whole = old.clone();
    whole.split_meshes(BONES, false).unwrap();
    assert_eq!(
        (whole.meshes.len(), triangles(&whole)),
        (1, triangles(&old))
    );
    assert!(old.clone().split_meshes(1, false).is_err());
}

#[test]
fn orders_triangles() {
    let old = strip();
    let mut new = old.clone();
    // A second mesh with the same vertices keeps them as they are.
    new.meshes.push(old.meshes[0].clone());
    new.order_triangles().unwrap();
    let count = (BONES + 1) * 2;
    for mesh in &new.meshes {
        for place in [mesh.vertices, mesh.morphs[0].vertices] {
            assert_eq!(new.vertices[place.unwrap()].rows.len(), count);
        }
    }
    let twice = |list: Vec<String>| -> Vec<String> {
        list.iter()
            .flat_map(|one| [one.clone(), one.clone()])
            .collect()
    };
    let turned = |scene: &Scene| triangles(scene).len();
    assert_eq!(turned(&new), twice(triangles(&old)).len());
    assert_eq!(triangles(&new), twice(triangles(&old)));

    let mut wrong = old;
    wrong.topologies[0].indices[0] = 100;
    assert!(wrong.order_triangles().is_err());
}

#[test]
fn finds_tangents_of_meshes() {
    let mut scene = strip();
    scene.meshes.push(Mesh::default());
    assert_eq!(scene.make_tangents().unwrap(), [1]);
    let floats = |place: usize, name: &str| scene.vertices[place].rows.floats::<3>(name).unwrap();
    for &v in &scene.topologies[0].indices {
        let v = v as usize;
        assert_eq!(floats(0, "Tangent")[v], [-1.0, 0.0, 0.0]);
        // The morph only moves, so its tangents don't change.
        assert_eq!(floats(1, "Tangent")[v], [0.0; 3]);
        assert_eq!(floats(1, "Position")[v], [0.0, 0.0, 0.5]);
    }
    assert!(scene.vertices[1].rows.column("BoneIndices").is_none());
    assert_eq!(triangles(&strip()), {
        scene.meshes.pop();
        triangles(&scene)
    });
}

#[test]
fn measures_tracks() {
    let mut scene = strip();
    scene.split_meshes(BONES, false).unwrap();
    let still = Curve::new(Format::Identity, 0, 9, &[], &[]).unwrap();
    let track = |bone: usize, height: f32| Track {
        name: format!("bone{bone}"),
        flags: 0,
        position: Curve::new(
            Format::K32fC32f,
            1,
            3,
            &[0.0, 1.0],
            &[0.0, 1.0, 0.0, 0.0, 1.0 + height, 0.0],
        )
        .unwrap(),
        orientation: Curve::new(Format::Identity, 0, 4, &[], &[]).unwrap(),
        scale_shear: still.clone(),
    };
    let mut other = Scene {
        animations: vec![Animation {
            duration: 1.0,
            time_step: 0.5,
            groups: vec![TrackGroup {
                name: "strip".to_string(),
                tracks: vec![track(1, 2.0), track(2, 0.0)],
                ..TrackGroup::default()
            }],
            ..Animation::default()
        }],
        ..Scene::default()
    };
    assert_eq!(other.measure_tracks(&scene), 1);
    let errors = other.animations[0].groups[0].lod_errors.clone();
    assert!(
        (errors[0] - 2.0).abs() < 1e-5 && errors[1] < 1e-5,
        "{errors:?}"
    );
    assert_eq!(other.measure_tracks(&Scene::default()), 0);
    assert!(scene.add_stand_in(&strip().meshes[0], "none", 1.0).is_err());

    let animations = &other.animations;
    let mut source = Source {
        path: None,
        count: 1,
        checksum: checksum_of(animations),
    };
    assert!(source.fits(animations));
    source.checksum += 1;
    assert!(!source.fits(animations));
}

#[test]
fn adds_levels() {
    let mut texture = Texture {
        file_name: "a.png".to_string(),
        width: 8,
        height: 4,
        encoding: trove_rig::texture::RAW,
        layout: PixelLayout::rgba([8, 8, 8, 0]),
        images: vec![vec![Level {
            stride: 24,
            pixels: vec![200; 24 * 4],
        }]],
        ..Texture::default()
    };
    texture.add_levels().unwrap();
    assert_eq!(
        (texture.images[0].len(), texture.file_name.as_str()),
        (2, "a.png")
    );
    let small = texture.picture(0, 1).unwrap();
    assert_eq!((small.width, small.height), (4, 2));
    assert!(
        small
            .pixels
            .iter()
            .all(|pixel| *pixel == [200, 200, 200, 255])
    );
    let before = texture.clone();
    texture.add_levels().unwrap();
    assert_eq!(texture, before);
}

#[test]
fn keeps_what_extra_data_refers_to() {
    let mut types = Types::standard();
    let texture = types.named("Texture").unwrap();
    let mut out = Builder::new();
    let mut object = ObjectBuilder::new();
    object.integer("Shine", 3).reference("Bump", texture, None);
    let made = object.finish(&mut out, &mut types);
    let of = out.of(&types, made.of);
    let mut from = made.at;
    from.offset += 4;
    let mut file = out.finish(of, made.at);
    file.type_tag = 0;
    let named = |name: &str| Texture {
        file_name: name.to_string(),
        ..Texture::default()
    };
    let mut scene = Scene {
        textures: vec![named("skin"), named("bumps")],
        materials: vec![Material {
            texture: Some(0),
            extra: Some(Extra {
                file,
                links: vec![Link {
                    from,
                    part: Part::Textures,
                    place: 1,
                }],
            }),
            ..Material::default()
        }],
        ..Scene::default()
    };
    let platform = scene.build().unwrap().platform;
    let again = |scene: &Scene| {
        let file = scene.to_file(platform, &[(Compression::None, 4)]).unwrap();
        Scene::open(&file).unwrap()
    };
    let mut read = again(&scene);
    assert_eq!(read.textures, scene.textures);
    let links = |scene: &Scene| {
        let extra = scene.materials[0].extra.as_ref().unwrap();
        extra
            .links
            .iter()
            .map(|link| (link.part, link.place))
            .collect::<Vec<_>>()
    };
    assert_eq!(links(&read), [(Part::Textures, 1)]);
    assert_eq!(again(&read), read);

    // It finds its texture in other lists too, and loses it with them.
    scene.textures.swap(0, 1);
    read.add_from(&scene, &[Part::Materials]);
    assert_eq!(read.materials[1].extra.as_ref().unwrap().links[0].place, 3);
    read.remove(Part::Textures);
    assert_eq!(links(&read), []);
    assert_eq!(again(&read).textures, []);
}
