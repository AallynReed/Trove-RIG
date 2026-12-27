//! Animations: curves that move the bones of models, and other things over time.

use crate::build::Fill;
use crate::checksum::crc32;
use crate::curve::{Curve, Moment};
use crate::error::{FileError, damaged};
use crate::extra::Extra;
use crate::file::Place;
use crate::names;
use crate::quaternion::{self, Quaternion};
use crate::skeleton::Skeleton;
use crate::transform::{ORIENTATION, POSITION, SCALE_SHEAR, Transform};
use crate::tree::Object;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Animation {
    pub name: String,
    pub duration: f32,
    /// The time between two samples of what this was made from.
    pub time_step: f32,
    pub oversampling: f32,
    pub loops: i32,
    pub flags: u32,
    pub groups: Vec<TrackGroup>,
    pub extra: Option<Extra>,
}

/// `Animation::loops` says how often it plays, and 0 is forever.
pub const HAS_LOOPS: u32 = 1;
/// Curves don't go on past their ends, also when the animation plays more than once.
pub const CLAMPS_LOOPS: u32 = 2;

/// The tracks for one model or mesh.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackGroup {
    pub name: String,
    pub flags: u32,
    /// Where the model is at the start.
    pub placement: Transform,
    pub tracks: Vec<Track>,
    /// How far off things get without each of the tracks, if that is known.
    pub lod_errors: Vec<f32>,
    pub vectors: Vec<VectorTrack>,
    pub texts: Vec<TextTrack>,
    /// How far the model gets in one round.
    pub loop_translation: [f32; 3],
    pub periodic_loop: Option<PeriodicLoop>,
    pub extra: Option<Extra>,
}

/// The movement of the model was taken out of the tracks.
pub const MOTION_EXTRACTED: u32 = 1;
pub const SORTED: u32 = 2;
/// The track of the first bone is the movement of the model.
pub const MOTION_IN_TRACK: u32 = 4;
pub const MORPHS: u32 = 8;

/// How one bone moves, seen from its parent.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub name: String,
    pub flags: u32,
    pub position: Curve,
    pub orientation: Curve,
    pub scale_shear: Curve,
}

/// Orientations go in on the side of what the bone has already.
pub const NEAR_GATHERED: u32 = 1;

/// Numbers over time, for whatever goes by that name.
#[derive(Clone, Debug, PartialEq)]
pub struct VectorTrack {
    pub name: String,
    pub key: u32,
    pub values: Curve,
}

/// Texts that come up at some time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextTrack {
    pub name: String,
    pub entries: Vec<(f32, String)>,
}

/// A model that goes around in a circle or up a spiral.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PeriodicLoop {
    pub radius: f32,
    /// For each second.
    pub angle: f32,
    pub climb: f32,
    pub x: [f32; 3],
    pub y: [f32; 3],
    pub axis: [f32; 3],
}

/// How an animation moves the whole model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Motion {
    #[default]
    None,
    /// At the same speed all the time.
    Steady,
    /// Like the first bone.
    FirstBone,
}

impl Animation {
    pub fn read(object: &Object) -> Result<Self, FileError> {
        let groups = object.list("TrackGroups")?;
        let groups = groups.iter().map(|group| TrackGroup::read(&group?));
        Ok(Self {
            name: object.text("Name")?.unwrap_or_default(),
            duration: number(object, "Duration")?,
            time_step: number(object, "TimeStep")?,
            oversampling: number(object, "Oversampling")?,
            loops: object.integer("DefaultLoopCount")?,
            flags: object.integer("Flags")? as u32,
            groups: groups.collect::<Result<_, _>>()?,
            extra: Extra::read(object, "ExtendedData")?,
        })
    }

    /// Gives where the groups are.
    pub(crate) fn write(&self, fill: &mut Fill) -> Result<Vec<Place>, FileError> {
        let mut groups = Vec::new();
        for group in &self.groups {
            let mut fill = Fill::named(fill.out, fill.types, "TrackGroup");
            group.write(&mut fill)?;
            groups.push(fill.at);
        }
        fill.text("Name", &self.name)
            .floats("Duration", &[self.duration])
            .floats("TimeStep", &[self.time_step])
            .floats("Oversampling", &[self.oversampling])
            .references("TrackGroups", &groups)
            .integer("DefaultLoopCount", self.loops)
            .integer("Flags", self.flags as i32)
            .extra("ExtendedData", &self.extra);
        Ok(groups)
    }

