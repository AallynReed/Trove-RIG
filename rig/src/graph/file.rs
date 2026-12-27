//! Reading and writing whole graphs.

use std::collections::HashMap;

use super::value::{Kinds, Known, Part, Places, named, plain, slot};
use super::{
    AnimationSet, Clip, Condition, ConditionId, ConditionKind, Container, Graph, Node, NodeId,
    NodeKind, Source, Transition, TransitionId, TransitionKind, damaged,
};
use crate::build::{Builder, Fill, Made};
use crate::error::FileError;
use crate::extra::Extra;
use crate::file::{File, Place};
use crate::tree::{Kind, Object, Tree};
use crate::types::{Member, TypeId, Types};

/// Not one that the original knows, so it goes by the names in the file and not by their order.
const TYPE_TAG: u32 = 0x5249_4701;
/// How deep containers sit in each other.
const MOST_NESTING: usize = 256;

const PREFIX: &str = "ContextUID_";

/// The kind that a node, transition or condition says it is.
fn kind_of(object: &Object) -> Result<String, FileError> {
    let first = object.structure().fields.first();
    let name = first.and_then(|field| field.name.as_deref());
    match name.and_then(|name| name.strip_prefix(PREFIX)) {
        Some(kind) => Ok(kind.to_string()),
        None => damaged("a part of a graph that doesn't say what it is"),
    }
}

fn inner<'a>(object: &Object<'a>, name: &str) -> Result<Object<'a>, FileError> {
    match object.object(&format!("{name}Token"))? {
        Some(inner) => Ok(inner),
        None => damaged(format!("{} without its {name}", kind_of(object)?)),
    }
}

fn variants<'a>(object: &Object<'a>, name: &str) -> Result<Vec<Object<'a>>, FileError> {
    let list = object.list(name)?;
    let list = list.iter().map(|entry| entry?.object("Variant"));
    list.filter_map(Result::transpose).collect()
}

/// Everything that others can refer to, by its number.
#[derive(Default)]
struct Found<'a> {
    known: Known,
    nodes: Vec<Object<'a>>,
    transitions: Vec<Object<'a>>,
    conditions: Vec<Object<'a>>,
}

impl<'a> Found<'a> {
    fn node(&mut self, object: Object<'a>, depth: usize) -> Result<(), FileError> {
        let id = NodeId(self.nodes.len() as u32);
        if self.known.nodes.insert(object.place(), id).is_some() {
            return damaged("a node is in two places");
        }
        if depth > MOST_NESTING {
            return damaged("its nodes are nested too deeply");
        }
        let children = match object.object("containerToken")? {
            Some(container) => variants(&container, "ChildTokens")?,
            None => Vec::new(),
        };
        let common = inner(&object, "node")?;
        let mut transitions = variants(&common, "Transitions")?;
        transitions.extend(common.object("AnyTransition")?);
        if let Some(machine) = object.object("state_machineToken")? {
            transitions.extend(machine.object("DynamicTransition")?);
            for condition in variants(&machine, "Conditionals")? {
                let id = ConditionId(self.conditions.len() as u32);
                self.known.conditions.entry(condition.place()).or_insert(id);
                if self.known.conditions[&condition.place()] == id {
                    self.conditions.push(condition);
                }
            }
        }
        for transition in transitions {
            let id = TransitionId(self.transitions.len() as u32);
            let at = transition.place();
            if *self.known.transitions.entry(at).or_insert(id) == id {
                self.transitions.push(transition);
            }
        }
        self.nodes.push(object);
        children
            .into_iter()
            .try_for_each(|child| self.node(child, depth + 1))
    }
}

impl Graph {
    pub fn read(tree: &Tree) -> Result<Self, FileError> {
        Self::read_from(&tree.root()?)
    }

