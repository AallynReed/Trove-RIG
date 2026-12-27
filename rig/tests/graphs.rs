//! Reads state graphs, writes them and looks whether anything got lost.

mod common;

use std::collections::HashSet;
use std::fs;

use trove_rig::graph::Graph;
use trove_rig::{File, Kind, Limits, Object, Tree};

/// Goes through both files side by side. Everything in the first has to be in the second.
fn compare(old: &Object, new: &Object, seen: &mut HashSet<(u32, u32)>) -> Result<(), String> {
    if !seen.insert((old.place().section, old.place().offset)) {
        return Ok(());
    }
    for field in &old.structure().fields {
        let name = field.name.as_deref().unwrap_or_default();
        let unused = ["Dummy", "DummyMember", "Placeholder", "NumUniqueTokenized"];
        if unused.contains(&name) || name.starts_with("ContextUID_") {
            continue;
        }
        let mut others = new.structure().fields.iter();
        let Some(other) = others.find(|f| f.name.as_deref() == Some(name)) else {
            return Err(format!("{name} is missing"));
        };
        if other.kind != field.kind || other.array_width.max(1) != field.array_width.max(1) {
            return Err(format!(
                "{name} is {:?} x {}",
                other.kind, other.array_width
            ));
        }
        let failed = |error| format!("{name}: {error}");
        match field.kind {
            Kind::Text => {
                if old.text(name).map_err(failed)? != new.text(name).map_err(failed)? {
                    return Err(format!("{name} differs"));
                }
            }
            Kind::Reference | Kind::Variant | Kind::Inline => {
                let (a, b) = (old.object(name).unwrap(), new.object(name).unwrap());
                match (a, b) {
                    (Some(a), Some(b)) => {
                        compare(&a, &b, seen).map_err(|error| format!("{name}, {error}"))?;
                    }
                    (None, None) => {}
                    (a, _) => return Err(format!("{name}: {} before", a.is_some())),
                }
            }
            Kind::Array | Kind::References => {
                let (a, b) = (old.list(name).unwrap(), new.list(name).unwrap());
                if a.len() != b.len() {
                    return Err(format!("{name} has {} and not {}", b.len(), a.len()));
                }
                for (a, b) in a.iter().zip(b.iter()) {
                    let (a, b) = (a.unwrap(), b.unwrap());
                    seen.remove(&(a.place().section, a.place().offset));
                    compare(&a, &b, seen).map_err(|error| format!("{name}, {error}"))?;
                }
            }
            Kind::Empty => {}
            Kind::F32 if field.array_width > 1 => {
                let same = match field.array_width {
                    3 => old.floats::<3>(name).unwrap() == new.floats(name).unwrap(),
                    16 => old.floats::<16>(name).unwrap() == new.floats(name).unwrap(),
                    width => return Err(format!("{name} has {width} numbers")),
                };
                if !same {
                    return Err(format!("{name} differs"));
                }
            }
            Kind::F32 => {
                let bits = |object: &Object| object.number(name).unwrap().map(f32::to_bits);
                if bits(old) != bits(new) {
                    return Err(format!("{name} differs"));
                }
            }
            _ => {
                let (a, b) = (old.integer(name).unwrap(), new.integer(name).unwrap());
                // Some files have rubbish for true.
                if a != b && !(b == 1 && name == "UseAnimEvents") {
                    return Err(format!("{name} is {b} and not {a}"));
                }
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "needs GRANNY_FILES"]
fn graphs_there_and_back() {
    let (mut good, mut bad) = (0, Vec::new());
    let read = |data: &[u8]| File::read(data, Limits::default()).unwrap();
    for path in common::files_with("gsf") {
        let file = read(&fs::read(&path).unwrap());
        let tree = Tree::with_budget(&file, usize::MAX);
        let result = Graph::read(&tree)
            .map_err(|error| error.to_string())
            .and_then(|graph| {
                let written = graph.to_file().map_err(|error| error.to_string())?;
                let written = read(&written.write().unwrap());
                let again = Tree::with_budget(&written, usize::MAX);
                let back = Graph::read(&again).map_err(|error| error.to_string())?;
                if back != graph {
                    let texts = [&graph, &back].map(|graph| format!("{graph:#?}"));
                    let mut lines = texts[0].lines().zip(texts[1].lines());
                    return Err(format!("{:?}", lines.find(|(a, b)| a != b)));
                }
                let (old, new) = (tree.root().unwrap(), again.root().unwrap());
                compare(&old, &new, &mut HashSet::new())
            });
        match result {
            Ok(()) => good += 1,
            Err(error) => bad.push((path, error)),
        }
    }
    common::finish("graphs", good, &bad);
}
