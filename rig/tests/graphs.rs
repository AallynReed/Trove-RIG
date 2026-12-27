//! Reads state graphs, writes them and looks whether anything got lost.

mod common;
#[path = "common/same.rs"]
mod same;

use std::collections::HashSet;
use std::fs;

use trove_rig::graph::Graph;
use trove_rig::{File, Limits, Tree};

use same::compare;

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
