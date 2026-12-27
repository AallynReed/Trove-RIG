//! Changing how meshes are put together, but not what they look like.

use std::collections::BTreeMap;

use super::Scene;
use crate::error::{FileError, damaged};
use crate::mesh::builder::{Corner, MeshBuilder, Tolerances};
use crate::mesh::{Annotation, BoneBinding, Group, Mesh, Morph, Topology, Vertices, order};
use crate::rows::{Column, Rows};
use crate::tree::Kind;
use crate::types::Member;

/// How many bones of a vertex are looked at.
const WEIGHTS: usize = 8;

/// What the original evens out tangents with.
const EVEN: f32 = 0.25;

const POINT: [&str; 3] = ["Position", "BoneWeights", "BoneIndices"];
const FRAME: [&str; 3] = ["Tangent", "Binormal", "TangentBinormalCross"];

/// The corners of all triangles as vertices, if there are that many.
fn corners(topology: &Topology, count: usize) -> Result<Vec<[usize; 3]>, FileError> {
    let (triangles, rest) = topology.indices.as_chunks::<3>();
    let vertex = |&i: &i32| usize::try_from(i).ok().filter(|&i| i < count);
    let whole = rest.is_empty();
    let found = triangles.iter().map(|corners| {
        let [a, b, c] = corners.each_ref().map(vertex);
        Some([a?, b?, c?])
    });
    match found.collect() {
        Some(found) if whole => Ok(found),
        _ => damaged("a triangle without a vertex"),
    }
}

/// The triangles of a group.
fn range(group: &Group, count: usize) -> Result<std::ops::Range<usize>, FileError> {
    let whole = |number: i32| usize::try_from(number).ok();
    let range = whole(group.first)
        .zip(whole(group.count))
        .map(|(first, own)| first..first + own);
    match range {
        Some(range) if range.end <= count => Ok(range),
        _ => damaged("a group with more triangles than there are"),
    }
}

fn to_indices(corners: &[[usize; 3]]) -> Vec<i32> {
    corners.as_flattened().iter().map(|&v| v as i32).collect()
}

fn pick<T: Clone>(from: &[T], places: &[usize]) -> Vec<T> {
    let found = places.iter().filter_map(|&place| from.get(place));
    found.cloned().collect()
}

impl Rows {
    /// The rows in these places. Those that aren't there are 0.
    fn picked(&self, places: &[usize]) -> Self {
        let step = self.step();
        let mut new = Self::new(self.columns.clone(), places.len());
        for (row, &place) in new.data.chunks_exact_mut(step.max(1)).zip(places) {
            if let Some(old) = self.data.get(place * step..(place + 1) * step) {
                row.copy_from_slice(old);
            }
        }
        new
    }
}

impl Annotation {
    fn picked(&self, places: &[usize]) -> Self {
        let mut new = self.clone();
        if self.to_rows != 0 {
            new.indices = pick(&self.indices, places);
        } else if self.indices.is_empty() {
            if !self.rows.is_empty() {
                new.rows = self.rows.picked(places);
            }
            if !self.curves.is_empty() {
                new.curves = pick(&self.curves, places);
            }
        } else {
            // Each row can only go to one vertex, or to none if it is gone.
            let to = |old: &i32| places.iter().position(|&place| place as i32 == *old);
            let indices = self.indices.iter().map(to);
            new.indices = indices.map(|i| i.map_or(-1, |i| i as i32)).collect();
        }
        new
    }
}

impl Vertices {
    /// The vertices in these places.
    fn picked(&self, places: &[usize]) -> Self {
        Self {
            rows: self.rows.picked(places),
            names: self.names.clone(),
            annotations: self.annotations.iter().map(|a| a.picked(places)).collect(),
        }
    }

    /// The bones of each vertex, without those that don't count.
    fn bones(&self) -> Vec<Vec<usize>> {
        let mut own = self.rows.converted(vec![
            Column::new("BoneWeights", Kind::UnitU8, WEIGHTS),
            Column::new("BoneIndices", Kind::I32, WEIGHTS),
        ]);
        own.fix_weights();
        let weights = own.floats::<WEIGHTS>("BoneWeights").unwrap_or_default();
        let bones = own.integers::<WEIGHTS>("BoneIndices").unwrap_or_default();
        let rows = weights.iter().zip(&bones).map(|(weights, bones)| {
            let own = weights
                .iter()
                .zip(bones)
                .filter(|(weight, _)| **weight > 0.0);
            own.map(|(_, &bone)| bone.max(0) as usize).collect()
        });
        rows.collect()
    }

