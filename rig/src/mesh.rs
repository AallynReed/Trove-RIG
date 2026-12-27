//! Shapes: vertices, the triangles between them, and what moves them.

pub mod builder;
pub(crate) mod order;
mod tangents;

use crate::build::Fill;
use crate::curve::Curve;
use crate::error::{FileError, damaged};
use crate::extra::Extra;
use crate::file::Place;
use crate::matrix::{self, Matrix3, Matrix4};
use crate::rows::Rows;
use crate::skeleton::Skeleton;
use crate::transform::Similarity;
use crate::tree::{Kind, Object};

/// All numbers are places in the lists of the scene.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub name: String,
    pub vertices: Option<usize>,
    pub topology: Option<usize>,
    pub morphs: Vec<Morph>,
    pub materials: Vec<Option<usize>>,
    /// Vertices name bones by their place in here.
    pub bones: Vec<BoneBinding>,
    pub extra: Option<Extra>,
}

/// Another shape that a mesh can take on in part.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Morph {
    pub name: String,
    pub vertices: Option<usize>,
    /// The vertices are differences to those of the mesh.
    pub deltas: bool,
}

/// A bone that moves vertices, and a box around them as seen from the bone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoneBinding {
    pub name: String,
    pub least: [f32; 3],
    pub most: [f32; 3],
    pub triangles: Vec<i32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Vertices {
    pub rows: Rows,
    /// Names for the columns, from the program the mesh was made with.
    pub names: Vec<String>,
    pub annotations: Vec<Annotation>,
}

/// More data for vertices or triangles.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Annotation {
    pub name: String,
    pub rows: Rows,
    /// Instead of rows, how each of the vertices changes over time.
    pub curves: Vec<Curve>,
    /// The indices say which row belongs to a vertex or triangle. Otherwise they say it the other way around.
    pub to_rows: i32,
    pub indices: Vec<i32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Topology {
    pub groups: Vec<Group>,
    /// Three for each triangle.
    pub indices: Vec<i32>,
    /// The indices are stored with 32 bits even if fewer would do.
    pub wide: bool,
    /// For each vertex the next one in the same place, in a circle.
    pub twins: Vec<i32>,
    /// A triangle for each vertex.
    pub triangles: Vec<i32>,
    /// For each side of each triangle the triangle next to it and which of its sides that is.
    pub neighbors: Vec<i32>,
    pub polygon_starts: Vec<i32>,
    pub polygons: Vec<i32>,
    pub bones: Vec<i32>,
    pub triangle_bones: Vec<i32>,
    pub annotations: Vec<Annotation>,
}

/// Triangles in a row with the same material.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Group {
    pub material: i32,
    pub first: i32,
    pub count: i32,
}

