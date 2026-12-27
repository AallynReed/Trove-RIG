//! Shapes: vertices, the triangles between them, and what moves them.

use crate::build::Fill;
use crate::error::FileError;
use crate::extra::{Extra, Rows};
use crate::file::Place;
use crate::tree::Object;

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

    pub(crate) fn write(&self, fill: &mut Fill) {
        fill.rows("Vertices", &self.rows).each(
            "VertexComponentNames",
            &self.names,
            |fill, name| {
                fill.text("String", name);
            },
        );
        Annotation::write(&self.annotations, fill, "Vertex");
    }
}

impl Annotation {
    fn read(object: &Object, of: &str) -> Result<Vec<Self>, FileError> {
        let sets = object.list(&format!("{of}AnnotationSets"))?;
        let sets = sets.iter().map(|set| {
            let set = set?;
            Ok(Self {
                name: set.text("Name")?.unwrap_or_default(),
                rows: Rows::read(&set, &format!("{of}Annotations"))?,
                to_rows: set.integer(&format!("IndicesMapFrom{of}ToAnnotation"))?,
                indices: numbers(&set, &format!("{of}AnnotationIndices"))?,
            })
        });
        sets.collect()
    }

    fn write(sets: &[Self], fill: &mut Fill, of: &str) {
        fill.each(&format!("{of}AnnotationSets"), sets, |fill, set| {
            fill.text("Name", &set.name)
                .rows(&format!("{of}Annotations"), &set.rows)
                .integer(&format!("IndicesMapFrom{of}ToAnnotation"), set.to_rows)
                .integers(&format!("{of}AnnotationIndices"), &set.indices);
        });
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

    pub(crate) fn write(&self, fill: &mut Fill) {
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
        Annotation::write(&self.annotations, fill, "Tri");
    }
}

fn numbers(object: &Object, name: &str) -> Result<Vec<i32>, FileError> {
    let list = object.list(name)?;
    if list.is_empty() {
        return Ok(Vec::new());
    }
    list.integers()
}
