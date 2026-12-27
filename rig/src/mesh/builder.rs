//! Makes meshes from points and the polygons between them.

use std::collections::HashMap;

use super::{Group, Topology, Vertices, fix_sum, whole_weight};
use crate::error::{FileError, damaged};
use crate::rows::{Column, Rows};

/// How far apart numbers can be for two corners in the same place to become the same vertex.
#[derive(Clone, Debug, PartialEq)]
pub struct Tolerances {
    pub normal: f32,
    pub tangent: f32,
    pub binormal: f32,
    pub cross: f32,
    /// For all other columns.
    pub other: f32,
    /// The same for single columns, by their names.
    pub columns: HashMap<String, f32>,
}

impl Default for Tolerances {
    fn default() -> Self {
        Self {
            normal: 0.001,
            tangent: 0.001,
            binormal: 0.001,
            cross: 0.001,
            other: 0.001,
            columns: HashMap::new(),
        }
    }
}

/// A corner of a triangle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Corner {
    pub point: usize,
    pub normal: [f32; 3],
    pub tangent: [f32; 3],
    pub binormal: [f32; 3],
    pub cross: [f32; 3],
    /// Texture coordinates, colors and whatever else there is, in the order of the columns.
    pub others: Vec<[f32; 4]>,
}

/// Something that corners in the same place can differ in.
struct Part {
    column: Column,
    /// How far into a vertex this is.
    at: usize,
    tolerance: f32,
    source: Source,
}

#[derive(Clone, Copy)]
enum Source {
    Normal,
    Tangent,
    Binormal,
    Cross,
    Other(usize),
}

pub struct MeshBuilder {
    pub(super) rows: Rows,
    parts: Vec<Part>,
    points: usize,
    /// Corners stay apart even if they are the same.
    pub keep_apart: bool,
    /// Materials without triangles get a group too.
    pub keep_empty: bool,
    /// For each vertex the next one in the same place. `None` until it is used.
    pub(super) twins: Vec<Option<usize>>,
    /// For each vertex the last triangle that needed it.
    pub(super) used_by: Vec<Option<usize>>,
    pub(super) corners: Vec<[usize; 3]>,
    materials: Vec<usize>,
    polygon_starts: Vec<i32>,
    polygons: Vec<i32>,
}

impl MeshBuilder {
    /// The first columns of a name count.
    pub fn new(columns: Vec<Column>, tolerances: &Tolerances) -> Self {
        let mut parts = Vec::new();
        let (mut at, mut others) = (0, 0);
        for column in &columns {
            let name = column.name.to_ascii_lowercase();
            let found = match name.as_str() {
                "position" | "boneweights" | "boneindices" => None,
                "normal" => Some((Source::Normal, tolerances.normal)),
                "tangent" => Some((Source::Tangent, tolerances.tangent)),
                "binormal" => Some((Source::Binormal, tolerances.binormal)),
                "tangentbinormalcross" => Some((Source::Cross, tolerances.cross)),
                _ => {
                    let own = tolerances.columns.get(&column.name).copied();
                    others += 1;
                    Some((Source::Other(others - 1), own.unwrap_or(tolerances.other)))
                }
            };
            if let Some((source, tolerance)) = found {
                parts.push(Part {
                    column: column.clone(),
                    at,
                    tolerance,
                    source,
                });
            }
            at += column.size();
        }
        Self {
            rows: Rows::new(columns, 0),
            parts,
            points: 0,
            keep_apart: false,
            keep_empty: false,
            twins: Vec::new(),
            used_by: Vec::new(),
            corners: Vec::new(),
            materials: Vec::new(),
            polygon_starts: Vec::new(),
            polygons: Vec::new(),
        }
    }

