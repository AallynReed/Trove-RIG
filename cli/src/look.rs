//! Models, meshes and which way is up.

use trove_rig::axes::Axes;

use crate::Outcome;
use crate::args::Args;
use crate::job::{Job, text};

fn axis(args: &Args, name: &'static str, otherwise: [f32; 3]) -> Outcome<[f32; 3]> {
    let Some(value) = args.find(name) else {
        return Ok(otherwise);
    };
    Ok(match value.to_ascii_lowercase().as_str() {
        "x" | "posx" => [1.0, 0.0, 0.0],
        "y" | "posy" => [0.0, 1.0, 0.0],
        "z" | "posz" => [0.0, 0.0, 1.0],
        "negx" => [-1.0, 0.0, 0.0],
        "negy" => [0.0, -1.0, 0.0],
        "negz" => [0.0, 0.0, -1.0],
        _ => {
            return Err(format!(
                "--{name} is PosX, NegX, PosY and so on, not {value}"
            ));
        }
    })
}

pub fn transform(job: &mut Job, args: &Args) -> Outcome {
    let units: f32 = args.number("units-per-meter")?.unwrap_or(1.0);
    if !(units > 0.0 && units.is_finite()) {
        return Err("--units-per-meter has to be more than 0".to_string());
    }
    let axes = Axes {
        units_per_meter: units,
        origin: [0.0; 3],
        right: axis(args, "right", [1.0, 0.0, 0.0])?,
        up: axis(args, "up", [0.0, 1.0, 0.0])?,
        back: axis(args, "back", [0.0, 0.0, 1.0])?,
    };
    job.scene()?.change_axes(&axes).map_err(text)
}

pub fn short_indices(job: &mut Job, _: &Args) -> Outcome {
    match job.scene()?.shorten_indices() {
        0 => {}
        long => job.warn(format!(
            "{long} of its meshes have too many vertices for 16 bits"
        )),
    }
    Ok(())
}

pub fn bind(job: &mut Job, _: &Args) -> Outcome {
    let scene = job.scene()?;
    let unclear = scene.bind_meshes();
    let names = unclear.iter().map(|&mesh| scene.meshes[mesh].name.clone());
    for name in names.collect::<Vec<_>>() {
        job.warn(format!("mesh {name} fits more than one model"));
    }
    Ok(())
}
