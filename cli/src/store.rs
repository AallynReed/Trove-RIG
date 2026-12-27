//! How a file is stored. What is in it stays the same.

use trove_rig::compression::Compression;
use trove_rig::graph::Graph;
use trove_rig::{Layout, Tree};

use crate::Outcome;
use crate::args::Args;
use crate::job::{Job, text};

fn pack(job: &mut Job, compression: Compression) -> Outcome {
    let sections = job.layout.sections.iter_mut();
    sections.for_each(|section| section.0 = compression);
    Ok(())
}

pub fn compress(job: &mut Job, _: &Args) -> Outcome {
    pack(job, Compression::BitKnit2)
}

pub fn compress_bitknit(job: &mut Job, _: &Args) -> Outcome {
    pack(job, Compression::BitKnit)
}

pub fn compress_oodle1(job: &mut Job, _: &Args) -> Outcome {
    pack(job, Compression::Oodle1)
}

pub fn decompress(job: &mut Job, _: &Args) -> Outcome {
    pack(job, Compression::None)
}

pub fn platform(job: &mut Job, args: &Args) -> Outcome {
    let (pointer, endian) = (args.find("pointer"), args.find("endian"));
    if pointer.is_none() && endian.is_none() {
        return Err("--pointer or --endian is missing".to_string());
    }
    let platform = &mut job.layout.platform;
    match pointer {
        None => {}
        Some("32") => platform.pointer_size = 4,
        Some("64") => platform.pointer_size = 8,
        Some(other) => return Err(format!("--pointer is 32 or 64, not {other}")),
    }
    match endian.map(str::to_ascii_lowercase).as_deref() {
        None => {}
        Some("little") => platform.big_endian = false,
        Some("big") => platform.big_endian = true,
        Some(other) => return Err(format!("--endian is little or big, not {other}")),
    }
    Ok(())
}

fn power_of_two(args: &Args) -> Outcome<u32> {
    args.need("align")?;
    let size = args.number::<u32>("align")?;
    let size = size.filter(|size| *size >= 4 && size.is_power_of_two());
    size.ok_or_else(|| "--align is a power of two from 4 up".to_string())
}

pub fn blocks(job: &mut Job, args: &Args) -> Outcome {
    job.blocks = power_of_two(args)? as usize;
    Ok(())
}

pub fn alignment(job: &mut Job, args: &Args) -> Outcome {
    let size = power_of_two(args)?;
    args.need("section")?;
    let count = job.layout.sections.len();
    for section in args.all("section") {
        let place = section.parse::<usize>().ok();
        let known = place.and_then(|place| job.layout.sections.get_mut(place));
        let Some(known) = known else {
            return Err(format!(
                "there is no section {section}, only 0 to {}",
                count - 1
            ));
        };
        known.1 = size;
    }
    Ok(())
}

pub fn sections(job: &mut Job, _: &Args) -> Outcome {
    job.scene().map(|_| ())
}

pub fn touch(job: &mut Job, _: &Args) -> Outcome {
    let tree = Tree::new(&job.file);
    if let Ok(graph) = Graph::read(&tree) {
        job.file = graph.to_file().map_err(text)?;
        job.layout = Layout {
            platform: job.layout.platform,
            ..Layout::of(&job.file)
        };
        return Ok(());
    }
    let root = tree.root().map_err(text)?;
    let first = root.structure().fields.first();
    match first.and_then(|field| field.name.as_deref()) {
        Some("ArtToolInfo") => job.scene().map(|_| ()),
        _ => Err("it has neither models and animations nor a state graph".to_string()),
    }
}
