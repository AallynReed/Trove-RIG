//! Everything in a file, ready to be changed and written again.

use std::collections::HashMap;

use crate::animation::{Animation, TrackGroup};
use crate::axes::Axes;
use crate::build::{Builder, Fill};
use crate::compression::Compression;
use crate::convert::convert_sharing;
use crate::error::{FileError, damaged};
use crate::extra::Extra;
use crate::file::{File, Place, Platform};
use crate::layout::Layout;
use crate::material::{Material, Texture};
use crate::matrix;
use crate::mesh::{Mesh, Topology, Vertices};
use crate::skeleton::Skeleton;
use crate::transform::{Similarity, Transform};
use crate::tree::{Object, Tree};
use crate::types::Types;

mod parts;
mod shape;
mod tidy;

pub use parts::Part;
pub use tidy::Element;

/// Things refer to each other by their places in these lists.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub tool: Option<Tool>,
    pub exporter: Option<Exporter>,
    /// The file this was made from.
    pub source: String,
    pub textures: Vec<Texture>,
    pub materials: Vec<Material>,
    pub skeletons: Vec<Skeleton>,
    pub vertices: Vec<Vertices>,
    pub topologies: Vec<Topology>,
    pub meshes: Vec<Mesh>,
    pub models: Vec<Model>,
    pub animations: Vec<Animation>,
    /// Track groups that no animation has.
    pub track_groups: Vec<TrackGroup>,
    pub extra: Option<Extra>,
}

/// The program a file was made with, and its axes.
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub name: String,
    pub version: [i32; 2],
    /// 32 or 64 bits.
    pub pointer_size: i32,
    pub axes: Axes,
    pub extra: Option<Extra>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Exporter {
    pub name: String,
    pub version: [i32; 4],
    pub extra: Option<Extra>,
}

/// Meshes on a skeleton.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    pub name: String,
    pub skeleton: Option<usize>,
    pub placement: Transform,
    pub meshes: Vec<Option<usize>>,
    pub extra: Option<Extra>,
}

/// Objects in the order they turn up in.
struct Shelf<'a> {
    objects: Vec<Object<'a>>,
    known: HashMap<Place, usize>,
}

impl<'a> Shelf<'a> {
    fn new(root: &Object<'a>, name: &str) -> Result<Self, FileError> {
        let mut shelf = Self {
            objects: Vec::new(),
            known: HashMap::new(),
        };
        for object in root.list(name)?.iter() {
            shelf.add(object?);
        }
        Ok(shelf)
    }

    fn add(&mut self, object: Object<'a>) -> usize {
        let next = self.objects.len();
        let place = *self.known.entry(object.place()).or_insert(next);
        if place == next {
            self.objects.push(object);
        }
        place
    }

    /// Extra data that is read from now on refers to these.
    fn list_as(&self, part: Part) {
        for (place, object) in self.objects.iter().enumerate() {
            object.tree().list(object.place(), part, place);
        }
    }

    fn read<T>(
        &self,
        mut read: impl FnMut(&Object<'a>) -> Result<T, FileError>,
    ) -> Result<Vec<T>, FileError> {
        self.objects.iter().map(&mut read).collect()
    }
}

impl Scene {
    /// Everything in a file, whichever version it is.
    pub fn open(file: &File) -> Result<Self, FileError> {
        let types = Types::standard();
        let info = types.named("FileInfo").expect("a standard type");
        let known = convert_sharing(&Tree::new(file), &types, info)?;
        let tree = Tree::new(&known);
        Self::read(&tree.root()?)
    }

    /// Everything where exporters put it. Sections without a format aren't packed.
    pub fn to_file(
        &self,
        platform: Platform,
        formats: &[(Compression, u32)],
    ) -> Result<File, FileError> {
        let built = self.build()?;
        let tree = Tree::with_budget(&built, usize::MAX);
        let mut layout = Layout::standard(&tree)?;
        layout.platform = platform;
        for (section, format) in layout.sections.iter_mut().zip(formats) {
            *section = *format;
        }
        layout.apply(&built)
    }

