//! Scenes for other programs: `TRIGSCN1`, the length of a JSON text, the text, and the numbers it points to.
//!
//! Lists of numbers are `{"at": first byte, "count": how many}`, with 4 bytes for each and the smallest byte first.
//! Triangles have a point for each corner, and everything that can differ between triangles is there for each corner.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::{Value, json};
use trove_rig::animation::{MORPHS, TextTrack, Track, TrackGroup, VectorTrack};
use trove_rig::axes::Axes;
use trove_rig::curve::fit::{self, Choice, Fitting};
use trove_rig::curve::{Curve, Format};
use trove_rig::material::{Material, PixelLayout, Surface, Texture, map_named, textured};
use trove_rig::mesh::builder::{Corner, MeshBuilder, Tolerances};
use trove_rig::mesh::{BoneBinding, Mesh, Morph};
use trove_rig::rows::{Column, Rows};
use trove_rig::scene::{Exporter, Model, Tool};
use trove_rig::skeleton::{Bone, Skeleton};
use trove_rig::texture::{Filter, Packing, Picture};
use trove_rig::{Animation, Kind, Scene, Transform, matrix};

use crate::args::Args;
use crate::job::{self, text};
use crate::{Outcome, warn};

const MAGIC: &[u8; 8] = b"TRIGSCN1";
/// Bones for each vertex.
const MOST: usize = 8;
const ROOM: usize = 4;

/// What Blender has: Z is up, and things look towards -Y.
const BLENDER: Axes = Axes {
    units_per_meter: 1.0,
    origin: [0.0; 3],
    right: [1.0, 0.0, 0.0],
    up: [0.0, 0.0, 1.0],
    back: [0.0, -1.0, 0.0],
};

#[derive(Default)]
struct Numbers(Vec<u8>);

impl Numbers {
    fn put<const N: usize>(&mut self, all: impl IntoIterator<Item = [u8; N]>) -> Value {
        let at = self.0.len();
        self.0.extend(all.into_iter().flatten());
        self.0.resize(self.0.len().next_multiple_of(4), 0);
        json!({"at": at, "count": (self.0.len() - at) / 4})
    }

    fn floats<const N: usize>(&mut self, all: &[[f32; N]]) -> Value {
        self.put(all.as_flattened().iter().map(|v| v.to_le_bytes()))
    }

    fn integers(&mut self, all: impl IntoIterator<Item = usize>) -> Value {
        self.put(all.into_iter().map(|v| (v as i32).to_le_bytes()))
    }
}

