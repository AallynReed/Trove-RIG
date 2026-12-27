//! Taking things out of a scene, and putting those of others into it.

use std::collections::{HashMap, HashSet};

use super::Scene;
use crate::animation::TrackGroup;
use crate::extra::Extra;

/// What a file lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Tool,
    Exporter,
    Source,
    Textures,
    Materials,
    Skeletons,
    Vertices,
    Topologies,
    Meshes,
    Models,
    TrackGroups,
    Animations,
    Extra,
}

impl Part {
    /// With the names they have in files.
    pub const ALL: [(&str, Self); 13] = [
        ("ArtToolInfo", Self::Tool),
        ("ExporterInfo", Self::Exporter),
        ("FromFileName", Self::Source),
        ("Textures", Self::Textures),
        ("Materials", Self::Materials),
        ("Skeletons", Self::Skeletons),
        ("VertexDatas", Self::Vertices),
        ("TriTopologies", Self::Topologies),
        ("Meshes", Self::Meshes),
        ("Models", Self::Models),
        ("TrackGroups", Self::TrackGroups),
        ("Animations", Self::Animations),
        ("ExtendedData", Self::Extra),
    ];

    pub fn named(name: &str) -> Option<Self> {
        let mut all = Self::ALL.iter();
        let found = all.find(|(known, _)| known.eq_ignore_ascii_case(name))?;
        Some(found.1)
    }

    /// Whether there can be more than one of it.
    pub fn is_list(self) -> bool {
        !matches!(
            self,
            Self::Tool | Self::Exporter | Self::Source | Self::Extra
        )
    }
}

/// What others can refer to.
const LINKED: [Part; 7] = [
    Part::Textures,
    Part::Materials,
    Part::Skeletons,
    Part::Vertices,
    Part::Topologies,
    Part::Meshes,
    Part::Models,
];

/// Where the things of a list are going to be, if they stay. Lists that aren't in here stay as they are.
type Moves = HashMap<Part, Vec<Option<usize>>>;

/// Things that are wanted, each once.
#[derive(Default)]
struct Picked {
    known: HashSet<(Part, usize)>,
    /// What these refer to isn't in here yet.
    left: Vec<(Part, usize)>,
}

impl Picked {
    fn add(&mut self, part: Part, places: impl IntoIterator<Item = Option<usize>>) {
        for place in places.into_iter().flatten() {
            if self.known.insert((part, place)) {
                self.left.push((part, place));
            }
        }
    }

    fn add_links(&mut self, extra: &Option<Extra>) {
        for link in extra.iter().flat_map(|extra| &extra.links) {
            self.add(link.part, [Some(link.place)]);
        }
    }

    /// Adds everything that the picked things refer to.
    fn follow(&mut self, scene: &Scene) {
        while let Some((part, place)) = self.left.pop() {
            match part {
                Part::Textures => self.add_links(&scene.textures[place].extra),
                Part::Materials => {
                    let material = &scene.materials[place];
                    self.add(Part::Materials, material.maps.iter().map(|map| map.1));
                    self.add(Part::Textures, [material.texture]);
                    self.add_links(&material.extra);
                }
                Part::Skeletons => {
                    let skeleton = &scene.skeletons[place];
                    self.add_links(&skeleton.extra);
                    skeleton.bones.iter().for_each(|b| self.add_links(&b.extra));
                }
                Part::Meshes => {
                    let mesh = &scene.meshes[place];
                    self.add(Part::Vertices, [mesh.vertices]);
                    self.add(Part::Vertices, mesh.morphs.iter().map(|m| m.vertices));
                    self.add(Part::Topologies, [mesh.topology]);
                    self.add(Part::Materials, mesh.materials.iter().copied());
                    self.add_links(&mesh.extra);
                }
                Part::Models => {
                    let model = &scene.models[place];
                    self.add(Part::Skeletons, [model.skeleton]);
                    self.add(Part::Meshes, model.meshes.iter().copied());
                    self.add_links(&model.extra);
                }
                _ => {}
            }
        }
    }
}

/// Drops all but the picked ones, and says where those are now.
fn keep<T>(list: &mut Vec<T>, part: Part, picked: &Picked) -> Vec<Option<usize>> {
    let mut next = 0;
    let moves = (0..list.len()).map(|place| {
        let kept = picked.known.contains(&(part, place));
        next += usize::from(kept);
        kept.then(|| next - 1)
    });
    let moves: Vec<_> = moves.collect();
    let mut kept = moves.iter();
    list.retain(|_| kept.next().is_some_and(Option::is_some));
    moves
}