impl Mesh {
    pub(crate) fn read<'a>(
        object: &Object<'a>,
        mut vertices: impl FnMut(Object<'a>) -> usize,
        topology: impl FnOnce(Object<'a>) -> usize,
        mut material: impl FnMut(Object<'a>) -> usize,
    ) -> Result<Self, FileError> {
        let primary = object.object("PrimaryVertexData")?.map(&mut vertices);
        let mut morphs = Vec::new();
        for morph in object.list("MorphTargets")?.iter() {
            let morph = morph?;
            morphs.push(Morph {
                name: morph.text("ScalarName")?.unwrap_or_default(),
                vertices: morph.object("VertexData")?.map(&mut vertices),
                deltas: morph.integer("DataIsDeltas")? != 0,
            });
        }
        let mut materials = Vec::new();
        for binding in object.list("MaterialBindings")?.iter() {
            materials.push(binding?.object("Material")?.map(&mut material));
        }
        let bones = object.list("BoneBindings")?;
        let bones = bones.iter().map(|bone| BoneBinding::read(&bone?));
        Ok(Self {
            name: object.text("Name")?.unwrap_or_default(),
            vertices: primary,
            topology: object.object("PrimaryTopology")?.map(topology),
            morphs,
            materials,
            bones: bones.collect::<Result<_, _>>()?,
            extra: Extra::read(object, "ExtendedData")?,
        })
    }

    pub(crate) fn write(
        &self,
        fill: &mut Fill,
        vertices: &[Place],
        topologies: &[Place],
        materials: &[Place],
    ) {
        fill.text("Name", &self.name)
            .reference("PrimaryVertexData", self.vertices.map(|i| vertices[i]))
            .reference("PrimaryTopology", self.topology.map(|i| topologies[i]))
            .each("MorphTargets", &self.morphs, |fill, morph| {
                fill.text("ScalarName", &morph.name)
                    .reference("VertexData", morph.vertices.map(|i| vertices[i]))
                    .integer("DataIsDeltas", morph.deltas.into());
            })
            .each("MaterialBindings", &self.materials, |fill, material| {
                fill.reference("Material", material.map(|i| materials[i]));
            })
            .each("BoneBindings", &self.bones, |fill, bone| {
                fill.text("BoneName", &bone.name)
                    .floats("OBBMin", &bone.least)
                    .floats("OBBMax", &bone.most)
                    .integers("TriangleIndices", &bone.triangles);
            })
            .extra("ExtendedData", &self.extra);
    }
}

impl BoneBinding {
    fn read(object: &Object) -> Result<Self, FileError> {
        Ok(Self {
            name: object.text("BoneName")?.unwrap_or_default(),
            least: object.floats("OBBMin")?,
            most: object.floats("OBBMax")?,
            triangles: numbers(object, "TriangleIndices")?,
        })
    }
}

impl Vertices {
    pub(crate) fn read(object: &Object) -> Result<Self, FileError> {
        let names = object.texts("VertexComponentNames")?.into_iter();
        Ok(Self {
            rows: Rows::read(object, "Vertices")?,
            names: names
                .map(|name| String::from_utf8_lossy(&name).into_owned())
                .collect(),
            annotations: Annotation::read(object, "Vertex")?,
        })
    }

    pub(crate) fn write(&self, fill: &mut Fill) -> Result<(), FileError> {
        fill.rows("Vertices", &self.rows).each(
            "VertexComponentNames",
            &self.names,
            |fill, name| {
                fill.text("String", name);
            },
        );
        Annotation::write(&self.annotations, fill, "Vertex")
    }
}

impl Annotation {
    fn read(object: &Object, of: &str) -> Result<Vec<Self>, FileError> {
        let sets = object.list(&format!("{of}AnnotationSets"))?;
        let sets = sets.iter().map(|set| {
            let set = set?;
            let list = set.list(&format!("{of}Annotations"))?;
            let mut curves = Vec::new();
            if list.structure().has_curve() {
                for curve in list.iter() {
                    curves.push(Curve::read(&curve?, 3)?);
                }
            }
            Ok(Self {
                name: set.text("Name")?.unwrap_or_default(),
                rows: match curves.is_empty() {
                    true => Rows::read(&set, &format!("{of}Annotations"))?,
                    false => Rows::default(),
                },
                curves,
                to_rows: set.integer(&format!("IndicesMapFrom{of}ToAnnotation"))?,
                indices: numbers(&set, &format!("{of}AnnotationIndices"))?,
            })
        });
        sets.collect()
    }

    fn write(sets: &[Self], fill: &mut Fill, of: &str) -> Result<(), FileError> {
        let mut result = Ok(());
        fill.each(&format!("{of}AnnotationSets"), sets, |fill, set| {
            let name = format!("{of}Annotations");
            match set.curves.is_empty() {
                true => _ = fill.rows(&name, &set.rows),
                false => {
                    if let Err(error) = fill.curves(&name, &set.curves) {
                        result = Err(error);
                    }
                }
            }
            fill.text("Name", &set.name)
                .integer(&format!("IndicesMapFrom{of}ToAnnotation"), set.to_rows)
                .integers(&format!("{of}AnnotationIndices"), &set.indices);
        });
        result
    }
}

impl Topology {
    pub(crate) fn read(object: &Object) -> Result<Self, FileError> {
        let mut groups = Vec::new();
        for group in object.list("Groups")?.iter() {
            let group = group?;
            groups.push(Group {
                material: group.integer("MaterialIndex")?,
                first: group.integer("TriFirst")?,
                count: group.integer("TriCount")?,
            });
        }
        let mut indices = numbers(object, "Indices")?;
        let wide = !indices.is_empty();
        if !wide {
            indices = numbers(object, "Indices16")?;
            // They have no sign.
            indices.iter_mut().for_each(|index| *index &= 0xffff);
        }
        Ok(Self {
            groups,
            indices,
            wide,
            twins: numbers(object, "VertexToVertexMap")?,
            triangles: numbers(object, "VertexToTriangleMap")?,
            neighbors: numbers(object, "SideToNeighborMap")?,
            polygon_starts: numbers(object, "PolygonIndexStarts")?,
            polygons: numbers(object, "PolygonIndices")?,
            bones: numbers(object, "BonesForTriangle")?,
            triangle_bones: numbers(object, "TriangleToBoneIndices")?,
            annotations: Annotation::read(object, "Tri")?,
        })
    }

    pub(crate) fn write(&self, fill: &mut Fill) -> Result<(), FileError> {
        fill.each("Groups", &self.groups, |fill, group| {
            fill.integer("MaterialIndex", group.material)
                .integer("TriFirst", group.first)
                .integer("TriCount", group.count);
        });
        if self.wide || self.indices.iter().any(|&i| u16::try_from(i).is_err()) {
            fill.integers("Indices", &self.indices);
        } else {
            let short = self.indices.iter().map(|&i| (i as u16).to_le_bytes());
            fill.numbers("Indices16", &short.collect::<Vec<_>>().concat());
        }
        fill.integers("VertexToVertexMap", &self.twins)
            .integers("VertexToTriangleMap", &self.triangles)
            .integers("SideToNeighborMap", &self.neighbors)
            .integers("PolygonIndexStarts", &self.polygon_starts)
            .integers("PolygonIndices", &self.polygons)
            .integers("BonesForTriangle", &self.bones)
            .integers("TriangleToBoneIndices", &self.triangle_bones);
        Annotation::write(&self.annotations, fill, "Tri")
    }
}

fn numbers(object: &Object, name: &str) -> Result<Vec<i32>, FileError> {
    let list = object.list(name)?;
    if list.is_empty() {
        return Ok(Vec::new());
    }
    list.integers()
}

fn dot(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The number that weights of this kind add up to, if they are whole numbers.
fn whole_weight(kind: Kind) -> Option<i32> {
    Some(match kind {
        Kind::UnitI8 => 0x7f,
        Kind::UnitU8 => 0xff,
        Kind::UnitI16 => 0x7fff,
        Kind::UnitU16 => 0xffff,
        _ => return None,
    })
}

/// The direction with length 1, or 0 if it is hardly there.
fn normalized(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    match length <= 1e-5 {
        true => [0.0; 3],
        false => v.map(|v| v * (1.0 / length)),
    }
}

const DIRECTIONS: [&str; 4] = ["Normal", "Tangent", "Binormal", "TangentBinormalCross"];

/// Vertices.
impl Rows {
    /// Turns everything around with the axes. `deltas` are differences between vertices, so they don't move and keep
    /// their lengths in proportion.
    pub fn change_vertices(&mut self, by: &Similarity, normalize: bool, deltas: bool) {
        if let Some(mut positions) = self.floats::<3>("Position") {
            for position in &mut positions {
                *position = matrix::apply3(&by.matrix, position);
                if !deltas {
                    *position = std::array::from_fn(|i| position[i] + by.offset[i]);
                }
            }
            self.set_floats("Position", &positions);
        }
        let turn = matrix::transpose3(&by.back);
        let m = &by.matrix;
        let long = |a: f32, b: f32, c: f32| (a * a + b * b + c * c).sqrt();
        let lengths = [
            long(m[0], m[1], m[2]),
            long(m[3], m[4], m[5]),
            long(m[6], m[7], m[8]),
        ];
        let size = (lengths[1] + lengths[0] + lengths[2]) * 0.333_333_34;
        self.map_directions(|direction| {
            let mut direction = matrix::apply3(&turn, direction);
            if deltas {
                direction = direction.map(|v| v * size);
            }
            if normalize {
                normalized(direction)
            } else {
                direction
            }
        });
    }

    /// Where bones move the vertices to. `bones` are from `MeshBinding::matrices`. Directions don't get back to length 1.
    pub fn pose_vertices(&mut self, bones: &[Matrix4]) -> Result<(), FileError> {
        let count = self.len();
        let step = self.step();
        let find = |name| {
            let found = self.column(name);
            found.map(|(column, at)| (column.clone(), at))
        };
        let (weights, indices) = (find("BoneWeights"), find("BoneIndices"));
        let width = indices.as_ref().map_or(1, |(column, _)| column.width);
        let (mut own, mut ids) = (vec![0.0; width], vec![0; width]);
        let mut blends = Vec::with_capacity(count);
        for row in self.data.chunks_exact(step) {
            own.fill(0.0);
            own[0] = 1.0;
            if let Some((column, at)) = &weights {
                column.load(&row[*at..][..column.size()], &mut own);
            }
            if let Some((column, at)) = &indices {
                column.load_integers(&row[*at..][..column.size()], &mut ids);
            }
            let mut blend: Option<[f32; 12]> = None;
            for (&weight, &id) in own.iter().zip(&ids) {
                let Some(bone) = usize::try_from(id).ok().and_then(|id| bones.get(id)) else {
                    return damaged("a vertex with a bone that isn't there");
                };
                let part = |i: usize| bone[i / 3 * 4 + i % 3];
                blend = Some(match blend {
                    None if width == 1 => std::array::from_fn(part),
                    None => std::array::from_fn(|i| weight * part(i)),
                    Some(sum) => std::array::from_fn(|i| sum[i] + weight * part(i)),
                });
            }
            blends.push(blend.unwrap_or_default());
        }
        let turn = |m: &[f32; 12], v: &[f32; 3]| -> [f32; 3] {
            std::array::from_fn(|i| v[1] * m[3 + i] + v[0] * m[i] + v[2] * m[6 + i])
        };
        for name in ["Position"].into_iter().chain(DIRECTIONS) {
            let Some(mut values) = self.floats::<3>(name) else {
                continue;
            };
            for (value, blend) in values.iter_mut().zip(&blends) {
                *value = turn(blend, value);
                if name == "Position" {
                    (0..3).for_each(|i| value[i] += blend[9 + i]);
                }
            }
            self.set_floats(name, &values);
        }
        Ok(())
    }

    fn map_directions(&mut self, change: impl Fn(&[f32; 3]) -> [f32; 3]) {
        for name in DIRECTIONS {
            if let Some(mut directions) = self.floats::<3>(name) {
                directions.iter_mut().for_each(|v| *v = change(v));
                self.set_floats(name, &directions);
            }
        }
    }

    /// Makes normals and tangents 1 long.
    pub fn normalize_vertices(&mut self) {
        self.map_directions(|direction| normalized(*direction));
    }

    /// Makes the weights of the bones add up to exactly 1. Bones that don't count become the first.
    pub fn fix_weights(&mut self) {
        let Some((column, start)) = self.column("BoneWeights") else {
            return;
        };
        let (column, step) = (column.clone(), self.step());
        let bones = self.column("BoneIndices");
        let bones = bones.map(|(bones, start)| (bones.kind.size(0), bones.width, start));
        let whole = whole_weight(column.kind);
        let mut weights = vec![0.0; column.width];
        for row in self.data.chunks_exact_mut(step) {
            let bytes = &mut row[start..][..column.size()];
            column.load(bytes, &mut weights);
            let sum = weights.iter().fold(0.0, |sum, weight| sum + weight);
            if sum == 0.0 {
                weights.fill(0.0);
                weights[0] = 1.0;
            } else {
                weights.iter_mut().for_each(|weight| *weight *= 1.0 / sum);
            }
            column.store(&weights, bytes);
            if let Some(whole) = whole {
                fix_sum(bytes, column.kind, whole);
            }
            if let Some((size, width, start)) = bones {
                for i in (1..width.min(weights.len())).filter(|&i| weights[i] == 0.0) {
                    row.copy_within(start..start + size, start + i * size);
                }
            }
        }
    }

    /// How many bones a vertex can have.
    pub fn bones_per_vertex(&self) -> usize {
        let column = self.column("BoneWeights").or(self.column("BoneIndices"));
        column.map_or(0, |(column, _)| column.width)
    }

    /// The smallest box around all vertices.
    pub fn bounds(&self) -> Option<[[f32; 3]; 2]> {
        let positions = self.floats::<3>("Position")?;
        let first = *positions.first()?;
        Some(positions.iter().fold([first; 2], |[least, most], v| {
            [
                std::array::from_fn(|i| least[i].min(v[i])),
                std::array::from_fn(|i| most[i].max(v[i])),
            ]
        }))
    }
}

/// Spreads what rounding took or gave over the numbers.
fn fix_sum(bytes: &mut [u8], kind: Kind, whole: i32) {
    let size = kind.size(0);
    let raw = match kind {
        Kind::UnitI8 => Kind::I8,
        Kind::UnitU8 => Kind::U8,
        Kind::UnitI16 => Kind::I16,
        _ => Kind::U16,
    };
    let numbers = bytes.chunks_exact(size);
    let mut numbers: Vec<i32> = numbers.filter_map(|bytes| raw.integer(bytes)).collect();
    let mut left = whole - numbers.iter().sum::<i32>();
    while left > 0 {
        for number in numbers.iter_mut().filter(|number| **number < whole) {
            if left > 0 {
                *number += 1;
                left -= 1;
            }
        }
    }
    while left < 0 {
        for number in numbers.iter_mut().rev().filter(|number| **number > 0) {
            if left < 0 {
                *number -= 1;
                left += 1;
            }
        }
    }
    for (bytes, number) in bytes.chunks_exact_mut(size).zip(numbers) {
        bytes.copy_from_slice(&number.to_le_bytes()[..size]);
    }
}

impl Vertices {
    pub fn change(
        &mut self,
        by: &Similarity,
        normalize: bool,
        tolerance: f32,
    ) -> Result<(), FileError> {
        self.rows.change_vertices(by, normalize, false);
        let rows = |m: &Matrix3| {
            let rows = [[m[0], m[1], m[2]], [m[3], m[4], m[5]], [m[6], m[7], m[8]]];
            let rows = rows.map(|row| if normalize { normalized(row) } else { row });
            Similarity {
                offset: [0.0; 3],
                matrix: std::array::from_fn(|i| rows[i / 3][i % 3]),
                back: by.back,
            }
        };
        let turn = rows(&matrix::transpose3(&by.back));
        let along = rows(&by.matrix);
        for annotation in &mut self.annotations {
            let by = match annotation.name.as_str() {
                "VertexMorphCurvePosition" => by,
                "VertexMorphCurveNormal" | "VertexMorphCurveTangentBinormalCross" => &turn,
                "VertexMorphCurveTangent" | "VertexMorphCurveBinormal" => &along,
                _ => continue,
            };
            for curve in &mut annotation.curves {
                if !curve.is_identity() {
                    curve.change_vectors(by, tolerance)?;
                }
            }
        }
        Ok(())
    }
}

impl Topology {
    /// Turns all triangles around.
    pub fn flip(&mut self) {
        for triangle in self.indices.as_chunks_mut::<3>().0 {
            triangle.swap(0, 2);
        }
        for sides in self.neighbors.as_chunks_mut::<3>().0 {
            sides.swap(0, 1);
            for side in sides {
                *side ^= i32::from(*side & 3 < 2);
            }
        }
    }

    /// Changes the material of each group from the place in `to` to the number there.
    pub fn change_materials(&mut self, to: &[i32]) {
        for group in &mut self.groups {
            let new = usize::try_from(group.material)
                .ok()
                .and_then(|old| to.get(old));
            group.material = new.copied().unwrap_or(group.material);
        }
    }
}

impl BoneBinding {
    /// The box around the changed box.
    pub fn change(&mut self, by: &Similarity) {
        let mut corners = (0..8).map(|corner| {
            let side = |i: usize| {
                if corner >> i & 1 == 0 {
                    self.least[i]
                } else {
                    self.most[i]
                }
            };
            let moved = matrix::apply3(&by.matrix, &[side(0), side(1), side(2)]);
            std::array::from_fn(|i| moved[i] + by.offset[i])
        });
        let first: [f32; 3] = corners.next().expect("a box has corners");
        let (least, most) = corners.fold((first, first), |(least, most), v| {
            (
                std::array::from_fn(|i| least[i].min(v[i])),
                std::array::from_fn(|i| most[i].max(v[i])),
            )
        });
        (self.least, self.most) = (least, most);
    }
}

/// Which bones of a skeleton move a mesh.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshBinding {
    /// For each bone of the mesh the one of the skeleton it was made for.
    pub from: Vec<usize>,
    /// The same for the skeleton that moves it.
    pub to: Vec<usize>,
}

impl MeshBinding {
    /// Also gives the names of bones that a skeleton doesn't have. The first bone stands in for them.
    pub fn new<'a>(mesh: &'a Mesh, from: &Skeleton, to: &Skeleton) -> (Self, Vec<&'a str>) {
        let mut missing = Vec::new();
        let mut find = |skeleton: &Skeleton| {
            let find = |bone: &'a BoneBinding| {
                let found = skeleton.bone_named(&bone.name);
                if found.is_none() {
                    missing.push(bone.name.as_str());
                }
                found.unwrap_or(0)
            };
            mesh.bones.iter().map(find).collect()
        };
        let new = Self {
            from: find(from),
            to: find(to),
        };
        (new, missing)
    }

    /// What moves the vertices of each bone from where they rest to where `world` has the bone.
    pub fn matrices(&self, from: &Skeleton, world: &[Matrix4]) -> Vec<Matrix4> {
        let bones = self.from.iter().zip(&self.to);
        let bones = bones
            .map(|(&own, &to)| matrix::multiply4x3(&from.bones[own].inverse_world, &world[to]));
        bones.collect()
    }
}

impl Mesh {
    /// Whether it moves with a single bone, as one piece.
    pub fn is_rigid(&self) -> bool {
        self.bones.len() < 2
    }
}