fn mesh_out(scene: &Scene, mesh: &Mesh, numbers: &mut Numbers) -> Outcome<Option<Value>> {
    let (Some(vertices), Some(topology)) = (mesh.vertices, mesh.topology) else {
        return Ok(None);
    };
    let topology = &scene.topologies[topology];
    let vertices = &scene.vertices[vertices];
    let rows = &vertices.rows;
    let Some(positions) = rows.floats::<3>("Position") else {
        return Ok(None);
    };
    let count = positions.len();
    let weights = rows.floats::<MOST>("BoneWeights");
    let bones = rows.integers::<MOST>("BoneIndices");
    let (weights, bones) = match (weights, bones) {
        (Some(weights), Some(bones)) if !mesh.is_rigid() => (weights, bones),
        _ => {
            let mut whole = [0.0; MOST];
            whole[0] = 1.0;
            (vec![whole; count], vec![[0; MOST]; count])
        }
    };
    let mut shapes = Vec::new();
    for morph in &mesh.morphs {
        let own = morph.vertices.map(|place| &scene.vertices[place].rows);
        let Some(mut shape) = own.and_then(|rows| rows.floats::<3>("Position")) else {
            continue;
        };
        if shape.len() != count {
            return Err(format!(
                "{} doesn't fit its shape {}",
                mesh.name, morph.name
            ));
        }
        if morph.deltas {
            for (new, old) in shape.iter_mut().zip(&positions) {
                *new = std::array::from_fn(|i| old[i] + new[i]);
            }
        }
        shapes.push((&morph.name, shape));
    }

    // Vertices in the same place become one point, unless that would put a triangle where there is one already.
    let key = |v: usize| {
        let mut key: Vec<u32> = positions[v].iter().map(|n| (n + 0.0).to_bits()).collect();
        key.extend(weights[v].iter().map(|n| n.to_bits()));
        key.extend(bones[v].iter().map(|&n| n as u32));
        key.extend(
            shapes
                .iter()
                .flat_map(|s| s.1[v])
                .map(|n| (n + 0.0).to_bits()),
        );
        key
    };
    let (indices, rest) = topology.indices.as_chunks::<3>();
    let vertex = |&i: &i32| usize::try_from(i).ok().filter(|&i| i < count);
    let whole: Option<Vec<usize>> = topology.indices.iter().map(vertex).collect();
    let Some(corners) = whole.filter(|_| rest.is_empty()) else {
        return Err(format!("{} has a triangle without a vertex", mesh.name));
    };
    let mut known: HashMap<Vec<u32>, usize> = HashMap::new();
    let (mut points, mut corner_points) = (Vec::new(), Vec::new());
    let mut taken = HashSet::new();
    for own in corners.as_chunks::<3>().0 {
        let mut made = own.map(|v| {
            *known.entry(key(v)).or_insert_with(|| {
                points.push(v);
                points.len() - 1
            })
        });
        let mut sorted = made;
        sorted.sort_unstable();
        let flat = sorted[0] == sorted[1] || sorted[1] == sorted[2];
        if flat || !taken.insert(sorted) {
            made = own.map(|v| {
                points.push(v);
                points.len() - 1
            });
        }
        corner_points.extend(made);
    }

    let mut materials = vec![0; indices.len()];
    for group in &topology.groups {
        let range = usize::try_from(group.first)
            .ok()
            .zip(usize::try_from(group.count).ok());
        let own = range.and_then(|(first, count)| materials.get_mut(first..first + count));
        let Some(own) = own else {
            return Err(format!("{} has a group without triangles", mesh.name));
        };
        own.fill(usize::try_from(group.material).unwrap_or(0));
    }

    let at_points = |from: &[[f32; 3]]| points.iter().map(|&v| from[v]).collect::<Vec<_>>();
    let width = weights
        .iter()
        .flat_map(|own| own.iter().rposition(|&w| w > 0.0))
        .max();
    let width = width.map_or(1, |last| last + 1);
    let named = |at: usize| {
        let own = vertices.names.get(at).filter(|name| !name.is_empty());
        own.unwrap_or(&rows.columns[at].name).clone()
    };
    let (mut coordinates, mut colors) = (Vec::new(), Vec::new());
    for (at, column) in rows.columns.iter().enumerate() {
        let name = column.name.to_ascii_lowercase();
        if name.starts_with("texturecoordinates") {
            let values = rows.floats::<2>(&column.name).unwrap_or_default();
            let values: Vec<_> = corners.iter().map(|&v| values[v]).collect();
            coordinates.push(json!({"name": named(at), "values": numbers.floats(&values)}));
        } else if name.contains("color") {
            let mut values = rows.floats::<4>(&column.name).unwrap_or_default();
            if column.width < 4 {
                values.iter_mut().for_each(|color| color[3] = 1.0);
            }
            let values: Vec<_> = corners.iter().map(|&v| values[v]).collect();
            colors.push(json!({"name": named(at), "values": numbers.floats(&values)}));
        }
    }
    let normals = rows.floats::<3>("Normal").map(|normals| {
        let normals: Vec<_> = corners.iter().map(|&v| normals[v]).collect();
        numbers.floats(&normals)
    });
    let of_points = |v: &usize| 0..width.min(MOST) * usize::from(*v < count);
    let all_bones = points
        .iter()
        .flat_map(|v| of_points(v).map(|i| bones[*v][i].max(0) as usize));
    let all_bones = numbers.integers(all_bones.collect::<Vec<_>>());
    let all_weights = points
        .iter()
        .flat_map(|v| of_points(v).map(|i| [weights[*v][i]]));
    let all_weights = numbers.floats(&all_weights.collect::<Vec<_>>());
    let shapes = shapes
        .iter()
        .map(|(name, shape)| json!({"name": name, "positions": numbers.floats(&at_points(shape))}));
    let shapes: Vec<_> = shapes.collect();
    Ok(Some(json!({
        "name": mesh.name,
        "materials": mesh.materials,
        "bones": mesh.bones.iter().map(|bone| &bone.name).collect::<Vec<_>>(),
        "positions": numbers.floats(&at_points(&positions)),
        "corners": numbers.integers(corner_points),
        "triangle_materials": numbers.integers(materials),
        "normals": normals,
        "coordinates": coordinates,
        "colors": colors,
        "bones_per_point": width,
        "point_bones": all_bones,
        "point_weights": all_weights,
        "shapes": shapes,
    })))
}

