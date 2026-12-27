//! How members of a graph's parts are read and written.

use std::collections::HashMap;

use super::{ConditionId, Dummy, NodeId, Slot, StoredBone, StoredPose, TransitionId, damaged};
use crate::build::{Fill, Made};
use crate::error::FileError;
use crate::file::Place;
use crate::mask::NamedMask;
use crate::tree::{Kind, Object};
use crate::types::{Member, TypeId, Types};

/// Where in the file the parts are that others refer to.
#[derive(Default)]
pub struct Known {
    pub nodes: HashMap<Place, NodeId>,
    pub transitions: HashMap<Place, TransitionId>,
    pub conditions: HashMap<Place, ConditionId>,
    pub slots: HashMap<Place, usize>,
}

/// The same for the file that is written.
#[derive(Default)]
pub struct Places {
    pub nodes: HashMap<NodeId, Made>,
    pub transitions: HashMap<TransitionId, Made>,
    pub conditions: HashMap<ConditionId, Made>,
    pub slots: Vec<Place>,
}

/// The types of the parts, each made once.
pub struct Kinds {
    pub types: Types,
    known: HashMap<&'static str, TypeId>,
}

impl Kinds {
    pub fn new() -> Self {
        Self {
            types: Types::standard(),
            known: HashMap::new(),
        }
    }

    pub fn of<T: Part>(&mut self) -> TypeId {
        self.named(T::NAME, T::members)
    }

    pub fn named(
        &mut self,
        name: &'static str,
        members: impl Fn(&mut Self) -> Vec<Member>,
    ) -> TypeId {
        if let Some(&known) = self.known.get(name) {
            return known;
        }
        let members = members(self);
        let of = self.types.add(members);
        self.known.insert(name, of);
        of
    }

    /// One that was made before.
    pub fn known(&self, name: &str) -> TypeId {
        self.known[name]
    }

    fn standard(&self, name: &str) -> TypeId {
        let of = self.types.named(name);
        of.unwrap_or_else(|| panic!("no type {name}"))
    }
}

/// A struct in the file.
pub trait Part: Sized {
    const NAME: &'static str;
    fn members(kinds: &mut Kinds) -> Vec<Member>;
    fn read(object: &Object, known: &Known) -> Result<Self, FileError>;
    fn write(&self, fill: &mut Fill, places: &Places) -> Result<(), FileError>;
}

/// A member of such a struct.
pub trait Value: Sized {
    fn member(kinds: &mut Kinds) -> Member;
    fn read(object: &Object, name: &str, known: &Known) -> Result<Self, FileError>;
    fn write(&self, fill: &mut Fill, name: &str, places: &Places) -> Result<(), FileError>;
}

pub fn plain(kind: Kind) -> Member {
    Member {
        name: None,
        kind,
        of: None,
        width: 0,
        extra: [0; 3],
    }
}

fn holding(kind: Kind, of: TypeId) -> Member {
    Member {
        of: Some(of),
        ..plain(kind)
    }
}

pub fn named(name: &str, member: Member) -> Member {
    Member {
        name: Some(name.to_string()),
        ..member
    }
}