    /// Adds a point with the bones that move it, and returns its number. All points come before the first triangle.
    /// If there are more bones than a vertex has room for, those with the most weight stay.
    pub fn point(
        &mut self,
        position: [f32; 3],
        bones: &[(usize, f32)],
    ) -> Result<usize, FileError> {
        if !self.corners.is_empty() {
            return damaged("a point after the first triangle");
        }
        let start = self.rows.data.len();
        let step = self.rows.step();
        self.rows.data.resize(start + step, 0);
        let row = &mut self.rows.data[start..];
        let columns = &self.rows.columns;
        let find = |name: &str| {
            let at = columns
                .iter()
                .position(|c| c.name.eq_ignore_ascii_case(name))?;
            Some((
                &columns[at],
                columns[..at].iter().map(Column::size).sum::<usize>(),
            ))
        };
        if let Some((column, at)) = find("Position") {
            column.store(&position, &mut row[at..][..column.size()]);
        }
        let (weights, indices) = (find("BoneWeights"), find("BoneIndices"));
        let width = weights.or(indices).map_or(0, |(column, _)| column.width);
        if width > 0 {
            let most = heaviest(bones, width);
            if let Some((column, at)) = weights {
                let bytes = &mut row[at..][..column.size()];
                let numbers: Vec<f32> = most.iter().map(|bone| bone.1).collect();
                column.store(&numbers, bytes);
                if let Some(whole) = whole_weight(column.kind) {
                    fix_sum(bytes, column.kind, whole);
                }
            }
            if let Some((column, at)) = indices {
                let numbers: Vec<i32> = most.iter().map(|bone| bone.0 as i32).collect();
                column.store_integers(&numbers, &mut row[at..][..column.size()]);
            }
        }
        self.twins.push(None);
        self.used_by.push(None);
        self.points += 1;
        Ok(self.points - 1)
    }

    /// Adds a triangle and returns its vertices.
    pub fn triangle(
        &mut self,
        material: usize,
        corners: &[Corner; 3],
    ) -> Result<[usize; 3], FileError> {
        if corners.iter().any(|corner| corner.point >= self.points) {
            return damaged("a corner without a point");
        }
        let vertices = std::array::from_fn(|i| self.vertex(&corners[i]));
        self.corners.push(vertices);
        self.materials.push(material);
        Ok(vertices)
    }

    /// Adds a polygon with more than three corners as triangles around the first one.
    pub fn polygon(&mut self, material: usize, corners: &[Corner]) -> Result<(), FileError> {
        let mut around = Vec::new();
        for i in 2..corners.len() {
            let three = [0, i - 1, i].map(|i| corners[i].clone());
            let vertices = self.triangle(material, &three)?;
            if around.is_empty() {
                around.extend(&vertices[..2]);
            }
            around.push(vertices[2]);
        }
        self.outline(&around);
        Ok(())
    }

    /// Remembers which vertices are around a polygon, for programs that need more than its triangles.
    pub fn outline(&mut self, vertices: &[usize]) {
        self.polygon_starts.push(self.polygons.len() as i32);
        self.polygons.extend(vertices.iter().map(|&v| v as i32));
    }

    fn vertex(&mut self, corner: &Corner) -> usize {
        let triangle = self.corners.len();
        let values: Vec<_> = self
            .parts
            .iter()
            .map(|part| {
                let long = |v: [f32; 3]| [v[0], v[1], v[2], 0.0];
                let values = match part.source {
                    Source::Normal => long(corner.normal),
                    Source::Tangent => long(corner.tangent),
                    Source::Binormal => long(corner.binormal),
                    Source::Cross => long(corner.cross),
                    Source::Other(i) => corner.others.get(i).copied().unwrap_or_default(),
                };
                // Only what is left after storing it can be the same.
                let mut bytes = vec![0; part.column.size()];
                part.column.store(&values, &mut bytes);
                let mut kept = [0.0; 4];
                part.column.load(&bytes, &mut kept);
                part.column.store(&kept, &mut bytes);
                (bytes, kept)
            })
            .collect();

        let point = corner.point;
        let mut vertex = point;
        if let Some(next) = self.twins[point] {
            let mut last = point;
            if !self.keep_apart {
                loop {
                    if self.is_same(last, &values) {
                        return last;
                    }
                    match self.twins[last] {
                        Some(next) if next != point => last = next,
                        _ => break,
                    }
                }
            }
            vertex = self.copy(point);
            self.twins[vertex] = if self.keep_apart {
                Some(next)
            } else {
                Some(point)
            };
            self.twins[last] = Some(vertex);
        } else {
            self.twins[point] = Some(point);
        }
        let start = vertex * self.rows.step();
        for (part, (bytes, _)) in self.parts.iter().zip(values) {
            self.rows.data[start + part.at..][..bytes.len()].copy_from_slice(&bytes);
        }
        self.used_by[vertex] = Some(triangle);
        vertex
    }

    /// A new vertex like another one, which isn't in a circle yet.
    pub(super) fn copy(&mut self, vertex: usize) -> usize {
        let step = self.rows.step();
        self.rows
            .data
            .extend_from_within(vertex * step..(vertex + 1) * step);
        self.twins.push(None);
        self.used_by.push(None);
        self.twins.len() - 1
    }

