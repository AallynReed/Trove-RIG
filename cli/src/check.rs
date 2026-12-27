//! Commands that only look, and fail if something isn't right.

use std::path::Path;

use trove_rig::Tree;
use trove_rig::graph::Graph;
use trove_rig::transform::SCALE_SHEAR;

use crate::Outcome;
use crate::args::Args;
use crate::job;

pub fn scale_shear(args: &Args) -> Outcome {
    let mut found = 0;
    for path in &args.files {
        let scene = job::read_scene(path)?;
        let mut say = |what: &str, owner: &str, name: &str| {
            found += 1;
            println!("{path}: {what} {name} of {owner} is scaled");
        };
        for skeleton in &scene.skeletons {
            for bone in skeleton.bones.iter().filter(|b| b.local.has(SCALE_SHEAR)) {
                say("bone", &skeleton.name, &bone.name);
            }
        }
        let groups = scene.animations.iter().flat_map(|a| &a.groups);
        for group in groups.chain(&scene.track_groups) {
            let scaled = |track: &&trove_rig::animation::Track| !track.scale_shear.is_identity();
            for track in group.tracks.iter().filter(scaled) {
                say("track", &group.name, &track.name);
            }
        }
    }
    match found {
        0 => Ok(()),
        1 => Err("1 thing is scaled".to_string()),
        _ => Err(format!("{found} things are scaled")),
    }
}

pub fn sources(args: &Args) -> Outcome {
    let mut wrong = 0;
    for path in &args.files {
        let file = job::read(path)?;
        let graph = Graph::read(&Tree::new(&file)).map_err(|error| format!("{path}: {error}"))?;
        let own = Path::new(path).parent().unwrap_or(Path::new(""));
        let folder = args.find("folder").map_or(own, Path::new);
        for source in graph.sets.iter().flat_map(|set| &set.sources) {
            let Some(name) = &source.path else { continue };
            // 0 means that it was never looked at.
            if source.checksum == 0 || source.count == 0 {
                continue;
            }
            let from = folder.join(name.replace('\\', "/"));
            let scene = job::read_scene(&from.to_string_lossy())?;
            if source.fits(&scene.animations) {
                continue;
            }
            wrong += 1;
            println!("{path}: the animations in {name} have changed");
        }
    }
    match wrong {
        0 => Ok(()),
        1 => Err("1 file has changed".to_string()),
        _ => Err(format!("{wrong} files have changed")),
    }
}