    /// Gives the bones other numbers. Those that are gone become the first of the vertex.
    fn change_bones(&mut self, to: &[Option<usize>]) {
        let step = self.rows.step();
        let Some((column, at)) = self.rows.column("BoneIndices") else {
            return;
        };
        let (column, size) = (column.clone(), column.size());
        let mut bones = vec![0; column.width];
        for row in self.rows.data.chunks_exact_mut(step) {
            let bytes = &mut row[at..][..size];
            column.load_integers(bytes, &mut bones);
            let new = |bone: i32| {
                let new = usize::try_from(bone).ok().and_then(|bone| *to.get(bone)?);
                new.map(|bone| bone as i32)
            };
            let first = new(bones[0]).unwrap_or(0);
            bones.iter_mut().for_each(|b| *b = new(*b).unwrap_or(first));
            column.store_integers(&bones, bytes);
        }
    }
}

/// Some triangles of a mesh that don't need more than so many bones.
struct Piece {
    material: Option<usize>,
    corners: Vec<[usize; 3]>,
    /// For each vertex the one it was before.
    vertices: Vec<usize>,
    /// For each bone whether it is needed.
    bones: Vec<bool>,
}

impl Piece {
    fn new(material: Option<usize>, bones: usize) -> Self {
        Self {
            material,
            corners: Vec::new(),
            vertices: Vec::new(),
            bones: vec![false; bones],
        }
    }

    fn add(&mut self, corners: &[usize; 3], places: &mut [Option<usize>]) {
        self.corners.push(corners.map(|old| {
            *places[old].get_or_insert_with(|| {
                self.vertices.push(old);
                self.vertices.len() - 1
            })
        }));
    }
}

/// Each piece starts with the first triangle that is left and takes those that need the fewest new bones.
fn pieces(
    mesh: &Mesh,
    vertices: &Vertices,
    topology: &Topology,
    limit: usize,
) -> Result<Vec<Piece>, FileError> {
    let of_vertices = vertices.bones();
    let count = mesh.bones.len();
    if of_vertices.iter().flatten().any(|&bone| bone >= count) {
        return damaged("a vertex with a bone that isn't there");
    }
    let corners = corners(topology, of_vertices.len())?;
    let needed = corners.iter().map(|corners| {
        let mut bones = Vec::new();
        for &bone in corners.iter().flat_map(|&v| &of_vertices[v]) {
            if !bones.contains(&bone) {
                bones.push(bone);
            }
        }
        bones
    });
    let needed: Vec<Vec<usize>> = needed.collect();
    if let Some(most) = needed.iter().map(Vec::len).max()
        && most > limit
    {
        return damaged(format!("one triangle of {} needs {most} bones", mesh.name));
    }
    let mut pieces = Vec::new();
    for group in &topology.groups {
        let mut left: Vec<usize> = range(group, corners.len())?.collect();
        let material = usize::try_from(group.material).ok();
        let material = material.and_then(|place| *mesh.materials.get(place)?);
        while !left.is_empty() {
            let mut piece = Piece::new(material, count);
            let mut places = vec![None; of_vertices.len()];
            loop {
                let mut best: Option<(usize, usize, usize)> = None;
                left.retain(|&triangle| {
                    let bones = &needed[triangle];
                    let known = bones.iter().filter(|&&bone| piece.bones[bone]).count();
                    let new = bones.len() - known;
                    if new == 0 {
                        piece.add(&corners[triangle], &mut places);
                    } else if best.is_none_or(|b| new < b.1 || new == b.1 && known > b.2) {
                        best = Some((triangle, new, known));
                    }
                    new > 0
                });
                let used = piece.bones.iter().filter(|&&used| used).count();
                match best {
                    Some((triangle, new, _)) if used + new <= limit => {
                        needed[triangle].iter().for_each(|&b| piece.bones[b] = true);
                    }
                    _ => break,
                }
            }
            pieces.push(piece);
        }
    }
    Ok(pieces)
}

