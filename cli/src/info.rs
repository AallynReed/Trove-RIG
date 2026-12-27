//! What is in a file, in words.

use trove_rig::bundle::Bundle;
use trove_rig::compression::Compression;
use trove_rig::graph::Graph;
use trove_rig::{File, Scene, Strings, Tree};

use crate::Outcome;
use crate::args::Args;
use crate::job;

pub fn info(args: &Args) -> Outcome {
    if args.files.is_empty() {
        return Err("there is no file to look at".to_string());
    }
    for (i, path) in args.files.iter().enumerate() {
        if i > 0 {
            println!();
        }
        let file = job::read(path)?;
        println!("{path}");
        storage(&file);
        let tree = Tree::new(&file);
        let bundle = Bundle::read(&tree).unwrap_or_default();
        if bundle != Bundle::default() {
            for (name, scene) in &bundle.scenes {
                println!("  file {name}");
                scene_info(scene);
            }
            for (name, graph) in &bundle.graphs {
                println!("  file {name}");
                graph_info(graph);
            }
        } else if let Ok(graph) = Graph::read(&tree) {
            graph_info(&graph);
        } else if let Ok(strings) = Strings::read(&file).and_then(|s| match s.texts.len() {
            0 => Err(trove_rig::FileError::Unknown),
            _ => Ok(s),
        }) {
            println!("  text database with {} texts", strings.texts.len());
        } else {
            let scene = Scene::open(&file).map_err(|error| format!("{path}: {error}"))?;
            scene_info(&scene);
        }
    }
    Ok(())
}

fn storage(file: &File) {
    let platform = file.platform;
    println!(
        "  version {}, {} bit, {} endian",
        file.version,
        platform.pointer_size * 8,
        if platform.big_endian { "big" } else { "little" },
    );
    for (i, section) in file.sections.iter().enumerate() {
        if section.data.is_empty() {
            continue;
        }
        let packing = match section.compression {
            Compression::None => "unpacked",
            Compression::Oodle0 => "Oodle 0",
            Compression::Oodle1 => "Oodle 1",
            Compression::BitKnit => "BitKnit",
            Compression::BitKnit2 => "BitKnit 2",
        };
        let (size, alignment) = (section.data.len(), section.alignment);
        println!("  section {i}: {size} bytes, {packing}, alignment {alignment}");
    }
}

fn graph_info(graph: &Graph) {
    println!(
        "  state graph with {} nodes, {} transitions, {} animation sets",
        graph.nodes.len(),
        graph.transitions.len(),
        graph.sets.len()
    );
    for source in graph.sets.iter().flat_map(|set| &set.sources) {
        println!(
            "  source {}",
            source.path.as_deref().unwrap_or("without a path")
        );
    }
}

fn scene_info(scene: &Scene) {
    if let Some(tool) = &scene.tool {
        let [major, minor] = tool.version;
        println!("  made with {} {major}.{minor}", tool.name);
        println!("  {} units per meter", tool.axes.units_per_meter);
    }
    if !scene.source.is_empty() {
        println!("  from {}", scene.source);
    }
    for model in &scene.models {
        println!("  model {}: {} meshes", model.name, model.meshes.len());
    }
    for skeleton in &scene.skeletons {
        println!(
            "  skeleton {}: {} bones",
            skeleton.name,
            skeleton.bones.len()
        );
    }
    for mesh in &scene.meshes {
        let vertices = mesh.vertices.map_or(0, |i| scene.vertices[i].rows.len());
        let indices = mesh
            .topology
            .map_or(0, |i| scene.topologies[i].indices.len());
        println!(
            "  mesh {}: {vertices} vertices, {} triangles, {} bones",
            mesh.name,
            indices / 3,
            mesh.bones.len()
        );
    }
    for material in &scene.materials {
        println!("  material {}", material.name);
    }
    for texture in &scene.textures {
        let (width, height) = (texture.width, texture.height);
        println!("  texture {}: {width} x {height}", texture.file_name);
    }
    for animation in &scene.animations {
        println!(
            "  animation {}: {:.3} seconds",
            animation.name, animation.duration
        );
        animation.groups.iter().for_each(group_info);
    }
    scene.track_groups.iter().for_each(group_info);
}

fn group_info(group: &trove_rig::animation::TrackGroup) {
    println!(
        "    tracks for {}: {} bones, {} vectors, {} texts",
        group.name,
        group.tracks.len(),
        group.vectors.len(),
        group.texts.len()
    );
}