macro_rules! parts {
    ($($(#[$about:meta])* $name:ident {
        $($(#[$note:meta])* $field:ident: $of:ty = $file:literal,)*
    })*) => {$(
        $(#[$about])*
        #[derive(Clone, Debug, Default, PartialEq)]
        pub struct $name {
            $($(#[$note])* pub $field: $of,)*
        }

        impl super::value::Part for $name {
            const NAME: &'static str = stringify!($name);

            fn members(kinds: &mut super::value::Kinds) -> Vec<crate::types::Member> {
                vec![$(super::value::named($file, <$of as super::value::Value>::member(kinds)),)*]
            }

            fn read(
                object: &crate::tree::Object,
                known: &super::value::Known,
            ) -> Result<Self, crate::error::FileError> {
                Ok(Self { $($field: super::value::Value::read(object, $file, known)?,)* })
            }

            fn write(
                &self,
                fill: &mut crate::build::Fill,
                places: &super::value::Places,
            ) -> Result<(), crate::error::FileError> {
                $(super::value::Value::write(&self.$field, fill, $file, places)?;)*
                Ok(())
            }
        }
    )*};
}

macro_rules! choices {
    ($($(#[$about:meta])* pub enum $name:ident {
        $(#[$start:meta])* $first:ident = $zero:literal
        $(, $(#[$note:meta])* $choice:ident = $number:literal)* $(,)?
    })*) => {$(
        $(#[$about])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub enum $name {
            $(#[$start])*
            #[default]
            $first = $zero,
            $($(#[$note])* $choice = $number,)*
        }

        impl super::value::Value for $name {
            fn member(_: &mut super::value::Kinds) -> crate::types::Member {
                super::value::plain(crate::tree::Kind::I32)
            }

            fn read(
                object: &crate::tree::Object,
                name: &str,
                _: &super::value::Known,
            ) -> Result<Self, crate::error::FileError> {
                match object.integer(name)? {
                    $zero => Ok(Self::$first),
                    $($number => Ok(Self::$choice),)*
                    other => super::damaged(format!("{name} is {other}")),
                }
            }

            fn write(
                &self,
                fill: &mut crate::build::Fill,
                name: &str,
                _: &super::value::Places,
            ) -> Result<(), crate::error::FileError> {
                fill.integer(name, *self as i32);
                Ok(())
            }
        }
    )*};
}

macro_rules! kinds {
    ($(pub enum $name:ident {
        $($(#[$note:meta])* $kind:ident($of:ty) = $file:literal,)*
    })*) => {$(
        #[derive(Clone, Debug, PartialEq)]
        pub enum $name {
            $($(#[$note])* $kind($of),)*
        }

        impl $name {
            /// What files call the kinds.
            pub const NAMES: &'static [&'static str] = &[$($file,)*];

            pub fn name(&self) -> &'static str {
                match self {
                    $(Self::$kind(_) => $file,)*
                }
            }

            /// One that holds only zeros and nothing.
            pub fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($file => Some(Self::$kind(Default::default())),)*
                    _ => None,
                }
            }

            pub(super) fn part(&self, kinds: &mut super::value::Kinds) -> crate::types::TypeId {
                match self {
                    $(Self::$kind(_) => kinds.of::<$of>(),)*
                }
            }

            pub(super) fn read(
                name: &str,
                object: &crate::tree::Object,
                known: &super::value::Known,
            ) -> Result<Self, crate::error::FileError> {
                match name {
                    $($file => Ok(Self::$kind(super::value::Part::read(object, known)?)),)*
                    _ => super::damaged(format!("a part of the unknown kind {name}")),
                }
            }

            pub(super) fn write(
                &self,
                fill: &mut crate::build::Fill,
                places: &super::value::Places,
            ) -> Result<(), crate::error::FileError> {
                match self {
                    $(Self::$kind(part) => super::value::Part::write(part, fill, places),)*
                }
            }
        }
    )*};
}

pub(super) use {choices, kinds, parts};

macro_rules! integers {
    ($($of:ty, $kind:ident;)*) => {$(
        impl Value for $of {
            fn member(_: &mut Kinds) -> Member {
                plain(Kind::$kind)
            }

            fn read(object: &Object, name: &str, _: &Known) -> Result<Self, FileError> {
                Ok(object.integer(name)? as Self)
            }

            fn write(&self, fill: &mut Fill, name: &str, _: &Places) -> Result<(), FileError> {
                fill.put(name, Kind::$kind, &self.to_le_bytes());
                Ok(())
            }
        }
    )*};
}

integers! {
    i32, I32;
    u32, U32;
    i16, I16;
    u16, U16;
}

impl Value for bool {
    fn member(_: &mut Kinds) -> Member {
        plain(Kind::I32)
    }

    fn read(object: &Object, name: &str, _: &Known) -> Result<Self, FileError> {
        Ok(object.integer(name)? != 0)
    }

    fn write(&self, fill: &mut Fill, name: &str, _: &Places) -> Result<(), FileError> {
        fill.integer(name, i32::from(*self));
        Ok(())
    }
}

/// Below 0 there is none.
impl Value for Option<usize> {
    fn member(_: &mut Kinds) -> Member {
        plain(Kind::I32)
    }

    fn read(object: &Object, name: &str, _: &Known) -> Result<Self, FileError> {
        Ok(usize::try_from(object.integer(name)?).ok())
    }

    fn write(&self, fill: &mut Fill, name: &str, _: &Places) -> Result<(), FileError> {
        let value = match self.map(i32::try_from) {
            None => -1,
            Some(Ok(value)) => value,
            Some(Err(_)) => return damaged(format!("{name} is too large")),
        };
        fill.integer(name, value);
        Ok(())
    }
}

impl Value for Dummy {
    fn member(_: &mut Kinds) -> Member {
        plain(Kind::I32)
    }

    fn read(_: &Object, _: &str, _: &Known) -> Result<Self, FileError> {
        Ok(Self)
    }

    fn write(&self, _: &mut Fill, _: &str, _: &Places) -> Result<(), FileError> {
        Ok(())
    }
}

impl Value for f32 {
    fn member(_: &mut Kinds) -> Member {
        plain(Kind::F32)
    }

    fn read(object: &Object, name: &str, _: &Known) -> Result<Self, FileError> {
        let [value] = object.floats(name)?;
        Ok(value)
    }

    fn write(&self, fill: &mut Fill, name: &str, _: &Places) -> Result<(), FileError> {
        fill.floats(name, &[*self]);
        Ok(())
    }
}

impl<const N: usize> Value for [f32; N] {
    fn member(_: &mut Kinds) -> Member {
        Member {
            width: N as i32,
            ..plain(Kind::F32)
        }
    }

    fn read(object: &Object, name: &str, _: &Known) -> Result<Self, FileError> {
        object.floats(name)
    }

    fn write(&self, fill: &mut Fill, name: &str, _: &Places) -> Result<(), FileError> {
        fill.floats(name, self);
        Ok(())
    }
}

impl Value for Option<String> {
    fn member(_: &mut Kinds) -> Member {
        plain(Kind::Text)
    }

    fn read(object: &Object, name: &str, _: &Known) -> Result<Self, FileError> {
        object.text(name)
    }

    fn write(&self, fill: &mut Fill, name: &str, _: &Places) -> Result<(), FileError> {
        if let Some(text) = self {
            fill.text(name, text);
        }
        Ok(())
    }
}

impl Value for Vec<Option<String>> {
    fn member(kinds: &mut Kinds) -> Member {
        holding(Kind::Array, kinds.standard("String"))
    }

    fn read(object: &Object, name: &str, _: &Known) -> Result<Self, FileError> {
        let list = object.list(name)?;
        list.iter().map(|entry| entry?.text("String")).collect()
    }

    fn write(&self, fill: &mut Fill, name: &str, _: &Places) -> Result<(), FileError> {
        fill.each(name, self, |fill, text| {
            if let Some(text) = text {
                fill.text("String", text);
            }
        });
        Ok(())
    }
}

impl Value for Vec<i32> {
    fn member(kinds: &mut Kinds) -> Member {
        holding(Kind::Array, kinds.standard("Int32"))
    }

    fn read(object: &Object, name: &str, _: &Known) -> Result<Self, FileError> {
        object.list(name)?.integers()
    }

    fn write(&self, fill: &mut Fill, name: &str, _: &Places) -> Result<(), FileError> {
        fill.integers(name, self);
        Ok(())
    }
}

impl Value for Vec<u8> {
    fn member(kinds: &mut Kinds) -> Member {
        holding(Kind::Array, kinds.standard("UInt8"))
    }

    fn read(object: &Object, name: &str, _: &Known) -> Result<Self, FileError> {
        let numbers = object.list(name)?.integers()?;
        Ok(numbers.into_iter().map(|number| number as u8).collect())
    }

    fn write(&self, fill: &mut Fill, name: &str, _: &Places) -> Result<(), FileError> {
        fill.numbers(name, self);
        Ok(())
    }
}

impl<T: Part> Value for Vec<T> {
    fn member(kinds: &mut Kinds) -> Member {
        holding(Kind::Array, kinds.of::<T>())
    }

    fn read(object: &Object, name: &str, known: &Known) -> Result<Self, FileError> {
        let list = object.list(name)?;
        list.iter().map(|entry| T::read(&entry?, known)).collect()
    }

    fn write(&self, fill: &mut Fill, name: &str, places: &Places) -> Result<(), FileError> {
        let mut result = Ok(());
        fill.each(name, self, |fill, part| {
            if result.is_ok() {
                result = part.write(fill, places);
            }
        });
        result
    }
}

/// Something that others refer to by its number.
trait Target: Copy {
    fn find(known: &Known, at: Place) -> Option<Self>;
    fn made(self, places: &Places) -> Option<Made>;
}

macro_rules! targets {
    ($($of:ty, $list:ident;)*) => {$(
        impl Target for $of {
            fn find(known: &Known, at: Place) -> Option<Self> {
                known.$list.get(&at).copied()
            }

            fn made(self, places: &Places) -> Option<Made> {
                places.$list.get(&self).copied()
            }
        }

        impl Value for Option<$of> {
            fn member(_: &mut Kinds) -> Member {
                plain(Kind::Variant)
            }

            fn read(object: &Object, name: &str, known: &Known) -> Result<Self, FileError> {
                target(object, name, known)
            }

            fn write(&self, fill: &mut Fill, name: &str, places: &Places) -> Result<(), FileError> {
                point(*self, fill, name, places)
            }
        }

        impl Value for Vec<Option<$of>> {
            fn member(kinds: &mut Kinds) -> Member {
                holding(Kind::Array, kinds.standard("Variant"))
            }

            fn read(object: &Object, name: &str, known: &Known) -> Result<Self, FileError> {
                let list = object.list(name)?;
                list.iter().map(|entry| target(&entry?, "Variant", known)).collect()
            }

            fn write(&self, fill: &mut Fill, name: &str, places: &Places) -> Result<(), FileError> {
                let mut result = Ok(());
                fill.each(name, self, |fill, &to| {
                    if result.is_ok() {
                        result = point(to, fill, "Variant", places);
                    }
                });
                result
            }
        }
    )*};
}

targets! {
    NodeId, nodes;
    TransitionId, transitions;
    ConditionId, conditions;
}

fn target<T: Target>(object: &Object, name: &str, known: &Known) -> Result<Option<T>, FileError> {
    let Some(to) = object.object(name)? else {
        return Ok(None);
    };
    match T::find(known, to.place()) {
        Some(found) => Ok(Some(found)),
        None => damaged(format!("{name} is not in the graph")),
    }
}

fn point<T: Target>(
    to: Option<T>,
    fill: &mut Fill,
    name: &str,
    places: &Places,
) -> Result<(), FileError> {
    let Some(to) = to else {
        return Ok(());
    };
    let Some(made) = to.made(places) else {
        return damaged(format!("{name} is not in the graph"));
    };
    fill.variant(name, made);
    Ok(())
}

pub fn slot(kinds: &mut Kinds) -> TypeId {
    kinds.named("Slot", |_| {
        vec![
            named("Name", plain(Kind::Text)),
            named("SlotIndex", plain(Kind::I32)),
        ]
    })
}

impl Value for Option<Slot> {
    fn member(kinds: &mut Kinds) -> Member {
        holding(Kind::Reference, slot(kinds))
    }

    fn read(object: &Object, name: &str, known: &Known) -> Result<Self, FileError> {
        let Some(to) = object.object(name)? else {
            return Ok(None);
        };
        match known.slots.get(&to.place()) {
            Some(&slot) => Ok(Some(Slot(slot))),
            None => damaged("an animation slot is not in the list"),
        }
    }

    fn write(&self, fill: &mut Fill, name: &str, places: &Places) -> Result<(), FileError> {
        if let Some(Slot(slot)) = self {
            let Some(&at) = places.slots.get(*slot) else {
                return damaged(format!("there is no animation slot {slot}"));
            };
            fill.reference(name, Some(at));
        }
        Ok(())
    }
}

impl Value for NamedMask {
    fn member(kinds: &mut Kinds) -> Member {
        holding(Kind::Inline, kinds.standard("UnboundTrackMask"))
    }

    fn read(object: &Object, name: &str, _: &Known) -> Result<Self, FileError> {
        let Some(mask) = object.object(name)? else {
            return Ok(Self::default());
        };
        let [default] = mask.floats("DefaultWeight")?;
        let weights = mask.list("Weights")?;
        let weights = weights.iter().map(|weight| {
            let weight = weight?;
            let [value] = weight.floats("Weight")?;
            Ok((weight.text("Name")?.unwrap_or_default(), value))
        });
        Ok(Self {
            default,
            weights: weights.collect::<Result<_, _>>()?,
        })
    }

    fn write(&self, fill: &mut Fill, name: &str, _: &Places) -> Result<(), FileError> {
        let mut mask = fill.inside(name);
        mask.floats("DefaultWeight", &[self.default]);
        mask.each("Weights", &self.weights, |fill, (name, weight)| {
            fill.text("Name", name).floats("Weight", &[*weight]);
        });
        Ok(())
    }
}

impl Value for Option<StoredPose> {
    fn member(kinds: &mut Kinds) -> Member {
        holding(Kind::Reference, kinds.standard("LocalPose"))
    }

    fn read(object: &Object, name: &str, _: &Known) -> Result<Self, FileError> {
        let Some(pose) = object.object(name)? else {
            return Ok(None);
        };
        let [threshold] = pose.floats("FillThreshold")?;
        let bones = pose.list("Transforms")?;
        let bones = bones.iter().map(|bone| {
            let bone = bone?;
            let [weight] = bone.floats("Weight")?;
            Ok(StoredBone {
                weight,
                count: bone.integer("Count")?,
                transform: bone.transform("Transform")?,
            })
        });
        let bones = bones.collect::<Result<_, _>>()?;
        Ok(Some(StoredPose { bones, threshold }))
    }

    fn write(&self, fill: &mut Fill, name: &str, _: &Places) -> Result<(), FileError> {
        if let Some(pose) = self {
            let mut made = Fill::named(fill.out, fill.types, "LocalPose");
            made.floats("FillThreshold", &[pose.threshold]);
            made.each("Transforms", &pose.bones, |fill, bone| {
                fill.floats("Weight", &[bone.weight])
                    .integer("Count", bone.count)
                    .transform("Transform", &bone.transform);
            });
            let at = made.at;
            fill.reference(name, Some(at));
        }
        Ok(())
    }
}
