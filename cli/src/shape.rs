//! What meshes are made of.

use trove_rig::Types;

use crate::Outcome;
use crate::args::Args;
use crate::job::{Job, text};

pub fn split(job: &mut Job, args: &Args) -> Outcome {
    args.need("bone-limit")?;
    let limit = args.number::<usize>("bone-limit")?;
    let limit = limit.filter(|&limit| limit > 0);
    let limit = limit.ok_or("--bone-limit has to be more than 0")?;
    let number = match args.find("mod-name") {
        None => false,
        Some(value) => match value.to_ascii_lowercase().as_str() {
            "yes" | "true" | "1" => true,
            "no" | "false" | "0" => false,
            _ => return Err(format!("--mod-name is yes or no, not {value}")),
        },
    };
    job.scene()?.split_meshes(limit, number).map_err(text)
}

pub fn order(job: &mut Job, _: &Args) -> Outcome {
    job.scene()?.order_triangles().map_err(text)
}

pub fn tangents(job: &mut Job, _: &Args) -> Outcome {
    let scene = job.scene()?;
    let without = scene.make_tangents().map_err(text)?;
    let names = without.iter().map(|&mesh| scene.meshes[mesh].name.clone());
    for name in names.collect::<Vec<_>>() {
        job.warn(format!(
            "mesh {name} has no normals or texture coordinates to make tangents from"
        ));
    }
    Ok(())
}

pub fn vertices(job: &mut Job, args: &Args) -> Outcome {
    let format = args.need("format")?;
    let mut types = Types::new();
    let of = types.add_vertex(&format.to_ascii_uppercase());
    let of = of.ok_or_else(|| format!("--format looks like PWNT3232, not {format}"))?;
    let columns = types.members(of).to_vec();
    job.scene()?.set_vertex_format(&columns);
    Ok(())
}