    /// From the root of a file, converted to `FileInfo`. What isn't in the root's lists, but is referred to, comes at
    /// the end of the lists here.
    pub fn read(root: &Object) -> Result<Self, FileError> {
        let mut textures = Shelf::new(root, "Textures")?;
        let mut materials = Shelf::new(root, "Materials")?;
        let mut skeletons = Shelf::new(root, "Skeletons")?;
        let mut vertices = Shelf::new(root, "VertexDatas")?;
        let mut topologies = Shelf::new(root, "TriTopologies")?;
        let mut meshes = Shelf::new(root, "Meshes")?;
        let mut groups = Shelf::new(root, "TrackGroups")?;

        let models = Shelf::new(root, "Models")?;
        textures.list_as(Part::Textures);
        materials.list_as(Part::Materials);
        skeletons.list_as(Part::Skeletons);
        vertices.list_as(Part::Vertices);
        topologies.list_as(Part::Topologies);
        meshes.list_as(Part::Meshes);
        models.list_as(Part::Models);
        let models = models.read(|model| {
            let mut bindings = Vec::new();
            for binding in model.list("MeshBindings")?.iter() {
                bindings.push(binding?.object("Mesh")?.map(|mesh| meshes.add(mesh)));
            }
            Ok(Model {
                name: model.text("Name")?.unwrap_or_default(),
                skeleton: model.object("Skeleton")?.map(|s| skeletons.add(s)),
                placement: model.transform("InitialPlacement")?,
                meshes: bindings,
                extra: Extra::read(model, "ExtendedData")?,
            })
        })?;
        let meshes = meshes.read(|mesh| {
            Mesh::read(
                mesh,
                |object| vertices.add(object),
                |object| topologies.add(object),
                |object| materials.add(object),
            )
        })?;
        let mut all_materials: Vec<Material>;
        loop {
            // What one refers to can turn up later.
            let known = [materials.objects.len(), textures.objects.len()];
            materials.list_as(Part::Materials);
            textures.list_as(Part::Textures);
            all_materials = Vec::new();
            while let Some(material) = materials.objects.get(all_materials.len()).cloned() {
                all_materials.push(Material::read(
                    &material,
                    |object| materials.add(object),
                    |object| textures.add(object),
                )?);
            }
            if known == [materials.objects.len(), textures.objects.len()] {
                break;
            }
        }

        let listed = groups.objects.len();
        let mut used = vec![false; listed];
        let animations = Shelf::new(root, "Animations")?;
        let animations = animations.read(|animation| {
            for group in animation.list("TrackGroups")?.iter() {
                let place = groups.add(group?);
                if let Some(used) = used.get_mut(place) {
                    *used = true;
                }
            }
            Animation::read(animation)
        })?;
        let loose = groups.objects.iter().zip(used);
        let loose = loose.filter(|(_, used)| !used);

        Ok(Self {
            tool: root
                .object("ArtToolInfo")?
                .map(|t| Tool::read(&t))
                .transpose()?,
            exporter: root
                .object("ExporterInfo")?
                .map(|e| Exporter::read(&e))
                .transpose()?,
            source: root.text("FromFileName")?.unwrap_or_default(),
            textures: textures.read(Texture::read)?,
            materials: all_materials,
            skeletons: skeletons.read(Skeleton::read)?,
            vertices: vertices.read(Vertices::read)?,
            topologies: topologies.read(Topology::read)?,
            meshes,
            models,
            animations,
            track_groups: loose
                .map(|(group, _)| TrackGroup::read(group))
                .collect::<Result<_, _>>()?,
            extra: Extra::read(root, "ExtendedData")?,
        })
    }