    /// Reads a graph that is not the root of its file.
    pub fn read_from(root: &Object) -> Result<Self, FileError> {
        let Some(machine) = root.object("StateMachine")? else {
            return damaged("no state machine");
        };
        let mut found = Found::default();
        let mut slots = Vec::new();
        for (index, slot) in root.list("AnimationSlots")?.iter().enumerate() {
            let slot = slot?;
            found.known.slots.insert(slot.place(), index);
            slots.push(slot.text("Name")?);
        }
        found.node(machine, 0)?;
        let known = &found.known;

        let node = |object: &Object| {
            let kind = kind_of(object)?;
            let container = object.object("containerToken")?;
            Ok(Node {
                common: Part::read(&inner(object, "node")?, known)?,
                container: container.map(|c| Container::read(&c, known)).transpose()?,
                kind: NodeKind::read(&kind, &inner(object, &kind)?, known)?,
            })
        };
        let transition = |object: &Object| {
            let kind = kind_of(object)?;
            Ok(Transition {
                common: Part::read(&inner(object, "transition")?, known)?,
                kind: TransitionKind::read(&kind, &inner(object, &kind)?, known)?,
            })
        };
        let condition = |object: &Object| {
            let kind = kind_of(object)?;
            Ok(Condition {
                common: Part::read(&inner(object, "conditional")?, known)?,
                kind: ConditionKind::read(&kind, &inner(object, &kind)?, known)?,
            })
        };
        let nodes = found.nodes.iter().map(node);
        let transitions = found.transitions.iter().map(transition);
        let conditions = found.conditions.iter().map(condition);
        let sets = root.list("AnimationSets")?;
        let sets = sets.iter().map(|set| AnimationSet::read(&set?));
        Ok(Self {
            root: Some(NodeId(0)),
            nodes: numbered(nodes, NodeId)?,
            transitions: numbered(transitions, TransitionId)?,
            conditions: numbered(conditions, ConditionId)?,
            slots,
            sets: sets.collect::<Result<_, _>>()?,
            model: (root.text("ModelNameHint")?, root.integer("ModelIndexHint")?),
            source_model: (
                root.text("RetargetSourceModelNameHint")?,
                root.integer("RetargetSourceModelIndexHint")?,
            ),
            editor: Extra::read(root, "EditorData")?,
            extra: Extra::read(root, "ExtendedData")?,
        })
    }