impl Scene {
    /// Copies the vertices and triangles of a mesh if anything else uses them.
    fn own_shape(&mut self, place: usize) {
        let vertices = |mesh: &Mesh| -> Vec<usize> {
            let morphs = mesh.morphs.iter().map(|morph| morph.vertices);
            [mesh.vertices]
                .into_iter()
                .chain(morphs)
                .flatten()
                .collect()
        };
        let uses = |place: usize| {
            self.meshes
                .iter()
                .flat_map(vertices)
                .filter(move |&v| v == place)
        };
        let shared = |place: &usize| uses(*place).count() > 1;
        let shared: Vec<usize> = vertices(&self.meshes[place])
            .into_iter()
            .filter(shared)
            .collect();
        let topology = self.meshes[place].topology;
        let users = self.meshes.iter().filter(|mesh| mesh.topology == topology);
        let many = users.count() > 1;

        let mesh = &mut self.meshes[place];
        if let Some(topology) = &mut mesh.topology
            && many
        {
            self.topologies.push(self.topologies[*topology].clone());
            *topology = self.topologies.len() - 1;
        }
        let morphs = mesh.morphs.iter_mut().map(|morph| &mut morph.vertices);
        let own = [&mut mesh.vertices].into_iter().chain(morphs).flatten();
        for vertices in own.filter(|vertices| shared.contains(vertices)) {
            self.vertices.push(self.vertices[*vertices].clone());
            *vertices = self.vertices.len() - 1;
        }
    }

    /// Fails if a morph has other vertices than its mesh.
    fn check_morphs(&self, mesh: &Mesh, count: usize) -> Result<(), FileError> {
        let mut own = mesh.morphs.iter().filter_map(|morph| morph.vertices);
        match own.all(|vertices| self.vertices[vertices].rows.len() == count) {
            true => Ok(()),
            false => damaged(format!("a morph of {} has other vertices", mesh.name)),
        }
    }

    /// Brings triangles and vertices into an order that graphics cards are fast with, and drops unused vertices.
    pub fn order_triangles(&mut self) -> Result<(), FileError> {
        for place in 0..self.meshes.len() {
            self.own_shape(place);
            let mesh = &self.meshes[place];
            let (Some(vertices), Some(topology)) = (mesh.vertices, mesh.topology) else {
                continue;
            };
            let count = self.vertices[vertices].rows.len();
            self.check_morphs(mesh, count)?;
            let old = &self.topologies[topology];
            let mut corners = corners(old, count)?;
            for group in &old.groups {
                let range = range(group, corners.len())?;
                let new = order::for_cache(&corners[range.clone()], count);
                corners[range].copy_from_slice(&new);
            }
            let mut places = vec![None; count];
            let mut kept = Vec::new();
            for v in corners.as_flattened_mut() {
                let old = *v;
                *v = *places[old].get_or_insert_with(|| {
                    kept.push(old);
                    kept.len() - 1
                });
            }
            let morphs = mesh.morphs.iter().filter_map(|morph| morph.vertices);
            for vertices in morphs.chain([vertices]).collect::<Vec<_>>() {
                self.vertices[vertices] = self.vertices[vertices].picked(&kept);
            }
            self.topologies[topology] = Topology {
                groups: std::mem::take(&mut self.topologies[topology].groups),
                indices: to_indices(&corners),
                wide: true,
                ..Topology::default()
            };
        }
        Ok(())
    }

    /// Breaks meshes with more bones apart, and finds the boxes around the bones again. With `number` the new meshes
    /// get a number after their name.
    pub fn split_meshes(&mut self, limit: usize, number: bool) -> Result<(), FileError> {
        let mut moves = Vec::with_capacity(self.meshes.len());
        let mut meshes = Vec::new();
        let (mut old_vertices, mut old_topologies) = (Vec::new(), Vec::new());
        for mesh in std::mem::take(&mut self.meshes) {
            let first = meshes.len();
            match (mesh.vertices, mesh.topology) {
                (Some(vertices), Some(topology)) if mesh.bones.len() > limit => {
                    let new = self.split(&mesh, vertices, topology, limit, number)?;
                    meshes.extend(new);
                    old_vertices.push(vertices);
                    old_vertices.extend(mesh.morphs.iter().filter_map(|m| m.vertices));
                    old_topologies.push(topology);
                    moves.push((first..meshes.len(), true));
                }
                _ => {
                    meshes.push(mesh);
                    moves.push((first..meshes.len(), false));
                }
            }
        }
        self.meshes = meshes;
        for model in &mut self.models {
            let (mut kept, mut split) = (Vec::new(), Vec::new());
            for mesh in &model.meshes {
                match mesh.map(|place| moves[place].clone()) {
                    Some((new, true)) => split.extend(new.map(Some)),
                    Some((new, false)) => kept.extend(new.map(Some)),
                    None => kept.push(None),
                }
            }
            split.sort_unstable();
            kept.append(&mut split);
            model.meshes = kept;
        }
        let whole = moves.iter().map(|(new, _)| Some(new.start));
        self.moved_meshes(whole.collect(), &old_vertices, &old_topologies);
        self.measure_bones();
        Ok(())
    }