    pub fn group_for_model(&self, name: &str) -> Option<usize> {
        self.group(name, 0)
    }

    /// The group with the tracks that change the shape of a mesh.
    pub fn group_for_morphs(&self, mesh: &str) -> Option<usize> {
        self.group(mesh, MORPHS)
    }

    fn group(&self, name: &str, morphs: u32) -> Option<usize> {
        self.groups.iter().position(|group| {
            group.flags & MORPHS == morphs && group.name.eq_ignore_ascii_case(name)
        })
    }

    pub fn moment(&self, time: f32) -> Moment {
        Moment::new(time, self.duration, self.time_step)
    }
}

impl TrackGroup {
    pub fn read(object: &Object) -> Result<Self, FileError> {
        let tracks = object.list("TransformTracks")?;
        let vectors = object.list("VectorTracks")?;
        let texts = object.list("TextTracks")?;
        let errors = object.list("TransformLODErrors")?;
        let errors = errors.iter().map(|error| number(&error?, "Real32"));
        Ok(Self {
            name: object.text("Name")?.unwrap_or_default(),
            flags: object.integer("AccumulationFlags")? as u32,
            placement: object.transform("InitialPlacement")?,
            tracks: tracks
                .iter()
                .map(|track| Track::read(&track?))
                .collect::<Result<_, _>>()?,
            lod_errors: errors.collect::<Result<_, _>>()?,
            vectors: vectors
                .iter()
                .map(|track| VectorTrack::read(&track?))
                .collect::<Result<_, _>>()?,
            texts: texts
                .iter()
                .map(|track| TextTrack::read(&track?))
                .collect::<Result<_, _>>()?,
            loop_translation: object.floats("LoopTranslation")?,
            periodic_loop: object
                .object("PeriodicLoop")?
                .map(|l| PeriodicLoop::read(&l))
                .transpose()?,
            extra: Extra::read(object, "ExtendedData")?,
        })
    }

    pub(crate) fn write(&self, fill: &mut Fill) -> Result<(), FileError> {
        let periodic = self.periodic_loop.as_ref().map(|periodic| {
            let mut fill = Fill::named(fill.out, fill.types, "PeriodicLoop");
            fill.floats("Radius", &[periodic.radius])
                .floats("dAngle", &[periodic.angle])
                .floats("dZ", &[periodic.climb])
                .floats("BasisX", &periodic.x)
                .floats("BasisY", &periodic.y)
                .floats("Axis", &periodic.axis);
            fill.at
        });
        let errors = self.lod_errors.iter().map(|error| error.to_le_bytes());
        fill.text("Name", &self.name)
            .numbers("TransformLODErrors", &errors.collect::<Vec<_>>().concat())
            .each("TextTracks", &self.texts, |fill, track| {
                fill.text("Name", &track.name).each(
                    "Entries",
                    &track.entries,
                    |fill, (time, text)| {
                        fill.floats("TimeStamp", &[*time]).text("Text", text);
                    },
                );
            })
            .transform("InitialPlacement", &self.placement)
            .integer("AccumulationFlags", self.flags as i32)
            .floats("LoopTranslation", &self.loop_translation)
            .reference("PeriodicLoop", periodic)
            .extra("ExtendedData", &self.extra);

        let mut result = Ok(());
        fill.each("VectorTracks", &self.vectors, |fill, track| {
            fill.text("Name", &track.name)
                .integer("TrackKey", track.key as i32)
                .integer("Dimension", track.values.dimension() as i32);
            if let Err(error) = fill.curve("ValueCurve", &track.values) {
                result = Err(error);
            }
        });
        fill.each("TransformTracks", &self.tracks, |fill, track| {
            fill.text("Name", &track.name)
                .integer("Flags", track.flags as i32);
            for (name, curve) in ["PositionCurve", "OrientationCurve", "ScaleShearCurve"]
                .into_iter()
                .zip(track.curves())
            {
                if let Err(error) = fill.curve(name, curve) {
                    result = Err(error);
                }
            }
        });
        result
    }