    pub fn to_file(&self) -> Result<File, FileError> {
        let mut kinds = Kinds::new();
        let node = [("node", kinds.of::<super::NodeCommon>())];
        let container = kinds.of::<Container>();
        let transition = [("transition", kinds.of::<super::TransitionCommon>())];
        let condition = [("conditional", kinds.of::<super::ConditionCommon>())];
        let root = root_type(&mut kinds);

        let mut whole: HashMap<&'static str, TypeId> = HashMap::new();
        let mut out = Builder::new();
        let mut room = |kinds: &mut Kinds, name, own, parts: &[(&str, TypeId)]| {
            let of = *whole.entry(name).or_insert_with(|| {
                let id = named(&format!("{PREFIX}{name}"), plain(Kind::U32));
                let parts = parts.iter().copied().chain([(name, own)]);
                let parts = parts.map(|(name, of)| Member {
                    of: Some(of),
                    ..named(&format!("{name}Token"), plain(Kind::Reference))
                });
                let members = [id].into_iter().chain(parts).collect();
                kinds.types.add(members)
            });
            let at = out.room(kinds.types.size(of, crate::build::POINTER));
            Made { of, at }
        };
        let mut places = Places::default();
        for (&id, one) in &self.nodes {
            let own = one.kind.part(&mut kinds);
            let mut parts = node.to_vec();
            if one.container.is_some() != one.kind.is_container() {
                let name = one.kind.name();
                return damaged(format!("node {} is no proper {name}", id.0));
            }
            if one.container.is_some() {
                parts.push(("container", container));
            }
            let made = room(&mut kinds, one.kind.name(), own, &parts);
            places.nodes.insert(id, made);
        }
        for (&id, one) in &self.transitions {
            let own = one.kind.part(&mut kinds);
            let made = room(&mut kinds, one.kind.name(), own, &transition);
            places.transitions.insert(id, made);
        }
        for (&id, one) in &self.conditions {
            let own = one.kind.part(&mut kinds);
            let made = room(&mut kinds, one.kind.name(), own, &condition);
            places.conditions.insert(id, made);
        }
        let types = &kinds.types;
        let slot = kinds.known("Slot");
        for (index, name) in self.slots.iter().enumerate() {
            let at = out.room(types.size(slot, crate::build::POINTER));
            let mut fill = Fill::new(&mut out, types, slot, at);
            fill.integer("SlotIndex", index as i32);
            if let Some(name) = name {
                fill.text("Name", name);
            }
            places.slots.push(at);
        }

        let mut id = 0;
        let mut token = |out: &mut Builder, made: Made, name: &str| {
            id += 1;
            let mut fill = Fill::new(out, types, made.of, made.at);
            fill.integer(&format!("{PREFIX}{name}"), id);
        };
        for (id, one) in &self.nodes {
            let made = places.nodes[id];
            token(&mut out, made, one.kind.name());
            let mut fill = Fill::new(&mut out, types, made.of, made.at);
            one.common.write(&mut fill.part("nodeToken"), &places)?;
            if let Some(container) = &one.container {
                container.write(&mut fill.part("containerToken"), &places)?;
            }
            let own = format!("{}Token", one.kind.name());
            one.kind.write(&mut fill.part(&own), &places)?;
        }
        for (id, one) in &self.transitions {
            let made = places.transitions[id];
            token(&mut out, made, one.kind.name());
            let mut fill = Fill::new(&mut out, types, made.of, made.at);
            let common = &mut fill.part("transitionToken");
            one.common.write(common, &places)?;
            let own = format!("{}Token", one.kind.name());
            one.kind.write(&mut fill.part(&own), &places)?;
        }
        for (id, one) in &self.conditions {
            let made = places.conditions[id];
            token(&mut out, made, one.kind.name());
            let mut fill = Fill::new(&mut out, types, made.of, made.at);
            let common = &mut fill.part("conditionalToken");
            one.common.write(common, &places)?;
            let own = format!("{}Token", one.kind.name());
            one.kind.write(&mut fill.part(&own), &places)?;
        }

        let sets = self.sets.iter().map(|set| set.write(&mut out, &kinds));
        let sets: Vec<Place> = sets.collect::<Result<_, _>>()?;
        let Some(&machine) = self.root.and_then(|root| places.nodes.get(&root)) else {
            return damaged("no state machine");
        };
        let at = out.room(types.size(root, crate::build::POINTER));
        let mut fill = Fill::new(&mut out, types, root, at);
        let count = self.nodes.len() + self.transitions.len() + self.conditions.len();
        fill.integer("NumUniqueTokenized", count as i32)
            .variant("StateMachine", machine)
            .references("AnimationSlots", &places.slots)
            .references("AnimationSets", &sets)
            .integer("ModelIndexHint", self.model.1)
            .integer("RetargetSourceModelIndexHint", self.source_model.1)
            .extra("EditorData", &self.editor)
            .extra("ExtendedData", &self.extra);
        for (name, text) in [
            ("ModelNameHint", &self.model.0),
            ("RetargetSourceModelNameHint", &self.source_model.0),
        ] {
            if let Some(text) = text {
                fill.text(name, text);
            }
        }
        let of = out.of(types, root);
        let mut file = out.finish(of, at);
        file.type_tag = TYPE_TAG;
        Ok(file)
    }
}

fn numbered<I: Ord, T>(
    items: impl Iterator<Item = Result<T, FileError>>,
    id: impl Fn(u32) -> I,
) -> Result<std::collections::BTreeMap<I, T>, FileError> {
    (0..)
        .zip(items)
        .map(|(i, item)| Ok((id(i), item?)))
        .collect()
}

/// The type of what a graph's file has as its root, with the standard ones.
pub(crate) fn types() -> (Types, TypeId) {
    let mut kinds = Kinds::new();
    let root = root_type(&mut kinds);
    (kinds.types, root)
}