    /// Fails if something refers to a place that isn't there.
    pub fn build(&self) -> Result<File, FileError> {
        self.check()?;
        let types = &Types::standard();
        let out = &mut Builder::new();
        let mut room = |name: &str, count: usize| -> Vec<Place> {
            (0..count).map(|_| out.list_of(types, name, 1).1).collect()
        };
        let textures = room("Texture", self.textures.len());
        let materials = room("Material", self.materials.len());
        let skeletons = room("Skeleton", self.skeletons.len());
        let vertices = room("VertexData", self.vertices.len());
        let topologies = room("TriTopology", self.topologies.len());
        let meshes = room("Mesh", self.meshes.len());
        let models = room("Model", self.models.len());
        let animations = room("Animation", self.animations.len());
        for (part, places) in [
            (Part::Textures, &textures),
            (Part::Materials, &materials),
            (Part::Skeletons, &skeletons),
            (Part::Vertices, &vertices),
            (Part::Topologies, &topologies),
            (Part::Meshes, &meshes),
            (Part::Models, &models),
        ] {
            let places = places.iter().enumerate();
            let places = places.map(|(i, &at)| ((part, i), at));
            out.listed.extend(places);
        }

        fill(
            out,
            types,
            "Texture",
            &self.textures,
            &textures,
            Texture::write,
        );
        fill(
            out,
            types,
            "Material",
            &self.materials,
            &materials,
            |material, fill| {
                material.write(fill, &materials, &textures);
            },
        );
        for (skeleton, &at) in self.skeletons.iter().zip(&skeletons) {
            skeleton.write(&mut Fill::named_at(out, types, "Skeleton", at));
        }
        for (vertices, &at) in self.vertices.iter().zip(&vertices) {
            vertices.write(&mut Fill::named_at(out, types, "VertexData", at))?;
        }
        for (topology, &at) in self.topologies.iter().zip(&topologies) {
            topology.write(&mut Fill::named_at(out, types, "TriTopology", at))?;
        }
        fill(out, types, "Mesh", &self.meshes, &meshes, |mesh, fill| {
            mesh.write(fill, &vertices, &topologies, &materials);
        });
        fill(out, types, "Model", &self.models, &models, |model, fill| {
            fill.text("Name", &model.name)
                .reference("Skeleton", model.skeleton.map(|i| skeletons[i]))
                .transform("InitialPlacement", &model.placement)
                .each("MeshBindings", &model.meshes, |fill, mesh| {
                    fill.reference("Mesh", mesh.map(|i| meshes[i]));
                })
                .extra("ExtendedData", &model.extra);
        });
        let mut groups = Vec::new();
        for (animation, &at) in self.animations.iter().zip(&animations) {
            groups.extend(animation.write(&mut Fill::named_at(out, types, "Animation", at))?);
        }
        for group in &self.track_groups {
            let mut fill = Fill::named(out, types, "TrackGroup");
            group.write(&mut fill)?;
            groups.push(fill.at);
        }

        let tool = self.tool.as_ref().map(|tool| tool.write(out, types));
        let exporter = self.exporter.as_ref().map(|e| e.write(out, types));
        let mut root = Fill::named(out, types, "FileInfo");
        root.reference("ArtToolInfo", tool)
            .reference("ExporterInfo", exporter)
            .text("FromFileName", &self.source)
            .references("Textures", &textures)
            .references("Materials", &materials)
            .references("Skeletons", &skeletons)
            .references("VertexDatas", &vertices)
            .references("TriTopologies", &topologies)
            .references("Meshes", &meshes)
            .references("Models", &models)
            .references("TrackGroups", &groups)
            .references("Animations", &animations)
            .extra("ExtendedData", &self.extra);
        let root = root.at;
        let of = types.named("FileInfo").expect("a standard type");
        let of = out.of(types, of);
        Ok(std::mem::take(out).finish(of, root))
    }

    /// Turns, scales and moves everything.
    pub fn change(&mut self, by: &Similarity, tolerance: f32) -> Result<(), FileError> {
        for skeleton in &mut self.skeletons {
            skeleton.change(by);
        }
        let mut deltas = vec![false; self.vertices.len()];
        for morph in self.meshes.iter().flat_map(|mesh| &mesh.morphs) {
            if let Some(deltas) = morph.vertices.and_then(|i| deltas.get_mut(i)) {
                *deltas |= morph.deltas;
            }
        }
        for (vertices, deltas) in self.vertices.iter_mut().zip(deltas) {
            match deltas {
                true => vertices.rows.change_vertices(by, false, true),
                false => vertices.change(by, true, tolerance)?,
            }
        }
        if matrix::determinant3(&by.matrix) < 0.0 {
            self.topologies.iter_mut().for_each(Topology::flip);
        }
        for bone in self.meshes.iter_mut().flat_map(|mesh| &mut mesh.bones) {
            bone.change(by);
        }
        for model in &mut self.models {
            model.placement.change(by);
        }
        let groups = self.animations.iter_mut().flat_map(|a| &mut a.groups);
        for group in groups.chain(&mut self.track_groups) {
            group.change(by, tolerance)?;
        }
        Ok(())
    }

