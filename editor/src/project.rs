//! What is open, how it changes, and the way back.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use trove_rig::animation::{SORTED, Track, TrackGroup};
use trove_rig::axes::Axes;
use trove_rig::compression::Compression;
use trove_rig::convert::convert;
use trove_rig::mesh::Mesh;
use trove_rig::scene::{Model, Tool};
use trove_rig::skeleton::{Bone, NO_LOD, chain_up};
use trove_rig::{
    Animation, File, Layout, Limits, Moment, Platform, Scene, Skeleton, Transform, Tree, Types,
    matrix, quaternion,
};

use crate::keys::{self, Channel, Keys};

/// How many steps back there are.
const STEPS: usize = 200;

/// A file. The parts are shared with the steps back, so those cost next to nothing.
#[derive(Clone, Debug)]
pub struct Document {
    pub path: Option<PathBuf>,
    pub name: String,
    /// Without skeletons and animations.
    rest: Arc<Scene>,
    pub skeletons: Vec<Arc<Skeleton>>,
    pub animations: Vec<Arc<Animation>>,
    platform: Platform,
    packing: Vec<Compression>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clip {
    pub document: usize,
    pub animation: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rig {
    pub document: usize,
    pub skeleton: usize,
}

#[derive(Default)]
pub struct Project {
    pub documents: Vec<Document>,
    saved: Vec<Document>,
    back: Vec<Vec<Document>>,
    forth: Vec<Vec<Document>>,
    /// Changes that belong together, such as those of one drag, have the same number.
    together: Option<u64>,
    /// Goes up with every change.
    pub version: u64,
}

type Outcome<T = ()> = Result<T, String>;

impl Document {
    /// A rig with a single bone.
    pub fn new() -> Self {
        let root = Bone {
            name: "root".to_string(),
            parent: None,
            local: Transform::IDENTITY,
            inverse_world: matrix::IDENTITY4,
            lod_error: 0.0,
            extra: None,
        };
        let skeleton = Skeleton {
            name: "rig".to_string(),
            bones: vec![root],
            ..Skeleton::default()
        };
        let scene = Scene {
            tool: Some(Tool {
                name: "Trove-RIG".to_string(),
                version: [0, 1],
                pointer_size: 64,
                axes: Axes {
                    units_per_meter: 1.0,
                    origin: [0.0; 3],
                    right: [1.0, 0.0, 0.0],
                    up: [0.0, 1.0, 0.0],
                    back: [0.0, 0.0, 1.0],
                },
                extra: None,
            }),
            models: vec![Model {
                name: "rig".to_string(),
                skeleton: Some(0),
                ..Model::default()
            }],
            skeletons: vec![skeleton],
            ..Scene::default()
        };
        let platform = Platform {
            pointer_size: 8,
            big_endian: false,
        };
        Self::with(scene, None, "Untitled", platform, Vec::new())
    }

    fn with(
        mut scene: Scene,
        path: Option<PathBuf>,
        name: &str,
        platform: Platform,
        packing: Vec<Compression>,
    ) -> Self {
        let skeletons = std::mem::take(&mut scene.skeletons);
        let animations = std::mem::take(&mut scene.animations);
        Self {
            path,
            name: name.to_string(),
            rest: Arc::new(scene),
            skeletons: skeletons.into_iter().map(Arc::new).collect(),
            animations: animations.into_iter().map(Arc::new).collect(),
            platform,
            packing,
        }
    }

    pub fn open(path: &Path) -> Outcome<Self> {
        let data = fs::read(path).map_err(|error| error.to_string())?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        Self::from_bytes(&data, Some(path.to_path_buf()), &name)
    }

    pub fn from_bytes(data: &[u8], path: Option<PathBuf>, name: &str) -> Outcome<Self> {
        let text = |error: trove_rig::FileError| error.to_string();
        let file = File::read(data, Limits::default()).map_err(text)?;
        let types = Types::standard();
        let info = types.named("FileInfo").ok_or("no type for files")?;
        let known = convert(&Tree::new(&file), &types, info).map_err(text)?;
        let tree = Tree::new(&known);
        let scene = Scene::read(&tree.root().map_err(text)?).map_err(text)?;
        if scene.skeletons.is_empty() && scene.animations.is_empty() {
            return Err("There is no skeleton and no animation in it".to_string());
        }
        let packing = file.sections.iter().map(|section| section.compression);
        let packing = packing.collect();
        Ok(Self::with(scene, path, name, file.platform, packing))
    }

    pub fn to_bytes(&self) -> Outcome<Vec<u8>> {
        let mut scene = (*self.rest).clone();
        scene.skeletons = self.skeletons.iter().map(|own| (**own).clone()).collect();
        scene.animations = self.animations.iter().map(|own| (**own).clone()).collect();
        let text = |error: trove_rig::FileError| error.to_string();
        let built = scene.build().map_err(text)?;
        let mut layout = Layout::of(&built);
        layout.keep = false;
        layout.platform = self.platform;
        for (section, packing) in layout.sections.iter_mut().zip(&self.packing) {
            section.0 = *packing;
        }
        layout
            .apply(&built)
            .and_then(|file| file.write())
            .map_err(text)
    }

    pub fn models(&self) -> &[Model] {
        &self.rest.models
    }

    /// Files that only have animations often bring the skeleton along that they were made with.
    pub fn is_rig(&self) -> bool {
        let shows = self
            .rest
            .models
            .iter()
            .any(|model| !model.meshes.is_empty());
        !self.skeletons.is_empty() && (shows || self.animations.is_empty())
    }

    pub fn scene(&self) -> &Arc<Scene> {
        &self.rest
    }

    pub fn axes(&self) -> Option<&Axes> {
        self.rest.tool.as_ref().map(|tool| &tool.axes)
    }

    pub fn model_of(&self, skeleton: usize) -> Option<&Model> {
        let models = self.rest.models.iter();
        let mut own = models.filter(|model| model.skeleton == Some(skeleton));
        let first = own.next()?;
        Some(
            own.find(|model| model.meshes.len() > first.meshes.len())
                .unwrap_or(first),
        )
    }

    pub fn meshes_of(&self, skeleton: usize) -> impl Iterator<Item = (usize, &Mesh)> {
        let model = self.model_of(skeleton);
        let places = model.into_iter().flat_map(|model| &model.meshes).flatten();
        places.filter_map(|&place| Some((place, self.rest.meshes.get(place)?)))
    }

    fn same(&self, other: &Self) -> bool {
        let same = |a: &[Arc<Skeleton>], b: &[Arc<Skeleton>]| {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b))
        };
        let clips = self.animations.iter().zip(&other.animations);
        Arc::ptr_eq(&self.rest, &other.rest)
            && same(&self.skeletons, &other.skeletons)
            && self.animations.len() == other.animations.len()
            && clips.into_iter().all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Project {
    pub fn with(document: Document) -> Self {
        Self {
            saved: vec![document.clone()],
            documents: vec![document],
            ..Self::default()
        }
    }

    /// Adds a file. There is no step back over this.
    pub fn add(&mut self, document: Document) {
        for step in self.back.iter_mut().chain(&mut self.forth) {
            step.push(document.clone());
        }
        self.saved.push(document.clone());
        self.documents.push(document);
        self.version += 1;
    }

    pub fn close(&mut self, index: usize) {
        for step in self.back.iter_mut().chain(&mut self.forth) {
            step.remove(index);
        }
        self.saved.remove(index);
        self.documents.remove(index);
        self.version += 1;
    }

    pub fn is_changed(&self, index: usize) -> bool {
        !self.documents[index].same(&self.saved[index])
    }

    pub fn has_changes(&self) -> bool {
        (0..self.documents.len()).any(|index| self.is_changed(index))
    }

    pub fn save(&mut self, index: usize, path: &Path) -> Outcome {
        let data = self.documents[index].to_bytes()?;
        let mut beside = path.as_os_str().to_owned();
        beside.push(".part");
        let beside = PathBuf::from(beside);
        fs::write(&beside, data)
            .and_then(|()| fs::rename(&beside, path))
            .map_err(|error| error.to_string())?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let steps = self.back.iter_mut().chain(&mut self.forth);
        for documents in steps.chain([&mut self.documents]) {
            documents[index].path = Some(path.to_path_buf());
            documents[index].name = name.to_string();
        }
        self.saved[index] = self.documents[index].clone();
        self.together = None;
        Ok(())
    }

    /// Goes back to how things were before the changes with this number, to do them another way.
    pub fn restart(&mut self, together: u64) {
        if self.together == Some(together)
            && let Some(before) = self.back.last()
        {
            self.documents = before.clone();
        }
    }

    /// Comes before a change. Those with the same number are undone as one.
    fn step(&mut self, together: Option<u64>) {
        if together.is_none() || together != self.together {
            self.back.push(self.documents.clone());
            if self.back.len() > STEPS {
                self.back.remove(0);
            }
            self.forth.clear();
        }
        self.together = together;
        self.version += 1;
    }

    pub fn can_undo(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.forth.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(before) = self.back.pop() else {
            return false;
        };
        self.forth
            .push(std::mem::replace(&mut self.documents, before));
        self.together = None;
        self.version += 1;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(after) = self.forth.pop() else {
            return false;
        };
        self.back
            .push(std::mem::replace(&mut self.documents, after));
        self.together = None;
        self.version += 1;
        true
    }

    pub fn rigs(&self) -> Vec<Rig> {
        let documents = self.documents.iter().enumerate();
        let all = documents.flat_map(|(document, own)| {
            (0..own.skeletons.len()).map(move |skeleton| Rig { document, skeleton })
        });
        all.collect()
    }

    pub fn clips(&self) -> Vec<Clip> {
        let documents = self.documents.iter().enumerate();
        let all = documents.flat_map(|(document, own)| {
            (0..own.animations.len()).map(move |animation| Clip {
                document,
                animation,
            })
        });
        all.collect()
    }

    pub fn skeleton(&self, rig: Rig) -> Option<&Arc<Skeleton>> {
        self.documents
            .get(rig.document)?
            .skeletons
            .get(rig.skeleton)
    }

    pub fn animation(&self, clip: Clip) -> Option<&Arc<Animation>> {
        self.documents
            .get(clip.document)?
            .animations
            .get(clip.animation)
    }

    pub fn model(&self, rig: Rig) -> Option<&Model> {
        self.documents.get(rig.document)?.model_of(rig.skeleton)
    }

    pub fn placement(&self, rig: Rig) -> Transform {
        self.model(rig)
            .map_or(Transform::IDENTITY, |model| model.placement)
    }

    fn skeleton_mut(&mut self, rig: Rig) -> &mut Skeleton {
        Arc::make_mut(&mut self.documents[rig.document].skeletons[rig.skeleton])
    }

    fn animation_mut(&mut self, clip: Clip) -> &mut Animation {
        Arc::make_mut(&mut self.documents[clip.document].animations[clip.animation])
    }

    // Bones.

    /// Gives the place of the new bone.
    pub fn add_bone(&mut self, rig: Rig, parent: Option<usize>) -> Outcome<usize> {
        let skeleton = self.skeleton(rig).ok_or("No rig is open")?;
        let name = free_name("bone", |name| skeleton.bone_named_like(name).is_some());
        let length = |bone: &Bone| {
            let [x, y, z] = bone.local.position;
            (x * x + y * y + z * z).sqrt()
        };
        let longest = skeleton.bones.iter().map(length).fold(0.0, f32::max);
        let near = parent.map(|parent| length(&skeleton.bones[parent]));
        let near = near.filter(|&length| length > 0.0);
        let length = near.unwrap_or(if longest > 0.0 { longest * 0.25 } else { 1.0 });
        let up = self.documents[rig.document]
            .axes()
            .map_or([0.0, 1.0, 0.0], |axes| axes.up);
        self.step(None);
        let skeleton = self.skeleton_mut(rig);
        skeleton.bones.push(Bone {
            name,
            parent,
            local: Transform::new(
                up.map(|v| v * length),
                quaternion::IDENTITY,
                matrix::IDENTITY3,
            ),
            inverse_world: matrix::IDENTITY4,
            lod_error: -1.0,
            extra: None,
        });
        let last = skeleton.bones.len() - 1;
        skeleton.bones[last].local.find_parts();
        find_inverses_below(skeleton, last);
        Ok(arrange(skeleton)[last])
    }

    /// The meshes that need this bone.
    fn meshes_on(&self, rig: Rig, bone: usize) -> Vec<String> {
        let name = &self.documents[rig.document].skeletons[rig.skeleton].bones[bone].name;
        let meshes = self.documents[rig.document].meshes_of(rig.skeleton);
        let own = meshes.filter(|(_, mesh)| mesh.bones.iter().any(|bone| bone.name == *name));
        own.map(|(_, mesh)| mesh.name.clone()).collect()
    }

    /// What hangs from the bone goes to its parent and stays where it is.
    pub fn remove_bone(&mut self, rig: Rig, bone: usize) -> Outcome<Option<usize>> {
        let skeleton = self.skeleton(rig).ok_or("No rig is open")?;
        if skeleton.bones.len() == 1 {
            return Err("A rig needs at least one bone".to_string());
        }
        if let Some(mesh) = self.meshes_on(rig, bone).first() {
            return Err(format!("The mesh {mesh} moves with this bone"));
        }
        self.step(None);
        let skeleton = self.skeleton_mut(rig);
        let gone = skeleton.bones.remove(bone);
        let moved = |old: usize| if old > bone { old - 1 } else { old };
        for own in &mut skeleton.bones {
            if own.parent == Some(bone) {
                own.local = gone.local.multiply(&own.local);
                own.parent = gone.parent.map(moved);
            } else {
                own.parent = own.parent.map(moved);
            }
        }
        let places = arrange(skeleton);
        Ok(gone.parent.map(|parent| places[moved(parent)]))
    }

    /// Meshes and animations that name the bone follow.
    pub fn rename_bone(
        &mut self,
        rig: Rig,
        bone: usize,
        name: &str,
        together: Option<u64>,
    ) -> Outcome {
        let skeleton = self.skeleton(rig).ok_or("No rig is open")?;
        let old = skeleton.bones[bone].name.clone();
        if name.is_empty() {
            return Err("A bone needs a name".to_string());
        }
        if name == old {
            return Ok(());
        }
        let taken = skeleton.bone_named_like(name);
        if taken.is_some_and(|taken| taken != bone) {
            return Err(format!("There is another bone called {name}"));
        }
        self.step(together);
        self.skeleton_mut(rig).bones[bone].name = name.to_string();
        let own: Vec<_> = {
            let meshes = self.documents[rig.document].meshes_of(rig.skeleton);
            meshes.map(|(place, _)| place).collect()
        };
        let named = |mesh: &Mesh| mesh.bones.iter().any(|bone| bone.name == old);
        if own
            .iter()
            .any(|&i| named(&self.documents[rig.document].rest.meshes[i]))
        {
            let scene = Arc::make_mut(&mut self.documents[rig.document].rest);
            for i in own {
                for bone in &mut scene.meshes[i].bones {
                    if bone.name == old {
                        bone.name = name.to_string();
                    }
                }
            }
        }
        for clip in self.clips() {
            let Some(group) = self.group(rig, clip) else {
                continue;
            };
            let animation = self.animation(clip).unwrap();
            let tracks = &animation.groups[group];
            let (Some(track), None) = (tracks.track(&old), tracks.track(name)) else {
                continue;
            };
            let tracks = &mut self.animation_mut(clip).groups[group];
            tracks.tracks[track].name = name.to_string();
            tracks.sort();
        }
        Ok(())
    }

    /// The bone stays where it is. Gives its new place.
    pub fn hang_bone(&mut self, rig: Rig, bone: usize, parent: Option<usize>) -> Outcome<usize> {
        let skeleton = self.skeleton(rig).ok_or("No rig is open")?;
        if skeleton.bones[bone].parent == parent {
            return Ok(bone);
        }
        if parent.is_some_and(|parent| skeleton.upwards(parent, None).any(|own| own == bone)) {
            return Err("A bone can't hang from itself".to_string());
        }
        let world = rest_world(skeleton);
        let local = match parent {
            Some(parent) => world[parent]
                .inverse()
                .ok_or("That bone is flat, so nothing can hang from it")?
                .multiply(&world[bone]),
            None => world[bone],
        };
        self.step(None);
        let skeleton = self.skeleton_mut(rig);
        skeleton.bones[bone].parent = parent;
        skeleton.bones[bone].local = local;
        skeleton.bones[bone].local.find_parts();
        Ok(arrange(skeleton)[bone])
    }

    pub fn place_bone(
        &mut self,
        rig: Rig,
        bone: usize,
        mut local: Transform,
        together: Option<u64>,
    ) {
        self.step(together);
        local.find_parts();
        let skeleton = self.skeleton_mut(rig);
        skeleton.bones[bone].local = local;
        find_inverses_below(skeleton, bone);
    }

    // Animations.

    pub fn add_animation(&mut self, rig: Rig) -> Outcome<Clip> {
        let model = self.model(rig).ok_or("This rig has no model to animate")?;
        let group = TrackGroup {
            name: model.name.clone(),
            flags: SORTED,
            placement: model.placement,
            ..TrackGroup::default()
        };
        let taken: Vec<_> = self
            .clips()
            .into_iter()
            .filter_map(|clip| Some(self.animation(clip)?.name.clone()))
            .collect();
        let name = free_name("animation", |name| taken.iter().any(|own| own == name));
        self.step(None);
        let animations = &mut self.documents[rig.document].animations;
        animations.push(Arc::new(Animation {
            name,
            duration: 1.0,
            time_step: 1.0 / 30.0,
            oversampling: 1.0,
            groups: vec![group],
            ..Animation::default()
        }));
        Ok(Clip {
            document: rig.document,
            animation: animations.len() - 1,
        })
    }

    pub fn remove_animation(&mut self, clip: Clip) {
        self.step(None);
        self.documents[clip.document]
            .animations
            .remove(clip.animation);
    }

    pub fn rename_animation(&mut self, clip: Clip, name: &str, together: Option<u64>) {
        self.step(together);
        self.animation_mut(clip).name = name.to_string();
    }

    /// Curves keep their times. Those past the end are not reached any more.
    pub fn set_duration(&mut self, clip: Clip, duration: f32, together: Option<u64>) {
        self.step(together);
        let animation = self.animation_mut(clip);
        animation.duration = duration.max(keys::step(animation));
    }

    /// The tracks for a rig: those with its model's name, or else those that know most of its bones.
    pub fn group(&self, rig: Rig, clip: Clip) -> Option<usize> {
        let animation = self.animation(clip)?;
        if let Some(model) = self.model(rig)
            && let Some(group) = animation.group_for_model(&model.name)
        {
            return Some(group);
        }
        let skeleton = self.skeleton(rig)?;
        let known = |group: &TrackGroup| {
            let named = |bone: &&Bone| group.track(&bone.name).is_some();
            skeleton.bones.iter().filter(named).count()
        };
        let groups = animation.groups.iter().map(known).enumerate();
        let best = groups.max_by_key(|&(_, count)| count);
        best.filter(|&(_, count)| count > 0).map(|(group, _)| group)
    }

    pub fn track(&self, rig: Rig, clip: Clip, bone: usize) -> Option<&Track> {
        let group = &self.animation(clip)?.groups[self.group(rig, clip)?];
        let name = &self.skeleton(rig)?.bones.get(bone)?.name;
        Some(&group.tracks[group.track(name)?])
    }

    /// Where each bone is, seen from its parent.
    pub fn pose(&self, rig: Rig, clip: Option<(Clip, f32, bool)>) -> Vec<Transform> {
        let Some(skeleton) = self.skeleton(rig) else {
            return Vec::new();
        };
        let mut pose: Vec<_> = skeleton.bones.iter().map(|bone| bone.local).collect();
        let Some((clip, time, loops)) = clip else {
            return pose;
        };
        let (Some(animation), Some(group)) = (self.animation(clip), self.group(rig, clip)) else {
            return pose;
        };
        let mut at = Moment::new(time, animation.duration, keys::step(animation));
        (at.loops_before, at.loops_after) = (loops, loops);
        for (bone, place) in skeleton.bones.iter().zip(&mut pose) {
            let group = &animation.groups[group];
            if let Some(track) = group.track(&bone.name) {
                *place = group.tracks[track].sample(&at);
                let q = place.orientation;
                let length = quaternion::dot(&q, &q).sqrt();
                if length > 0.0 {
                    place.orientation = q.map(|v| v / length);
                }
            }
        }
        pose
    }

    fn track_mut(&mut self, rig: Rig, clip: Clip, bone: usize) -> Outcome<&mut Track> {
        let own = &self.skeleton(rig).ok_or("No rig is open")?.bones[bone];
        let (name, rest) = (own.name.clone(), own.local);
        let group = self.group(rig, clip);
        let model = self.model(rig).map(|own| (own.name.clone(), own.placement));
        let animation = self.animation_mut(clip);
        let group = match group {
            Some(group) => group,
            None => {
                let (name, placement) = model.ok_or("This rig has no model to animate")?;
                animation.groups.push(TrackGroup {
                    name,
                    flags: SORTED,
                    placement,
                    ..TrackGroup::default()
                });
                animation.groups.len() - 1
            }
        };
        let group = &mut animation.groups[group];
        if group.track(&name).is_none() {
            let track = keys::still(&name, &rest).map_err(|error| error.to_string())?;
            group.tracks.push(track);
            if !group.lod_errors.is_empty() {
                group.lod_errors.push(f32::MAX);
            }
            group.sort();
        }
        let track = group.track(&name).ok_or("The track got lost")?;
        Ok(&mut group.tracks[track])
    }

    /// Changes the keys of a bone.
    pub fn edit_keys(
        &mut self,
        rig: Rig,
        clip: Clip,
        bone: usize,
        channel: Channel,
        together: Option<u64>,
        change: impl FnOnce(&mut Keys, f32),
    ) -> Outcome {
        let animation = self.animation(clip).ok_or("No animation is open")?;
        let mut keys = match self.track(rig, clip, bone) {
            Some(track) => Keys::of(channel.curve(track), channel, animation),
            None => Keys::default(),
        };
        change(&mut keys, keys::step(animation) * 0.5);
        let curve = keys.curve(channel).map_err(|error| error.to_string())?;
        self.step(together);
        *channel.curve_mut(self.track_mut(rig, clip, bone)?) = curve;
        Ok(())
    }

    pub fn set_key(
        &mut self,
        rig: Rig,
        clip: Clip,
        bone: usize,
        (channel, time): (Channel, f32),
        value: Vec<f32>,
        together: Option<u64>,
    ) -> Outcome {
        self.edit_keys(rig, clip, bone, channel, together, |keys, close| {
            keys.set(time, value, close);
        })
    }
}

/// `base`, or `base` with the first number that is free.
fn free_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    let numbered = (1..).map(|i| format!("{base}{i}"));
    let mut names = std::iter::once(base.to_string()).chain(numbered);
    names.find(|name| !taken(name)).unwrap()
}

/// Where each bone rests in the model.
pub fn rest_world(skeleton: &Skeleton) -> Vec<Transform> {
    let mut world: Vec<_> = skeleton.bones.iter().map(|bone| bone.local).collect();
    chain_up(&mut world, |i| skeleton.bones[i].parent);
    world
}

fn find_inverses_below(skeleton: &mut Skeleton, bone: usize) {
    let world = rest_world(skeleton);
    for i in bone..skeleton.bones.len() {
        if skeleton.upwards(i, None).any(|own| own == bone)
            && let Some(inverse) = matrix::invert4x3(&world[i].matrix4())
        {
            skeleton.bones[i].inverse_world = inverse;
        }
    }
}

/// Brings bones into an order that files can have, and gives the new place of each.
fn arrange(skeleton: &mut Skeleton) -> Vec<usize> {
    if skeleton.lod_type != NO_LOD {
        return skeleton
            .arrange()
            .expect("every bone hangs from one that exists");
    }
    let count = skeleton.bones.len();
    let mut order: Vec<usize> = Vec::with_capacity(count);
    let mut places = vec![None; count];
    while order.len() < count {
        for i in 0..count {
            let ready = skeleton.bones[i]
                .parent
                .is_none_or(|own| places[own].is_some());
            if places[i].is_none() && ready {
                places[i] = Some(order.len());
                order.push(i);
            }
        }
    }
    let places: Vec<_> = places.into_iter().map(Option::unwrap).collect();
    let old = std::mem::take(&mut skeleton.bones);
    skeleton.bones = order.iter().map(|&i| old[i].clone()).collect();
    for bone in &mut skeleton.bones {
        bone.parent = bone.parent.map(|parent| places[parent]);
        bone.lod_error = 0.0;
    }
    places
}