fn place_out(place: &Transform) -> Value {
    json!({
        "position": place.position,
        "orientation": place.orientation,
        "scale_shear": place.scale_shear,
    })
}

fn animation_out(animation: &Animation, rate: f32, numbers: &mut Numbers) -> Value {
    let count = (animation.duration * rate - 1e-3).ceil().max(0.0) as usize + 1;
    let times = (0..count).map(|i| (i as f32 / rate).min(animation.duration));
    let moments: Vec<_> = times.map(|time| animation.moment(time)).collect();
    let groups = animation.groups.iter().map(|group| {
        let tracks = group.tracks.iter().map(|track| {
            let all: Vec<_> = moments.iter().map(|at| track.sample(at)).collect();
            json!({
                "name": track.name,
                "positions": numbers.floats(&all.iter().map(|t| t.position).collect::<Vec<_>>()),
                "orientations":
                    numbers.floats(&all.iter().map(|t| t.orientation).collect::<Vec<_>>()),
                "scale_shears":
                    numbers.floats(&all.iter().map(|t| t.scale_shear).collect::<Vec<_>>()),
            })
        });
        let tracks: Vec<_> = tracks.collect();
        let vectors = group.vectors.iter().map(|vector| {
            let width = vector.values.dimension();
            let mut values = vec![0.0; width * count];
            for (at, out) in moments.iter().zip(values.chunks_exact_mut(width.max(1))) {
                vector.values.sample(at, out);
            }
            let values = numbers.put(values.iter().map(|v| v.to_le_bytes()));
            json!({"name": vector.name, "key": vector.key, "width": width, "values": values})
        });
        let vectors: Vec<_> = vectors.collect();
        let texts = group.texts.iter();
        let texts = texts.map(|track| json!({"name": track.name, "entries": track.entries}));
        json!({
            "name": group.name,
            "flags": group.flags,
            "morphs": group.flags & MORPHS != 0,
            "placement": place_out(&group.placement),
            "loop_translation": group.loop_translation,
            "tracks": tracks,
            "vectors": vectors,
            "texts": texts.collect::<Vec<_>>(),
        })
    });
    let groups: Vec<_> = groups.collect();
    json!({
        "name": animation.name,
        "duration": animation.duration,
        "rate": rate,
        "samples": count,
        "groups": groups,
    })
}

pub fn to_scene(args: &Args) -> Outcome {
    let output = args.need("output")?;
    let [path] = args.files.as_slice() else {
        return Err("this takes one file".to_string());
    };
    let rate = args.number::<f32>("rate")?.unwrap_or(30.0);
    if !(rate > 0.0 && rate.is_finite()) {
        return Err("--rate has to be more than 0".to_string());
    }
    let mut scene = job::read_scene(path)?;
    let axes = scene.tool.as_ref().map(|tool| tool.axes);
    match axes {
        Some(_) => scene.change_axes(&BLENDER).map_err(text)?,
        None => warn(format!(
            "{path} doesn't say which way is up, so nothing is turned"
        )),
    }
    let mut numbers = Numbers::default();
    let mut textures = Vec::new();
    for texture in &scene.textures {
        let picture = texture.picture(0, 0).ok();
        let picture = picture.filter(|picture| !picture.pixels.is_empty());
        textures.push(json!({
            "name": texture.file_name,
            "width": picture.as_ref().map_or(0, |picture| picture.width),
            "height": picture.as_ref().map_or(0, |picture| picture.height),
            "pixels": picture.map(|picture| numbers.put(picture.pixels)),
        }));
    }
    let materials = scene.materials.iter().enumerate();
    let materials = materials.map(|(place, material)| {
        let color = map_named(&scene.materials, place, |name| {
            Surface::Diffuse.is_called(name)
        });
        let color = color.or_else(|| textured(&scene.materials, place));
        let texture = color.and_then(|place| scene.materials[place].texture);
        json!({"name": material.name, "texture": texture})
    });
    let skeletons = scene.skeletons.iter().map(|skeleton| {
        let bones = skeleton.bones.iter().map(|bone| {
            let mut own = place_out(&bone.local);
            own["name"] = json!(bone.name);
            own["parent"] = json!(bone.parent);
            own["inverse"] = json!(bone.inverse_world);
            own
        });
        json!({"name": skeleton.name, "bones": bones.collect::<Vec<_>>()})
    });
    let meshes = scene
        .meshes
        .iter()
        .map(|mesh| mesh_out(&scene, mesh, &mut numbers));
    let meshes = meshes.collect::<Outcome<Vec<_>>>()?;
    let models = scene.models.iter().map(|model| {
        json!({
            "name": model.name,
            "skeleton": model.skeleton,
            "placement": place_out(&model.placement),
            "meshes": model.meshes,
        })
    });
    let animations = scene.animations.iter();
    let animations = animations.map(|own| animation_out(own, rate, &mut numbers));
    let whole = json!({
        "source": scene.source,
        "axes": axes.map(|axes| json!({
            "units_per_meter": axes.units_per_meter,
            "right": axes.right,
            "up": axes.up,
            "back": axes.back,
        })),
        "textures": textures,
        "materials": materials.collect::<Vec<_>>(),
        "skeletons": skeletons.collect::<Vec<_>>(),
        "meshes": meshes,
        "models": models.collect::<Vec<_>>(),
        "animations": animations.collect::<Vec<_>>(),
    });
    let mut said = whole.to_string();
    said.extend(std::iter::repeat_n(
        ' ',
        said.len().next_multiple_of(4) - said.len(),
    ));
    let mut data = MAGIC.to_vec();
    data.extend((said.len() as u32).to_le_bytes());
    data.extend(said.as_bytes());
    data.extend(numbers.0);
    job::write(Path::new(output), &data)
}