    /// Changes everything to other axes and units. Fails if the file doesn't say which ones it has.
    pub fn change_axes(&mut self, to: &Axes) -> Result<(), FileError> {
        const TOLERANCE: f32 = 1e-5;
        let by = self.tool.as_ref().and_then(|tool| tool.axes.change_to(to));
        let Some(mut by) = by else {
            return damaged("there is no way from its axes to these");
        };
        by.snap(TOLERANCE);
        self.change(&by, TOLERANCE)?;
        if let Some(tool) = &mut self.tool {
            tool.axes = *to;
        }
        Ok(())
    }

    fn check(&self) -> Result<(), FileError> {
        let all = |places: &mut dyn Iterator<Item = Option<usize>>, count: usize| {
            places.flatten().all(|place| place < count)
        };
        let maps = self.materials.iter().flat_map(|m| &m.maps);
        let morphs = self.meshes.iter().flat_map(|m| &m.morphs);
        let known = [
            all(
                &mut self.materials.iter().map(|m| m.texture),
                self.textures.len(),
            ),
            all(&mut maps.map(|map| map.1), self.materials.len()),
            all(
                &mut self.meshes.iter().map(|m| m.vertices),
                self.vertices.len(),
            ),
            all(&mut morphs.map(|m| m.vertices), self.vertices.len()),
            all(
                &mut self.meshes.iter().map(|m| m.topology),
                self.topologies.len(),
            ),
            all(
                &mut self.meshes.iter().flat_map(|m| m.materials.iter().copied()),
                self.materials.len(),
            ),
            all(
                &mut self.models.iter().map(|m| m.skeleton),
                self.skeletons.len(),
            ),
            all(
                &mut self.models.iter().flat_map(|m| m.meshes.iter().copied()),
                self.meshes.len(),
            ),
        ];
        match known.contains(&false) {
            true => damaged("something refers to what isn't there"),
            false => Ok(()),
        }
    }
}

fn fill<T>(
    out: &mut Builder,
    types: &Types,
    name: &str,
    items: &[T],
    places: &[Place],
    write: impl Fn(&T, &mut Fill),
) {
    for (item, &at) in items.iter().zip(places) {
        write(item, &mut Fill::named_at(out, types, name, at));
    }
}

impl Tool {
    fn read(object: &Object) -> Result<Self, FileError> {
        Ok(Self {
            name: object.text("FromArtToolName")?.unwrap_or_default(),
            version: [
                object.integer("ArtToolMajorRevision")?,
                object.integer("ArtToolMinorRevision")?,
            ],
            pointer_size: object.integer("ArtToolPointerSize")?,
            axes: Axes::from_tool(object)?,
            extra: Extra::read(object, "ExtendedData")?,
        })
    }

    fn write(&self, out: &mut Builder, types: &Types) -> Place {
        let mut fill = Fill::named(out, types, "ArtToolInfo");
        fill.text("FromArtToolName", &self.name)
            .integer("ArtToolMajorRevision", self.version[0])
            .integer("ArtToolMinorRevision", self.version[1])
            .integer("ArtToolPointerSize", self.pointer_size)
            .floats("UnitsPerMeter", &[self.axes.units_per_meter])
            .floats("Origin", &self.axes.origin)
            .floats("RightVector", &self.axes.right)
            .floats("UpVector", &self.axes.up)
            .floats("BackVector", &self.axes.back)
            .extra("ExtendedData", &self.extra);
        fill.at
    }
}

const EXPORTER_VERSION: [&str; 4] = [
    "ExporterMajorRevision",
    "ExporterMinorRevision",
    "ExporterCustomization",
    "ExporterBuildNumber",
];

impl Exporter {
    fn read(object: &Object) -> Result<Self, FileError> {
        let mut version = [0; 4];
        for (number, name) in version.iter_mut().zip(EXPORTER_VERSION) {
            *number = object.integer(name)?;
        }
        Ok(Self {
            name: object.text("ExporterName")?.unwrap_or_default(),
            version,
            extra: Extra::read(object, "ExtendedData")?,
        })
    }

    fn write(&self, out: &mut Builder, types: &Types) -> Place {
        let mut fill = Fill::named(out, types, "ExporterInfo");
        fill.text("ExporterName", &self.name)
            .extra("ExtendedData", &self.extra);
        for (&number, name) in self.version.iter().zip(EXPORTER_VERSION) {
            fill.integer(name, number);
        }
        fill.at
    }
}