fn root_type(kinds: &mut Kinds) -> TypeId {
    let of = |name: &str, kind, of| {
        let member = named(name, plain(kind));
        Member {
            of: Some(of),
            ..member
        }
    };
    let one = |name: &str, kind| named(name, plain(kind));
    let slot = slot(kinds);
    let source = kinds.named("Source", |_| {
        vec![
            one("SourceFilename", Kind::Text),
            one("ExpectedAnimCount", Kind::I32),
            one("AnimCRC", Kind::U32),
            one("SourceInfo", Kind::Empty),
        ]
    });
    let clip = kinds.named("Clip", |_| {
        vec![
            of("SourceReference", Kind::Reference, source),
            one("AnimationIndex", Kind::I32),
            one("ExpectedName", Kind::Text),
        ]
    });
    let set = kinds.named("Set", |_| {
        vec![
            one("Name", Kind::Text),
            of("SourceFileReferences", Kind::References, source),
            of("AnimationSpecs", Kind::Array, clip),
        ]
    });
    kinds.named("Root", |_| {
        vec![
            one("NumUniqueTokenized", Kind::I32),
            one("StateMachine", Kind::Variant),
            of("AnimationSlots", Kind::References, slot),
            of("AnimationSets", Kind::References, set),
            one("ModelNameHint", Kind::Text),
            one("ModelIndexHint", Kind::I32),
            one("RetargetSourceModelNameHint", Kind::Text),
            one("RetargetSourceModelIndexHint", Kind::I32),
            one("EditorData", Kind::Variant),
            one("ExtendedData", Kind::Variant),
        ]
    })
}

impl AnimationSet {
    fn read(object: &Object) -> Result<Self, FileError> {
        let mut known = HashMap::new();
        let mut sources = Vec::new();
        for (index, source) in object.list("SourceFileReferences")?.iter().enumerate() {
            let source = source?;
            known.insert(source.place(), index);
            sources.push(Source {
                path: source.text("SourceFilename")?,
                count: source.integer("ExpectedAnimCount")?,
                checksum: source.integer("AnimCRC")? as u32,
            });
        }
        let clips = object.list("AnimationSpecs")?;
        let clips = clips.iter().map(|clip| {
            let clip = clip?;
            let source = match clip.object("SourceReference")? {
                Some(source) => match known.get(&source.place()) {
                    Some(&source) => Some(source),
                    None => return damaged("a slot has an unlisted animation file"),
                },
                None => None,
            };
            Ok(Clip {
                source,
                animation: clip.integer("AnimationIndex")?,
                name: clip.text("ExpectedName")?,
            })
        });
        Ok(Self {
            name: object.text("Name")?,
            clips: clips.collect::<Result<_, _>>()?,
            sources,
        })
    }

    fn write(&self, out: &mut Builder, kinds: &Kinds) -> Result<Place, FileError> {
        let types = &kinds.types;
        let mut places = Vec::new();
        for source in &self.sources {
            let of = kinds.known("Source");
            let at = out.room(types.size(of, crate::build::POINTER));
            let mut fill = Fill::new(out, types, of, at);
            fill.integer("ExpectedAnimCount", source.count)
                .integer("AnimCRC", source.checksum as i32);
            if let Some(path) = &source.path {
                fill.text("SourceFilename", path);
            }
            places.push(at);
        }
        let of = kinds.known("Set");
        let at = out.room(types.size(of, crate::build::POINTER));
        let mut fill = Fill::new(out, types, of, at);
        if let Some(name) = &self.name {
            fill.text("Name", name);
        }
        fill.references("SourceFileReferences", &places);
        let lost = |clip: &&Clip| clip.source.is_some_and(|source| source >= places.len());
        if self.clips.iter().any(|clip| lost(&clip)) {
            return damaged("a clip's source is not in its set");
        }
        fill.each("AnimationSpecs", &self.clips, |fill, clip| {
            fill.reference("SourceReference", clip.source.map(|source| places[source]))
                .integer("AnimationIndex", clip.animation);
            if let Some(name) = &clip.name {
                fill.text("ExpectedName", name);
            }
        });
        Ok(at)
    }
}