/// A part of the JSON text, with the numbers it points to.
#[derive(Clone, Copy)]
struct Part<'a> {
    value: &'a Value,
    numbers: &'a [u8],
    name: &'a str,
}

impl<'a> Part<'a> {
    fn get(self, name: &'a str) -> Option<Self> {
        let value = self.value.get(name).filter(|value| !value.is_null())?;
        Some(Self {
            value,
            name,
            ..self
        })
    }

    fn need(self, name: &'a str) -> Outcome<Self> {
        self.get(name)
            .ok_or_else(|| format!("the scene has no {name} in its {}", self.name))
    }

    fn wrong<T>(self) -> Outcome<T> {
        Err(format!("the scene has a wrong {}", self.name))
    }

    fn text(self, name: &'a str) -> Outcome<String> {
        let own = self.need(name)?;
        own.value
            .as_str()
            .map_or_else(|| own.wrong(), |text| Ok(text.to_string()))
    }

    fn number(self, name: &'a str) -> Outcome<f32> {
        let own = self.need(name)?;
        own.value
            .as_f64()
            .map_or_else(|| own.wrong(), |number| Ok(number as f32))
    }

    fn place(self, name: &'a str, len: usize) -> Outcome<Option<usize>> {
        let Some(own) = self.get(name) else {
            return Ok(None);
        };
        own.place_in(len).map(Some)
    }

    fn place_in(self, len: usize) -> Outcome<usize> {
        let place = self.value.as_u64().and_then(|n| usize::try_from(n).ok());
        place
            .filter(|&place| place < len)
            .map_or_else(|| self.wrong(), Ok)
    }

    fn list(self, name: &'a str) -> Outcome<Vec<Self>> {
        let Some(own) = self.get(name) else {
            return Ok(Vec::new());
        };
        let Some(all) = own.value.as_array() else {
            return own.wrong();
        };
        Ok(all.iter().map(|value| Self { value, ..own }).collect())
    }

    fn few<const N: usize>(self, name: &'a str) -> Outcome<[f32; N]> {
        let own = self.need(name)?;
        let all = own.value.as_array().filter(|all| all.len() == N);
        let all = all.and_then(|all| all.iter().map(|v| v.as_f64()).collect::<Option<Vec<_>>>());
        let Some(all) = all else {
            return own.wrong();
        };
        Ok(std::array::from_fn(|i| all[i] as f32))
    }