    fn split(
        &mut self,
        mesh: &Mesh,
        vertices: usize,
        topology: usize,
        limit: usize,
        number: bool,
    ) -> Result<Vec<Mesh>, FileError> {
        self.check_morphs(mesh, self.vertices[vertices].rows.len())?;
        let pieces = pieces(
            mesh,
            &self.vertices[vertices],
            &self.topologies[topology],
            limit,
        )?;
        let mut new = Vec::new();
        for (i, piece) in pieces.iter().enumerate() {
            let mut next = 0..;
            let to: Vec<_> = piece
                .bones
                .iter()
                .map(|&used| if used { next.next() } else { None })
                .collect();
            let mut take = |vertices: usize| {
                let mut own = self.vertices[vertices].picked(&piece.vertices);
                own.change_bones(&to);
                self.vertices.push(own);
                self.vertices.len() - 1
            };
            let own_vertices = take(vertices);
            let morphs = mesh.morphs.iter().map(|morph| Morph {
                vertices: morph.vertices.map(&mut take),
                ..morph.clone()
            });
            let morphs = morphs.collect();
            let bones = mesh.bones.iter().zip(&piece.bones);
            let bones = bones
                .filter(|(_, used)| **used)
                .map(|(bone, _)| BoneBinding {
                    name: bone.name.clone(),
                    ..BoneBinding::default()
                });
            self.topologies.push(Topology {
                groups: vec![Group {
                    material: 0,
                    first: 0,
                    count: piece.corners.len() as i32,
                }],
                indices: to_indices(&piece.corners),
                wide: true,
                ..Topology::default()
            });
            new.push(Mesh {
                name: match number {
                    true => format!("{}_{i}", mesh.name),
                    false => mesh.name.clone(),
                },
                vertices: Some(own_vertices),
                topology: Some(self.topologies.len() - 1),
                morphs,
                materials: vec![piece.material],
                bones: bones.collect(),
                extra: mesh.extra.clone(),
            });
        }
        Ok(new)
    }

    /// Finds the boxes around what each bone moves, for the meshes of models.
    pub fn measure_bones(&mut self) {
        let mut done = vec![false; self.meshes.len()];
        for model in &self.models {
            let Some(skeleton) = model.skeleton.map(|i| &self.skeletons[i]) else {
                continue;
            };
            for &place in model.meshes.iter().flatten() {
                if std::mem::replace(&mut done[place], true) {
                    continue;
                }
                let mesh = &mut self.meshes[place];
                let Some(vertices) = mesh.vertices.map(|i| &self.vertices[i]) else {
                    continue;
                };
                let Some(positions) = vertices.rows.floats::<3>("Position") else {
                    continue;
                };
                let of_vertices = match mesh.is_rigid() {
                    true => vec![vec![0]; positions.len()],
                    false => vertices.bones(),
                };
                let mut boxes = vec![None; mesh.bones.len()];
                let find = |bone: &BoneBinding| skeleton.bone_named_like(&bone.name);
                let found: Vec<_> = mesh.bones.iter().map(find).collect();
                for (v, own) in positions.iter().zip(&of_vertices) {
                    for &bone in own {
                        let Some(Some(place)) = found.get(bone) else {
                            continue;
                        };
                        let m = &skeleton.bones[*place].inverse_world;
                        let v: [f32; 3] = std::array::from_fn(|i| {
                            v[0] * m[i] + v[1] * m[4 + i] + v[2] * m[8 + i] + m[12 + i]
                        });
                        let [least, most] = boxes[bone].get_or_insert([v; 2]);
                        for i in 0..3 {
                            least[i] = least[i].min(v[i]);
                            most[i] = most[i].max(v[i]);
                        }
                    }
                }
                for ((bone, found), own) in mesh.bones.iter_mut().zip(found).zip(boxes) {
                    if found.is_some() {
                        [bone.least, bone.most] = own.unwrap_or_default();
                    }
                }
            }
        }
    }