impl Scene {
    fn count(&self, part: Part) -> usize {
        match part {
            Part::Textures => self.textures.len(),
            Part::Materials => self.materials.len(),
            Part::Skeletons => self.skeletons.len(),
            Part::Vertices => self.vertices.len(),
            Part::Topologies => self.topologies.len(),
            Part::Meshes => self.meshes.len(),
            Part::Models => self.models.len(),
            _ => 0,
        }
    }

    /// Changes what everything refers to.
    fn relink(&mut self, moves: &Moves) {
        let to = |part: Part, place: usize| match moves.get(&part) {
            Some(places) => places[place],
            None => Some(place),
        };
        let change = |part: Part, place: &mut Option<usize>| {
            *place = place.and_then(|place| to(part, place));
        };
        let links = |extra: &mut Option<Extra>| {
            let Some(extra) = extra else { return };
            extra
                .links
                .retain_mut(|link| match to(link.part, link.place) {
                    Some(place) => {
                        link.place = place;
                        true
                    }
                    None => false,
                });
        };
        for texture in &mut self.textures {
            links(&mut texture.extra);
        }
        for material in &mut self.materials {
            change(Part::Textures, &mut material.texture);
            let maps = material.maps.iter_mut();
            maps.for_each(|map| change(Part::Materials, &mut map.1));
            links(&mut material.extra);
        }
        for skeleton in &mut self.skeletons {
            links(&mut skeleton.extra);
            let bones = skeleton.bones.iter_mut();
            bones.for_each(|bone| links(&mut bone.extra));
        }
        for mesh in &mut self.meshes {
            change(Part::Vertices, &mut mesh.vertices);
            change(Part::Topologies, &mut mesh.topology);
            let morphs = mesh.morphs.iter_mut();
            morphs.for_each(|morph| change(Part::Vertices, &mut morph.vertices));
            let own = mesh.materials.iter_mut();
            own.for_each(|material| change(Part::Materials, material));
            links(&mut mesh.extra);
        }
        for model in &mut self.models {
            change(Part::Skeletons, &mut model.skeleton);
            let own = model.meshes.iter_mut();
            own.for_each(|mesh| change(Part::Meshes, mesh));
            links(&mut model.extra);
        }
        for animation in &mut self.animations {
            links(&mut animation.extra);
            let groups = animation.groups.iter_mut();
            groups.for_each(|group| links(&mut group.extra));
        }
        let groups = self.track_groups.iter_mut();
        groups.for_each(|group| links(&mut group.extra));
        links(&mut self.extra);
        if let Some(tool) = &mut self.tool {
            links(&mut tool.extra);
        }
        if let Some(exporter) = &mut self.exporter {
            links(&mut exporter.extra);
        }
    }

    fn keep(&mut self, picked: &Picked) {
        let moves = Moves::from([
            (
                Part::Textures,
                keep(&mut self.textures, Part::Textures, picked),
            ),
            (
                Part::Materials,
                keep(&mut self.materials, Part::Materials, picked),
            ),
            (
                Part::Skeletons,
                keep(&mut self.skeletons, Part::Skeletons, picked),
            ),
            (
                Part::Vertices,
                keep(&mut self.vertices, Part::Vertices, picked),
            ),
            (
                Part::Topologies,
                keep(&mut self.topologies, Part::Topologies, picked),
            ),
            (Part::Meshes, keep(&mut self.meshes, Part::Meshes, picked)),
            (Part::Models, keep(&mut self.models, Part::Models, picked)),
        ]);
        self.relink(&moves);
    }

    /// Finds meshes in their new places, and drops these vertices and triangles if no mesh uses them any more.
    pub(super) fn moved_meshes(
        &mut self,
        to: Vec<Option<usize>>,
        vertices: &[usize],
        topologies: &[usize],
    ) {
        // Models know the new places already.
        let own: Vec<_> = self
            .models
            .iter_mut()
            .map(|m| std::mem::take(&mut m.meshes))
            .collect();
        self.relink(&Moves::from([(Part::Meshes, to)]));
        for (model, meshes) in self.models.iter_mut().zip(own) {
            model.meshes = meshes;
        }
        let mut picked = Picked::default();
        picked.add(Part::Meshes, (0..self.meshes.len()).map(Some));
        picked.follow(self);
        for part in LINKED {
            let dropped = |place: &usize| match part {
                Part::Vertices => vertices.contains(place),
                Part::Topologies => topologies.contains(place),
                _ => false,
            };
            let kept = (0..self.count(part)).filter(|place| !dropped(place));
            picked.known.extend(kept.map(|place| (part, place)));
        }
        self.keep(&picked);
    }