    fn is_same(&self, vertex: usize, values: &[(Vec<u8>, [f32; 4])]) -> bool {
        let row = &self.rows.data[vertex * self.rows.step()..];
        self.parts.iter().zip(values).all(|(part, (_, values))| {
            let mut own = [0.0; 4];
            part.column
                .load(&row[part.at..][..part.column.size()], &mut own);
            let squares = own.iter().zip(values).map(|(a, b)| (a - b) * (a - b));
            squares.fold(0.0, |sum, square| sum + square) <= part.tolerance * part.tolerance
        })
    }

    /// Triangles come in the order of their materials. The numbers of materials go up to the largest one used, or to
    /// `materials` if that is more.
    pub fn finish(mut self, materials: usize) -> (Vertices, Topology) {
        let materials = self
            .materials
            .iter()
            .map(|m| m + 1)
            .max()
            .unwrap_or(0)
            .max(materials);
        let mut lists = vec![Vec::new(); materials];
        // The original goes through them from last to first.
        for (triangle, &material) in self.materials.iter().enumerate().rev() {
            lists[material].push(triangle);
        }
        let mut groups = Vec::new();
        let mut order = Vec::with_capacity(self.corners.len());
        for (material, list) in lists.iter().enumerate() {
            if self.keep_empty || !list.is_empty() {
                groups.push(Group {
                    material: material as i32,
                    first: order.len() as i32,
                    count: list.len() as i32,
                });
                order.extend(list);
            }
        }
        let corners: Vec<_> = order.iter().map(|&i: &usize| self.corners[i]).collect();
        let mut moved = vec![0; order.len()];
        for (new, &old) in order.iter().enumerate() {
            moved[old] = new as i32;
        }
        let neighbors = self.neighbors(&corners);
        let number = |v: &Option<usize>| v.map_or(-1, |v| v as i32);
        let names = vec![String::new(); self.rows.columns.len()];
        let topology = Topology {
            groups,
            indices: corners.as_flattened().iter().map(|&v| v as i32).collect(),
            twins: self.twins.iter().map(number).collect(),
            triangles: self
                .used_by
                .iter()
                .map(|t| t.map_or(-1, |t| moved[t]))
                .collect(),
            neighbors,
            wide: true,
            polygon_starts: std::mem::take(&mut self.polygon_starts),
            polygons: std::mem::take(&mut self.polygons),
            ..Default::default()
        };
        let vertices = Vertices {
            rows: self.rows,
            names,
            annotations: Vec::new(),
        };
        (vertices, topology)
    }

    pub fn vertex_count(&self) -> usize {
        self.twins.len()
    }

    /// The point that a vertex was made for.
    pub fn point_of(&self, mut vertex: usize) -> usize {
        while vertex >= self.points {
            match self.twins[vertex] {
                Some(next) => vertex = next,
                None => break,
            }
        }
        vertex
    }

    /// If more than two triangles share a side, each leads to the next one.
    fn neighbors(&self, corners: &[[usize; 3]]) -> Vec<i32> {
        let mut points: Vec<usize> = (0..self.points).collect();
        for vertex in self.points..self.twins.len() {
            points.push(self.point_of(vertex));
        }
        let mut edges: HashMap<[usize; 2], Vec<i32>> = HashMap::new();
        let mut sides = Vec::with_capacity(corners.len() * 3);
        for (triangle, corners) in corners.iter().enumerate() {
            for side in 0..3 {
                let mut edge = [corners[side], corners[(side + 1) % 3]].map(|v| points[v]);
                edge.sort_unstable();
                let list = edges.entry(edge).or_default();
                sides.push((edge, list.len()));
                list.push((triangle * 4 + side) as i32);
            }
        }
        let next = |(edge, place): &([usize; 2], usize)| {
            let list = &edges[edge];
            list[(place + 1) % list.len()]
        };
        sides.iter().map(next).collect()
    }
}

/// The bones with the most weight, which add up to 1.
fn heaviest(bones: &[(usize, f32)], width: usize) -> Vec<(usize, f32)> {
    let mut all: Vec<(usize, f32)> = Vec::new();
    for &(bone, weight) in bones {
        match all.iter_mut().find(|(own, _)| *own == bone) {
            Some((_, sum)) => *sum += weight,
            None => all.push((bone, weight)),
        }
    }
    all.retain(|(_, weight)| *weight > 0.0);
    all.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    all.truncate(width);
    let sum = all.iter().fold(0.0, |sum, (_, weight)| sum + weight);
    all.iter_mut().for_each(|(_, weight)| *weight *= 1.0 / sum);
    if all.is_empty() {
        all.push((0, 1.0));
    }
    let first = all[0].0;
    all.resize(width, (first, 0.0));
    all
}