    /// Finds the tangents of meshes and their morphs from normals and texture coordinates, and returns the meshes
    /// that don't have these.
    pub fn make_tangents(&mut self) -> Result<Vec<usize>, FileError> {
        let mut without = Vec::new();
        for place in 0..self.meshes.len() {
            let mesh = &self.meshes[place];
            let (Some(vertices), Some(_)) = (mesh.vertices, mesh.topology) else {
                without.push(place);
                continue;
            };
            let has =
                |vertices: usize, name: &str| self.vertices[vertices].rows.column(name).is_some();
            let mut morphs = mesh.morphs.iter().filter_map(|morph| morph.vertices);
            if !["Position", "Normal", "TextureCoordinates0"]
                .iter()
                .all(|name| has(vertices, name))
                || !morphs.all(|morph| has(morph, "Normal"))
            {
                without.push(place);
                continue;
            }
            self.own_shape(place);
            self.tangents_of(place)?;
        }
        Ok(without)
    }

    /// Changes the columns of all meshes that aren't rigid, and of their morphs. Columns that weren't there are 0.
    pub fn set_vertex_format(&mut self, format: &[Member]) {
        let column = |member: &Member| {
            Column::new(
                member.name.as_deref().unwrap_or(""),
                member.kind,
                member.count(),
            )
        };
        let columns: Vec<Column> = format.iter().map(column).collect();
        for place in 0..self.meshes.len() {
            if self.meshes[place].is_rigid() {
                continue;
            }
            self.own_shape(place);
            let mesh = &self.meshes[place];
            let morphs = mesh.morphs.iter().map(|morph| morph.vertices);
            for vertices in [mesh.vertices].into_iter().chain(morphs).flatten() {
                let vertices = &mut self.vertices[vertices];
                vertices.rows = vertices.rows.converted(columns.clone());
                vertices.rows.fix_weights();
                vertices.names = columns.iter().map(|column| column.name.clone()).collect();
            }
        }
    }

    fn tangents_of(&mut self, place: usize) -> Result<(), FileError> {
        let mesh = &self.meshes[place];
        let (Some(vertices), Some(topology)) = (mesh.vertices, mesh.topology) else {
            return Ok(());
        };
        let rows = &self.vertices[vertices].rows;
        let count = rows.len();
        self.check_morphs(mesh, count)?;
        let old = &self.topologies[topology];
        let mut corners = corners(old, count)?;

        // Vertices that only differed in their tangents become one.
        let rows = rows.converted(without_tangents(&rows.columns));
        let mut same: BTreeMap<&[u8], Vec<usize>> = BTreeMap::new();
        for (v, row) in rows.data.chunks_exact(rows.step().max(1)).enumerate() {
            same.entry(row).or_default().push(v);
        }
        let mut to = vec![0; count];
        for (new, old) in same.values().enumerate() {
            old.iter().for_each(|&v| to[v] = new);
        }
        let kept: Vec<usize> = same.values().map(|old| old[0]).collect();
        corners
            .as_flattened_mut()
            .iter_mut()
            .for_each(|v| *v = to[*v]);

        let rows = rows.picked(&kept);
        let mut builder = builder(&rows, true)?;
        let own = whole_corners(&rows);
        for group in &old.groups {
            let material = usize::try_from(group.material);
            let Ok(material) = material else {
                return damaged("a group without a material");
            };
            for corners in &corners[range(group, corners.len())?] {
                builder.triangle(material, &corners.map(|v| own[v].clone()))?;
            }
        }
        builder.find_tangents(Some(EVEN), EVEN);
        let from: Vec<usize> = (0..builder.vertex_count())
            .map(|v| builder.point_of(v))
            .collect();
        let (new, new_topology) = builder.finish(0);
        let triangles = corners_of(&new_topology);

        for morph in &mesh.morphs {
            let Some(vertices) = morph.vertices else {
                continue;
            };
            let rows = &self.vertices[vertices].rows;
            let rows = rows
                .converted(without_tangents(&rows.columns))
                .picked(&kept);
            let rows = rows.picked(&from);
            let morphed = morph_tangents(&new.rows, rows, morph.deltas, &triangles)?;
            self.vertices[vertices] = morphed;
        }
        self.vertices[vertices] = new;
        self.topologies[topology] = new_topology;
        Ok(())
    }
}