    /// What refers to it loses that.
    pub fn remove(&mut self, part: Part) {
        let gone = Moves::from([(part, vec![None; self.count(part)])]);
        match part {
            Part::Tool => self.tool = None,
            Part::Exporter => self.exporter = None,
            Part::Source => self.source.clear(),
            Part::Extra => self.extra = None,
            Part::Textures => self.textures.clear(),
            Part::Materials => self.materials.clear(),
            Part::Skeletons => self.skeletons.clear(),
            Part::Vertices => self.vertices.clear(),
            Part::Topologies => self.topologies.clear(),
            Part::Meshes => self.meshes.clear(),
            Part::Models => self.models.clear(),
            Part::TrackGroups => {
                let animations = self.animations.iter_mut();
                animations.for_each(|animation| animation.groups.clear());
                self.track_groups.clear();
            }
            Part::Animations => {
                let groups = self.animations.drain(..).flat_map(|a| a.groups);
                let groups: Vec<TrackGroup> = groups.collect();
                self.track_groups.splice(..0, groups);
            }
        }
        if LINKED.contains(&part) {
            self.relink(&gone);
        }
    }

    /// Adds everything of this kind that the other one has, and whatever that refers to.
    pub fn add_from(&mut self, other: &Self, parts: &[Part]) {
        let mut own = Self {
            tool: None,
            exporter: None,
            extra: None,
            ..other.clone()
        };
        let mut picked = Picked::default();
        for part in LINKED.into_iter().filter(|part| parts.contains(part)) {
            picked.add(part, (0..own.count(part)).map(Some));
        }
        if !parts.contains(&Part::Animations) {
            own.remove(Part::Animations);
        }
        if !parts.contains(&Part::TrackGroups) {
            own.track_groups.clear();
        }
        for animation in &own.animations {
            picked.add_links(&animation.extra);
        }
        let groups = own.animations.iter().flat_map(|a| &a.groups);
        for group in groups.chain(&own.track_groups) {
            picked.add_links(&group.extra);
        }
        picked.follow(&own);
        own.keep(&picked);
        let after = LINKED.map(|part| {
            let first = self.count(part);
            (
                part,
                (0..own.count(part)).map(|i| Some(first + i)).collect(),
            )
        });
        own.relink(&Moves::from(after));
        self.textures.append(&mut own.textures);
        self.materials.append(&mut own.materials);
        self.skeletons.append(&mut own.skeletons);
        self.vertices.append(&mut own.vertices);
        self.topologies.append(&mut own.topologies);
        self.meshes.append(&mut own.meshes);
        self.models.append(&mut own.models);
        self.animations.append(&mut own.animations);
        self.track_groups.append(&mut own.track_groups);
    }

    /// Leaves only the materials that a mesh uses, and the textures of those.
    pub fn clean_materials(&mut self) {
        let mut picked = Picked::default();
        picked.add(Part::Meshes, (0..self.meshes.len()).map(Some));
        picked.follow(self);
        let all = LINKED.into_iter();
        for part in all.filter(|part| !matches!(part, Part::Materials | Part::Textures)) {
            let all = (0..self.count(part)).map(|place| (part, place));
            picked.known.extend(all);
        }
        self.keep(&picked);
    }

    /// Gives each mesh to the model that has all its bones. Meshes that fit several models or none are given to none,
    /// and those that fit several are returned.
    pub fn bind_meshes(&mut self) -> Vec<usize> {
        let mut unclear = Vec::new();
        let mut bound = vec![Vec::new(); self.models.len()];
        for (place, mesh) in self.meshes.iter().enumerate() {
            let fits = |model: &usize| {
                let skeleton = self.models[*model].skeleton;
                let has = |name: &str| {
                    skeleton.is_some_and(|i| self.skeletons[i].bone_named_like(name).is_some())
                };
                !mesh.bones.is_empty() && mesh.bones.iter().all(|bone| has(&bone.name))
            };
            let mut models = (0..self.models.len()).filter(fits);
            match (models.next(), models.next()) {
                (Some(model), None) => bound[model].push(Some(place)),
                (Some(_), Some(_)) => unclear.push(place),
                _ => {}
            }
        }
        for (model, meshes) in self.models.iter_mut().zip(bound) {
            model.meshes = meshes;
        }
        unclear
    }
}