    fn raw(self, name: &'a str) -> Outcome<&'a [[u8; 4]]> {
        let own = self.need(name)?;
        let number = |name| {
            own.value
                .get(name)
                .and_then(Value::as_u64)
                .map(|n| n as usize)
        };
        let range = number("at").zip(number("count"));
        let range = range.and_then(|(at, count)| Some(at..at.checked_add(count.checked_mul(4)?)?));
        match range.and_then(|range| self.numbers.get(range)) {
            Some(bytes) => Ok(bytes.as_chunks().0),
            None => own.wrong(),
        }
    }

    fn floats(self, name: &'a str) -> Outcome<Vec<f32>> {
        let all = self
            .raw(name)?
            .iter()
            .map(|&bytes| f32::from_le_bytes(bytes));
        let all: Vec<f32> = all.collect();
        match all.iter().all(|number| number.is_finite()) {
            true => Ok(all),
            false => self.need(name)?.wrong(),
        }
    }

    fn vectors<const N: usize>(self, name: &'a str, count: usize) -> Outcome<Vec<[f32; N]>> {
        let all = self.floats(name)?;
        match all.len() == count * N {
            true => Ok(all.as_chunks().0.to_vec()),
            false => self.need(name)?.wrong(),
        }
    }

    fn places(self, name: &'a str, count: usize, below: usize) -> Outcome<Vec<usize>> {
        let all = self
            .raw(name)?
            .iter()
            .map(|&bytes| u32::from_le_bytes(bytes) as usize);
        let all: Vec<usize> = all.collect();
        match all.len() == count && all.iter().all(|&place| place < below) {
            true => Ok(all),
            false => self.need(name)?.wrong(),
        }
    }

    fn transform(self) -> Outcome<Transform> {
        let mut made = Transform::new(
            self.few("position")?,
            self.few("orientation")?,
            self.few("scale_shear")?,
        );
        made.find_parts();
        Ok(made)
    }
}

fn skeleton_in(own: Part) -> Outcome<Skeleton> {
    let mut skeleton = Skeleton {
        name: own.text("name")?,
        ..Skeleton::default()
    };
    for bone in own.list("bones")? {
        skeleton.bones.push(Bone {
            name: bone.text("name")?,
            parent: bone.place("parent", skeleton.bones.len())?,
            local: bone.transform()?,
            inverse_world: matrix::IDENTITY4,
            lod_error: 0.0,
            extra: None,
        });
    }
    match skeleton.find_inverses().first() {
        Some(&flat) => Err(format!("bone {} is flat", skeleton.bones[flat].name)),
        None => Ok(skeleton),
    }
}

fn mesh_in(own: Part, scene: &mut Scene) -> Outcome<Mesh> {
    let name = own.text("name")?;
    let materials = own.list("materials")?;
    let materials = materials.iter().map(|material| {
        (!material.value.is_null())
            .then(|| material.place_in(scene.materials.len()))
            .transpose()
    });
    let mut materials = materials.collect::<Outcome<Vec<_>>>()?;
    if materials.is_empty() {
        materials.push(None);
    }
    let mut bones = Vec::new();
    for bone in own.list("bones")? {
        let Some(name) = bone.value.as_str() else {
            return bone.wrong();
        };
        bones.push(BoneBinding {
            name: name.to_string(),
            ..BoneBinding::default()
        });
    }
    if bones.is_empty() {
        return Err(format!("{name} has no bone to move it"));
    }
    if bones.len() > 256 {
        return Err(format!(
            "{name} has {} bones, but 256 is the most",
            bones.len()
        ));
    }
    let points = own.raw("positions")?.len() / 3;
    let positions = own.vectors::<3>("positions", points)?;
    let count = own.raw("corners")?.len();
    if !count.is_multiple_of(3) {
        return own.need("corners")?.wrong();
    }
    let corners = own.places("corners", count, points)?;
    let of_triangles = own.places("triangle_materials", count / 3, materials.len())?;
    let normals = own.vectors::<3>("normals", count)?;

    let mut columns = vec![Column::new("Position", Kind::F32, 3)];
    if bones.len() > 1 {
        columns.push(Column::new("BoneWeights", Kind::UnitU8, ROOM));
        columns.push(Column::new("BoneIndices", Kind::U8, ROOM));
    }
    columns.push(Column::new("Normal", Kind::F32, 3));
    let of_points = columns.len();
    let (mut others, mut names) = (Vec::new(), vec![String::new(); of_points]);
    for (i, layer) in own.list("colors")?.into_iter().enumerate() {
        columns.push(Column::new(&format!("DiffuseColor{i}"), Kind::UnitU8, 4));
        names.push(layer.text("name")?);
        others.push(layer.vectors::<4>("values", count)?);
    }
    for (i, layer) in own.list("coordinates")?.into_iter().enumerate() {
        columns.push(Column::new(&format!("TextureCoordinates{i}"), Kind::F32, 2));
        names.push(layer.text("name")?);
        let values = layer.vectors::<2>("values", count)?;
        others.push(values.into_iter().map(|[u, v]| [u, v, 0.0, 0.0]).collect());
    }

    // The original's tools expect everything in a morph that is in the mesh, except for the bones.
    let of_morphs: Vec<_> = columns
        .iter()
        .filter(|column| !column.name.starts_with("Bone"))
        .cloned()
        .collect();
    let mut builder = MeshBuilder::new(columns, &Tolerances::default());
    let width = own.need("bones_per_point")?.place_in(1024)?;
    let point_bones = own.places("point_bones", points * width, bones.len())?;
    let weights = own.floats("point_weights")?;
    if weights.len() != point_bones.len() {
        return own.need("point_weights")?.wrong();
    }
    for (i, &position) in positions.iter().enumerate() {
        let range = i * width..(i + 1) * width;
        let both = point_bones[range.clone()]
            .iter()
            .copied()
            .zip(weights[range].iter().copied());
        let both: Vec<_> = both.filter(|(_, weight)| *weight > 0.0).collect();
        if both.is_empty() && bones.len() > 1 {
            return Err(format!("{name} has a vertex that no bone moves"));
        }
        builder.point(position, &both).map_err(text)?;
    }
    let mut made = vec![[0; 3]; of_triangles.len()];
    // The builder turns the order around.
    for (triangle, &material) in of_triangles.iter().enumerate().rev() {
        let three = std::array::from_fn(|side| {
            let corner = triangle * 3 + side;
            Corner {
                point: corners[corner],
                normal: normals[corner],
                others: others.iter().map(|layer| layer[corner]).collect(),
                ..Corner::default()
            }
        });
        made[triangle] = builder.triangle(material, &three).map_err(text)?;
    }
    let from: Vec<_> = (0..builder.vertex_count())
        .map(|v| builder.point_of(v))
        .collect();
    let (mut vertices, topology) = builder.finish(materials.len());
    vertices.names = names;

    let mut morphs = Vec::new();
    for shape in own.list("shapes")? {
        let mut rows = Rows::new(of_morphs.clone(), from.len());
        let moved = shape.vectors::<3>("positions", points)?;
        let turned = shape.vectors::<3>("normals", count)?;
        let difference = |new: &[f32; 3], old: &[f32; 3]| std::array::from_fn(|i| new[i] - old[i]);
        let away = from
            .iter()
            .map(|&point| difference(&moved[point], &positions[point]));
        rows.set_floats::<3>("Position", &away.collect::<Vec<_>>());
        let mut away = vec![[0.0; 3]; from.len()];
        for (corner, &vertex) in made.as_flattened().iter().enumerate() {
            away[vertex] = difference(&turned[corner], &normals[corner]);
        }
        rows.set_floats("Normal", &away);
        scene.vertices.push(trove_rig::mesh::Vertices {
            names: vec![String::new(); of_morphs.len()],
            rows,
            annotations: Vec::new(),
        });
        morphs.push(Morph {
            name: shape.text("name")?,
            vertices: Some(scene.vertices.len() - 1),
            deltas: true,
        });
    }
    scene.vertices.push(vertices);
    scene.topologies.push(topology);
    Ok(Mesh {
        name,
        vertices: Some(scene.vertices.len() - 1),
        topology: Some(scene.topologies.len() - 1),
        morphs,
        materials,
        bones,
        extra: None,
    })
}

/// How far curves can be off in meters, in degrees, and in parts of the size.
struct Precision {
    position: f32,
    turn: f32,
    size: f32,
}

/// Turns samples into the smallest curve that stays close to them.
fn curve(samples: &[f32], width: usize, step: f32, tolerance: f32, name: &str) -> Outcome<Curve> {
    let (formats, constant): (&[Format], _) = match width {
        3 => (&fit::POSITION_FORMATS, Format::D3Constant32f),
        4 => (&fit::ORIENTATION_FORMATS, Format::D4Constant32f),
        9 => (&fit::SCALE_SHEAR_FORMATS, Format::Constant32f),
        _ => (&[Format::K8uC8u, Format::K16uC16u], Format::Constant32f),
    };
    let settings = Fitting {
        degree: 2,
        tolerance,
        quaternions: width == 4,
        jumps: None,
        corners: None,
        free_start: true,
        keep_ends: true,
        fewer_knots: true,
        fewer_knots_anyway: false,
    };
    let choice = Choice {
        formats,
        constant,
        reduce: true,
        allow_worse: false,
    };
    let fitted = fit::compress(samples, width, step, &settings, &choice).map_err(text)?;
    if fitted.close {
        return Ok(fitted.curve);
    }
    // Straight lines from sample to sample are never off.
    let knots: Vec<f32> = (0..samples.len() / width)
        .map(|i| i as f32 * step)
        .collect();
    let mut samples = samples.to_vec();
    if width == 4 {
        trove_rig::curve::bspline::align_quaternions(samples.as_chunks_mut().0);
    }
    let lines = Curve::new(Format::K32fC32f, 1, width, &knots, &samples);
    lines.map_err(|error| format!("{name}: {error}"))
}

fn animation_in(own: Part, precision: &Precision) -> Outcome<Animation> {
    let name = own.text("name")?;
    let rate = own.number("rate")?;
    if !(rate > 0.0 && rate.is_finite()) {
        return own.need("rate")?.wrong();
    }
    let count = own.need("samples")?.place_in(1 << 24)?;
    if count < 2 {
        return Err(format!("{name} is shorter than two frames"));
    }
    let step = 1.0 / rate;
    let turn = fit::turn_tolerance(precision.turn);
    let mut groups = Vec::new();
    for group in own.list("groups")? {
        let mut made = TrackGroup {
            name: group.text("name")?,
            flags: group.need("flags")?.place_in(1 << 32)? as u32,
            placement: group.need("placement")?.transform()?,
            loop_translation: group.few("loop_translation")?,
            ..TrackGroup::default()
        };
        for track in group.list("tracks")? {
            let bone = track.text("name")?;
            let fit = |name, width: usize, tolerance| {
                let samples = track.floats(name)?;
                match samples.len() == width * count {
                    true => curve(&samples, width, step, tolerance, &bone),
                    false => track.need(name)?.wrong(),
                }
            };
            made.tracks.push(Track {
                position: fit("positions", 3, precision.position)?,
                orientation: fit("orientations", 4, turn)?,
                scale_shear: fit("scale_shears", 9, precision.size)?,
                name: bone,
                flags: 0,
            });
        }
        made.sort();
        for vector in group.list("vectors")? {
            let name = vector.text("name")?;
            let width = vector.need("width")?.place_in(1024)?;
            let samples = vector.floats("values")?;
            if width == 0 || samples.len() != width * count {
                return vector.need("values")?.wrong();
            }
            made.vectors.push(VectorTrack {
                key: vector.need("key")?.place_in(1 << 32)? as u32,
                values: curve(&samples, width, step, precision.size, &name)?,
                name,
            });
        }
        for track in group.list("texts")? {
            let mut entries = Vec::new();
            for entry in track.list("entries")? {
                let time = entry.value.get(0).and_then(Value::as_f64);
                let said = entry.value.get(1).and_then(Value::as_str);
                let Some((time, said)) = time.zip(said) else {
                    return entry.wrong();
                };
                entries.push((time as f32, said.to_string()));
            }
            made.texts.push(TextTrack {
                name: track.text("name")?,
                entries,
            });
        }
        groups.push(made);
    }
    Ok(Animation {
        name,
        duration: (count - 1) as f32 * step,
        time_step: step,
        oversampling: 1.0,
        groups,
        ..Animation::default()
    })
}

fn texture_in(own: Part) -> Outcome<Texture> {
    let file_name = own.text("name")?;
    if own.get("pixels").is_none() {
        return Ok(Texture {
            file_name,
            ..Texture::default()
        });
    }
    let size =
        ["width", "height"].map(|name| own.need(name).and_then(|side| side.place_in(1 << 16)));
    let [width, height] = size;
    let (width, height) = (width?, height?);
    let pixels = own.raw("pixels")?.to_vec();
    if pixels.len() != width * height {
        return own.need("pixels")?.wrong();
    }
    let packing = match own.text("format")?.as_str() {
        "raw" => Packing::Raw {
            layout: PixelLayout::rgba([8; 4]),
            align: 1,
        },
        "s3tc" if pixels.iter().all(|pixel| pixel[3] == 255) => Packing::Blocks,
        "s3tc" => Packing::BlocksBest,
        _ => return own.need("format")?.wrong(),
    };
    let picture = Picture {
        width,
        height,
        pixels,
    };
    let packed = Texture::pack([width, height], &[picture], 1, Filter::default(), packing);
    let packed = packed.map_err(|error| format!("{file_name}: {error}"))?;
    Ok(Texture {
        file_name,
        ..packed
    })
}

fn scene_in(whole: Part, version: &str) -> Outcome<Scene> {
    let mut parts = version.split('.').map(|part| part.parse().unwrap_or(0));
    let mut next = || parts.next().unwrap_or(0);
    let mut scene = Scene {
        tool: Some(Tool {
            name: "Blender".to_string(),
            version: [next(), next()],
            pointer_size: 64,
            axes: BLENDER,
            extra: None,
        }),
        exporter: Some(Exporter {
            name: "Trove-RIG".to_string(),
            ..Exporter::default()
        }),
        source: whole.text("source")?,
        ..Scene::default()
    };
    for texture in whole.list("textures")? {
        scene.textures.push(texture_in(texture)?);
    }
    let (mut materials, mut maps) = (Vec::new(), Vec::new());
    let own = whole.list("materials")?;
    for material in &own {
        let mut made = Material {
            name: material.text("name")?,
            ..Material::default()
        };
        // The picture belongs to a material of its own, like in files from other programs.
        if let Some(texture) = material.place("texture", scene.textures.len())? {
            let map = own.len() + maps.len();
            made.maps.push(("Diffuse Color".to_string(), Some(map)));
            maps.push(Material {
                name: format!("{} color", made.name),
                texture: Some(texture),
                ..Material::default()
            });
        }
        materials.push(made);
    }
    materials.extend(maps);
    scene.materials = materials;
    for skeleton in whole.list("skeletons")? {
        scene.skeletons.push(skeleton_in(skeleton)?);
    }
    for mesh in whole.list("meshes")? {
        let made = mesh_in(mesh, &mut scene)?;
        scene.meshes.push(made);
    }
    for model in whole.list("models")? {
        let meshes = model.list("meshes")?.into_iter();
        let meshes = meshes.map(|mesh| mesh.place_in(scene.meshes.len()).map(Some));
        let made = Model {
            name: model.text("name")?,
            skeleton: model.place("skeleton", scene.skeletons.len())?,
            placement: model.need("placement")?.transform()?,
            meshes: meshes.collect::<Outcome<_>>()?,
            extra: None,
        };
        let skeleton = made.skeleton.map(|place| &scene.skeletons[place]);
        for &mesh in made.meshes.iter().flatten() {
            let mesh = &scene.meshes[mesh];
            let there = |bone: &&BoneBinding| {
                skeleton.is_none_or(|skeleton| skeleton.bone_named_like(&bone.name).is_none())
            };
            if let Some(lost) = mesh.bones.iter().find(there) {
                return Err(format!("{} needs a bone {}", mesh.name, lost.name));
            }
        }
        scene.models.push(made);
    }
    let limits = whole.need("precision")?;
    let precision = Precision {
        position: limits.number("position")?,
        turn: limits.number("turn")?,
        size: limits.number("size")?,
    };
    for animation in whole.list("animations")? {
        scene.animations.push(animation_in(animation, &precision)?);
    }
    Ok(scene)
}

pub fn from_scene(args: &Args) -> Outcome {
    let output = args.need("output")?;
    let [path] = args.files.as_slice() else {
        return Err("this takes one file".to_string());
    };
    let data = std::fs::read(path).map_err(|error| format!("{path}: {error}"))?;
    let not_one = || format!("{path} is no scene from the Blender add-on");
    let rest = data.strip_prefix(MAGIC).ok_or_else(not_one)?;
    let (len, rest) = rest.split_first_chunk().ok_or_else(not_one)?;
    let len = u32::from_le_bytes(*len) as usize;
    let (said, numbers) = rest.split_at_checked(len).ok_or_else(not_one)?;
    let said: Value = serde_json::from_slice(said).map_err(|error| format!("{path}: {error}"))?;
    let whole = Part {
        value: &said,
        numbers,
        name: "root",
    };
    let mut scene = scene_in(whole, &whole.text("blender")?)?;
    scene.measure_bones();
    if whole.need("tangents")?.value.as_bool() == Some(true) {
        for mesh in scene.make_tangents().map_err(text)? {
            let name = &scene.meshes[mesh].name;
            warn(format!(
                "{name} has no texture coordinates to make tangents from"
            ));
        }
    }
    let axes = whole.need("axes")?;
    let axes = Axes {
        units_per_meter: axes.number("units_per_meter")?,
        origin: [0.0; 3],
        right: axes.few("right")?,
        up: axes.few("up")?,
        back: axes.few("back")?,
    };
    if axes.units_per_meter.is_nan() || axes.units_per_meter <= 0.0 {
        return whole.need("axes")?.wrong();
    }
    scene.change_axes(&axes).map_err(text)?;
    scene.shorten_indices();
    let built = scene.build().map_err(text)?;
    let file = scene.to_file(built.platform, &[]).map_err(text)?;
    job::write(Path::new(output), &file.write().map_err(text)?)
}