fn corners_of(topology: &Topology) -> Vec<[usize; 3]> {
    let triangles = topology.indices.as_chunks::<3>().0.iter();
    triangles
        .map(|corners| corners.map(|v| v as usize))
        .collect()
}

fn is_any(column: &Column, names: &[&str]) -> bool {
    let mut names = names.iter();
    names.any(|name| column.name.eq_ignore_ascii_case(name))
}

fn without_tangents(columns: &[Column]) -> Vec<Column> {
    let kept = columns.iter().filter(|column| !is_any(column, &FRAME));
    kept.cloned().collect()
}

/// Has the points of `rows` and room for tangents after the normals.
fn builder(rows: &Rows, bones: bool) -> Result<MeshBuilder, FileError> {
    let mut columns = Vec::new();
    for column in &rows.columns {
        if !bones && is_any(column, &POINT[1..]) {
            continue;
        }
        columns.push(column.clone());
        if is_any(column, &["Normal"]) {
            columns.push(Column::new("Tangent", Kind::F32, 3));
            columns.push(Column::new("Binormal", Kind::F32, 3));
        }
    }
    let mut builder = MeshBuilder::new(columns, &Tolerances::default());
    let none = || vec![[0.0; WEIGHTS]; rows.len()];
    let weights = rows.floats::<WEIGHTS>("BoneWeights").unwrap_or_else(none);
    let bones = rows.integers::<WEIGHTS>("BoneIndices");
    let bones = bones.unwrap_or_else(|| vec![[0; WEIGHTS]; rows.len()]);
    let positions = rows.floats::<3>("Position").unwrap_or_default();
    for ((position, weights), bones) in positions.into_iter().zip(weights).zip(bones) {
        let own = bones
            .iter()
            .zip(weights)
            .take_while(|(_, weight)| *weight != 0.0);
        let own = own.map(|(&bone, weight)| (bone.max(0) as usize, weight));
        builder.point(position, &own.collect::<Vec<_>>())?;
    }
    Ok(builder)
}

/// Everything but the position, for each vertex.
fn whole_corners(rows: &Rows) -> Vec<Corner> {
    let normals = rows.floats::<3>("Normal").unwrap_or_default();
    let corners = normals
        .into_iter()
        .enumerate()
        .map(|(point, normal)| Corner {
            point,
            normal,
            ..Corner::default()
        });
    let mut corners: Vec<Corner> = corners.collect();
    for column in &rows.columns {
        if is_any(column, &POINT) || is_any(column, &["Normal"]) || is_any(column, &FRAME) {
            continue;
        }
        let values = rows.floats::<4>(&column.name).unwrap_or_default();
        for (corner, values) in corners.iter_mut().zip(values) {
            corner.others.push(values);
        }
    }
    corners
}

/// `rows` has a vertex for each of `base`, where the tangents are there already.
fn morph_tangents(
    base: &Rows,
    mut rows: Rows,
    deltas: bool,
    triangles: &[[usize; 3]],
) -> Result<Vertices, FileError> {
    let add = |rows: &mut Rows, sign: f32| {
        for column in rows.columns.clone() {
            let (name, own) = (&column.name, base.column(&column.name));
            if column.kind != Kind::F32 || own.is_none_or(|(own, _)| own.width != column.width) {
                continue;
            }
            let zip = base.floats::<4>(name).zip(rows.floats::<4>(name));
            let Some((base, mut own)) = zip else { continue };
            for (own, base) in own.iter_mut().zip(base) {
                *own = std::array::from_fn(|i| own[i] + sign * base[i]);
            }
            rows.set_floats(name, &own);
        }
    };
    if deltas {
        add(&mut rows, 1.0);
    }
    let mut builder = builder(&rows, false)?;
    let own = whole_corners(&rows);
    for corners in triangles {
        builder.triangle(0, &corners.map(|v| own[v].clone()))?;
    }
    builder.find_tangents(None, EVEN);
    let (mut new, _) = builder.finish(0);
    if new.rows.len() != base.len() {
        return damaged("a morph whose vertices don't fit its mesh");
    }
    if deltas {
        add(&mut new.rows, -1.0);
    }
    Ok(new)
}