    pub fn track(&self, name: &str) -> Option<usize> {
        self.tracks.iter().position(|track| track.name == name)
    }

    /// The first track whose name fits a pattern where the pattern's `*` and `?` stand for `name`.
    pub fn track_by_pattern(&self, name: &str, pattern: Option<&str>) -> Option<usize> {
        let fits = |track: &Track| {
            names::captured(&track.name, pattern).is_some_and(|found| found == name)
        };
        self.tracks.iter().position(fits)
    }

    pub fn vector(&self, name: &str, key: u32) -> Option<usize> {
        self.vectors
            .iter()
            .position(|track| track.key == key && track.name == name)
    }

    pub fn text(&self, name: &str) -> Option<usize> {
        self.texts
            .iter()
            .position(|track| track.name.eq_ignore_ascii_case(name))
    }

    pub fn motion(&self) -> Motion {
        if self.flags & MOTION_EXTRACTED != 0 {
            Motion::Steady
        } else if self.flags & MOTION_IN_TRACK != 0 {
            Motion::FirstBone
        } else {
            Motion::None
        }
    }
}

/// The key of a vector track that belongs to a bone.
pub fn vector_key(skeleton: &Skeleton, bone: usize, name: &str) -> u32 {
    let bones = skeleton.upwards(bone, None);
    let names = bones.flat_map(|bone| skeleton.bones[bone].name.as_bytes());
    crc32(names.chain(name.as_bytes()))
}

impl Track {
    pub fn read(object: &Object) -> Result<Self, FileError> {
        let name = object.text("Name")?.unwrap_or_default();
        Ok(Self {
            flags: object.integer("Flags")? as u32,
            position: curve(object, &name, "PositionCurve", 3)?,
            orientation: curve(object, &name, "OrientationCurve", 4)?,
            scale_shear: curve(object, &name, "ScaleShearCurve", 9)?,
            name,
        })
    }

    pub fn curves(&self) -> [&Curve; 3] {
        [&self.position, &self.orientation, &self.scale_shear]
    }

    pub fn is_identity(&self) -> bool {
        self.curves().iter().all(|curve| curve.is_identity())
    }

    pub fn is_animated(&self) -> bool {
        !self
            .curves()
            .iter()
            .all(|curve| curve.is_identity() || curve.is_constant())
    }

    pub fn is_keyframed(&self) -> bool {
        self.curves().iter().any(|curve| curve.is_keyframed())
    }

    fn parts(&self) -> u32 {
        let parts = [POSITION, ORIENTATION, SCALE_SHEAR]
            .into_iter()
            .zip(self.curves());
        parts
            .filter(|(_, curve)| !curve.is_identity())
            .fold(0, |all, (part, _)| all | part)
    }

    /// The first control of each curve.
    pub fn start(&self) -> Transform {
        let mut start = self.first_controls();
        if start.has(ORIENTATION) {
            let q = &mut start.orientation;
            let scale = 1.0 / quaternion::dot(q, q).sqrt();
            *q = q.map(|v| v * scale);
        }
        start
    }

    /// The same, but the orientation can have any length.
    pub fn first_controls(&self) -> Transform {
        Transform {
            parts: self.parts(),
            position: end_of(&self.position, 0),
            orientation: end_of(&self.orientation, 0),
            scale_shear: end_of(&self.scale_shear, 0),
        }
    }

    pub fn sample(&self, at: &Moment) -> Transform {
        self.sample_from(at, &self.start())
    }

    /// `start` is what `start` returns.
    pub(crate) fn sample_from(&self, at: &Moment, start: &Transform) -> Transform {
        let mut new = Transform {
            parts: self.parts(),
            position: start.position,
            orientation: start.orientation,
            scale_shear: start.scale_shear,
        };
        let moves = |curve: &Curve| !curve.is_constant() || curve.is_keyframed();
        if moves(&self.position) {
            self.position.sample(at, &mut new.position);
        }
        if moves(&self.orientation) {
            self.orientation.sample(at, &mut new.orientation);
        }
        if moves(&self.scale_shear) {
            self.scale_shear.sample(at, &mut new.scale_shear);
        }
        new
    }

