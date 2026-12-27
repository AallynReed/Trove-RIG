//! Many files in one.

use std::fs;
use std::path::Path;

use trove_rig::Tree;
use trove_rig::bundle::Bundle;
use trove_rig::graph::Graph;

use crate::Outcome;
use crate::args::Args;
use crate::batch::words;
use crate::job::{self, text};

pub fn create(args: &Args) -> Outcome {
    let list = args.need("file-list")?;
    let output = args.need("output")?;
    let lines = fs::read_to_string(list).map_err(|error| format!("{list}: {error}"))?;
    let mut bundle = Bundle::default();
    for (number, line) in lines.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let wrong = || format!("{list}: line {} should look like: GR2 a.gr2", number + 1);
        let words = words(line).map_err(|_| wrong())?;
        let [kind, path] = words.as_slice() else {
            return Err(wrong());
        };
        match kind.to_ascii_lowercase().as_str() {
            "gr2" => bundle.scenes.push((path.clone(), job::read_scene(path)?)),
            "gsf" => {
                let file = job::read(path)?;
                let graph = Graph::read(&Tree::new(&file));
                let graph = graph.map_err(|error| format!("{path}: {error}"))?;
                bundle.graphs.push((path.clone(), graph));
            }
            _ => return Err(wrong()),
        }
    }
    let data = bundle.to_file().and_then(|file| file.write());
    job::write(Path::new(output), &data.map_err(text)?)
}
