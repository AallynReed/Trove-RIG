//! What moves.

use std::path::Path;

use crate::Outcome;
use crate::args::Args;
use crate::job::{self, Job, text};

pub fn no_texts(job: &mut Job, _: &Args) -> Outcome {
    job.scene()?.remove_text_tracks();
    Ok(())
}

pub fn no_vectors(job: &mut Job, _: &Args) -> Outcome {
    job.scene()?.remove_vector_tracks();
    Ok(())
}

pub fn no_resting(args: &Args) -> Outcome {
    let [model, animation] = args.two_files("a model and an animation")?;
    let output = args.need("output")?;
    let models = job::read_scene(model)?;
    let mut job = Job::open(animation)?;
    for name in job.scene()?.remove_resting_tracks(&models) {
        job.warn(format!("{model} has no model for the tracks of {name}"));
    }
    job.save(Path::new(output))
}

/// Such as `head_JNT:0.5`.
fn stand_in(value: &str) -> Outcome<(&str, f32)> {
    let found = value.rsplit_once(':');
    let found = found.and_then(|(bone, size)| Some((bone, size.parse().ok()?)));
    let found = found.filter(|(_, size): &(&str, f32)| *size > 0.0 && size.is_finite());
    found.ok_or_else(|| format!("--stand-in looks like bone:0.5, not {value}"))
}

pub fn lod(args: &Args) -> Outcome {
    let [model, animation] = args.two_files("a model and an animation")?;
    let output = args.need("output")?;
    let mut models = job::read_scene(model)?;
    if args.all("stand-in").next().is_some() {
        let path = args.need("stand-in-model")?;
        let other = job::read_scene(path)?;
        let shape = other.meshes.first();
        let shape = shape.ok_or_else(|| format!("{path} has no mesh"))?;
        for value in args.all("stand-in") {
            let (bone, size) = stand_in(value)?;
            let added = models.add_stand_in(shape, bone, size);
            added.map_err(|_| format!("the first model of {model} has no bone {bone}"))?;
        }
    }
    let mut job = Job::open(animation)?;
    let scene = job.scene()?;
    if scene.animations.is_empty() {
        return Err(format!("{animation} has no animation"));
    }
    if scene.measure_tracks(&models) == 0 {
        return Err(format!("{model} has no model with meshes for {animation}"));
    }
    job.save(Path::new(output))
}

pub fn add_note(job: &mut Job, args: &Args) -> Outcome {
    let group = args.need("track-group")?;
    let (track, note) = (args.need("track")?, args.need("text")?);
    args.need("time")?;
    let time: f32 = args.number("time")?.unwrap_or_default();
    let [animation] = job.scene()?.animations.as_mut_slice() else {
        return Err("it doesn't have exactly one animation".to_string());
    };
    let Some(place) = animation.group_for_model(group) else {
        return Err(format!("there are no tracks for {group}"));
    };
    animation.groups[place].add_note(track, time, note);
    Ok(())
}

pub fn threshold(job: &mut Job, args: &Args) -> Outcome {
    let threshold: f32 = args.number("threshold")?.unwrap_or(0.5);
    let into = args.need("track-name")?;
    args.need("track")?;
    let names: Vec<&str> = args.all("track").collect();
    let mut found = 0;
    for animation in &mut job.scene()?.animations {
        let (duration, step) = (animation.duration, animation.time_step);
        for group in &mut animation.groups {
            let made = group.notes_from_vectors(&names, threshold, into, duration, step);
            found += made.map_err(text)?;
        }
    }
    match found {
        0 => Err(format!("there is no vector track {}", names.join(", "))),
        _ => Ok(()),
    }
}
