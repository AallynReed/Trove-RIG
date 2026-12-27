//! Many files in one, which load at once and share their types and texts.

use std::collections::HashMap;

use crate::build::{Builder, ObjectBuilder, after};
use crate::compression::Compression;
use crate::error::{FileError, damaged};
use crate::file::{File, Platform};
use crate::graph::{self, Graph};
use crate::layout::Layout;
use crate::scene::Scene;
use crate::tree::{Kind, Tree};
use crate::types::{Member, TypeId, Types};

/// Has the versions of the types for scenes and graphs in it.
const TAG: u32 = 0x8239_3b40;

/// Scenes and state graphs with the names they had as files, in the order that a program asks for them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bundle {
    pub scenes: Vec<(String, Scene)>,
    pub graphs: Vec<(String, Graph)>,
}

/// A list of names and what they stand for.
fn list(
    out: &mut Builder,
    types: &mut Types,
    whole: &mut ObjectBuilder,
    [name, inner]: [&str; 2],
    of: TypeId,
    files: Vec<(&str, File)>,
) {
    let member = |name: &str, kind, of| Member {
        name: Some(name.to_string()),
        kind,
        of,
        width: 0,
        extra: [0; 3],
    };
    let entry = types.add(vec![
        member("Filename", Kind::Text, None),
        member(inner, Kind::Reference, Some(of)),
    ]);
    let size = types.size(entry, 8);
    let at = out.room(size * files.len());
    for (i, (name, file)) in files.iter().enumerate() {
        let own = after(at, i * size);
        let text = out.text(name.as_bytes());
        out.point(own, text);
        let (_, root) = out.merge(file);
        out.point(after(own, 8), root);
    }
    whole.array(name, entry, (!files.is_empty()).then_some(at), files.len());
}

impl Bundle {
    pub fn read(tree: &Tree) -> Result<Self, FileError> {
        let root = tree.root()?;
        let entries = |name: &str, inner: &str| {
            let entries = root.list(name)?;
            let entries = entries.iter().map(|entry| {
                let entry = entry?;
                let name = entry.text("Filename")?.unwrap_or_default();
                match entry.object(inner)? {
                    Some(object) => Ok((name, object)),
                    None => damaged("a name without a file"),
                }
            });
            entries.collect::<Result<Vec<_>, FileError>>()
        };
        let scenes = entries("GR2Files", "FileInfo")?.into_iter();
        let scenes = scenes.map(|(name, object)| Ok((name, Scene::read(&object)?)));
        let graphs = entries("GSFFiles", "CharacterInfo")?.into_iter();
        let graphs = graphs.map(|(name, object)| Ok((name, Graph::read_from(&object)?)));
        Ok(Self {
            scenes: scenes.collect::<Result<_, FileError>>()?,
            graphs: graphs.collect::<Result<_, FileError>>()?,
        })
    }

    pub fn to_file(&self) -> Result<File, FileError> {
        let (mut types, graph) = graph::file::types();
        let info = types.named("FileInfo").expect("a standard type");
        let scenes = self.scenes.iter();
        let scenes = scenes.map(|(name, scene)| Ok((name.as_str(), scene.build()?)));
        let scenes = scenes.collect::<Result<Vec<_>, FileError>>()?;
        let graphs = self.graphs.iter();
        let graphs = graphs.map(|(name, graph)| Ok((name.as_str(), graph.to_file()?)));
        let graphs = graphs.collect::<Result<Vec<_>, FileError>>()?;
        let mut out = Builder::new();
        let mut whole = ObjectBuilder::new();
        let names = ["GR2Files", "FileInfo"];
        list(&mut out, &mut types, &mut whole, names, info, scenes);
        let names = ["GSFFiles", "CharacterInfo"];
        list(&mut out, &mut types, &mut whole, names, graph, graphs);
        let made = whole.finish(&mut out, &mut types);
        let of = out.of(&types, made.of);
        let mut file = out.finish(of, made.at);
        // Programs take a file with the newest tag as it is, and convert others by the names of the members, which
        // graphs need.
        file.type_tag = TAG + u32::from(self.graphs.is_empty());
        let layout = Layout {
            platform: Platform::new(8, false),
            sections: vec![(Compression::None, 4)],
            types: 0,
            objects: 0,
            chosen: HashMap::new(),
            keep: false,
        };
        layout.apply(&file)
    }
}