    /// Position and turn only.
    pub(crate) fn sample_place(&self, at: &Moment) -> ([f32; 3], Quaternion) {
        let (mut position, mut orientation) = ([0.0; 3], quaternion::IDENTITY);
        self.position.sample(at, &mut position);
        self.orientation.sample(at, &mut orientation);
        (position, orientation)
    }

    pub(crate) fn orientation_ends(&self) -> [Quaternion; 2] {
        ends(&self.orientation)
    }

    /// How far this moves and turns from the first to the last control.
    pub fn whole_change(&self) -> [[f32; 3]; 2] {
        let mut change = [[0.0; 3]; 2];
        if !self.position.is_constant() {
            let [from, to] = ends::<3>(&self.position);
            change[0] = std::array::from_fn(|i| to[i] - from[i]);
        }
        if !self.orientation.is_constant() {
            let [from, to] = ends(&self.orientation);
            change[1] = quaternion::turn_between(&from, &to);
        }
        change
    }
}

impl VectorTrack {
    pub fn read(object: &Object) -> Result<Self, FileError> {
        let name = object.text("Name")?.unwrap_or_default();
        let dimension = object.integer("Dimension")?;
        let Ok(dimension) = usize::try_from(dimension) else {
            return damaged(format!("{name} has {dimension} numbers"));
        };
        Ok(Self {
            key: object.integer("TrackKey")? as u32,
            values: curve(object, &name, "ValueCurve", dimension)?,
            name,
        })
    }
}

impl TextTrack {
    pub fn read(object: &Object) -> Result<Self, FileError> {
        let mut entries = Vec::new();
        for entry in object.list("Entries")?.iter() {
            let entry = entry?;
            entries.push((
                number(&entry, "TimeStamp")?,
                entry.text("Text")?.unwrap_or_default(),
            ));
        }
        Ok(Self {
            name: object.text("Name")?.unwrap_or_default(),
            entries,
        })
    }
}

impl PeriodicLoop {
    pub fn read(object: &Object) -> Result<Self, FileError> {
        Ok(Self {
            radius: number(object, "Radius")?,
            angle: number(object, "dAngle")?,
            climb: number(object, "dZ")?,
            x: object.floats("BasisX")?,
            y: object.floats("BasisY")?,
            axis: object.floats("Axis")?,
        })
    }

    /// How far the model moves in some time.
    pub fn movement(&self, time: f32) -> [f32; 3] {
        let (sin, cos) = (time * self.angle).sin_cos();
        let up = time * self.climb;
        let (x, y) = ((cos - 1.0) * self.radius, sin * self.radius);
        std::array::from_fn(|i| y * self.y[i] + (x * self.x[i] + up * self.axis[i]))
    }

    /// The axis it turns around in some time, as long as the angle.
    pub fn turn(&self, time: f32) -> [f32; 3] {
        let angle = time * self.angle;
        self.axis.map(|v| angle * v)
    }
}

fn curve(object: &Object, track: &str, name: &str, dimension: usize) -> Result<Curve, FileError> {
    match object.object(name)? {
        Some(curve) => Curve::read(&curve, dimension),
        None => damaged(format!("{track} has no {name}")),
    }
}

fn end_of<const N: usize>(curve: &Curve, index: usize) -> [f32; N] {
    let mut out = [0.0; N];
    if curve.is_identity() {
        crate::curve::identity(&mut out);
    } else {
        out.copy_from_slice(curve.control(index));
    }
    out
}

fn ends<const N: usize>(curve: &Curve) -> [[f32; N]; 2] {
    [0, curve.len().saturating_sub(1)].map(|index| end_of(curve, index))
}

fn number(object: &Object, name: &str) -> Result<f32, FileError> {
    Ok(object.floats::<1>(name)?[0])
}
