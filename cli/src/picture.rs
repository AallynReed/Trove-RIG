//! Textures.

use std::path::Path;

use image::ImageReader;
use trove_rig::Scene;
use trove_rig::material::{PixelLayout, Texture};
use trove_rig::texture::{Filter, Packing, Picture};

use crate::args::Args;
use crate::job::{self, Job, text};
use crate::{Outcome, warn};

pub fn levels(job: &mut Job, _: &Args) -> Outcome {
    let mut skipped = Vec::new();
    for texture in &mut job.scene()?.textures {
        if texture.images.len() > 1 {
            skipped.push(texture.file_name.clone());
        }
        texture.add_levels().map_err(text)?;
    }
    for name in skipped {
        job.warn(format!("{name} has several images and stays as it is"));
    }
    Ok(())
}

fn packing(args: &Args) -> Outcome<Packing> {
    let compression = args.number::<usize>("compression")?;
    let format = args.find("format").unwrap_or("Bink");
    let bink = |alpha| Packing::Bink {
        compression: compression.unwrap_or(8),
        alpha,
        plain: false,
    };
    let raw = |bits| Packing::Raw {
        layout: PixelLayout::rgba(bits),
        align: 1,
    };
    let packing = match format.to_ascii_lowercase().as_str() {
        "bink" => bink(false),
        "binkalpha" => bink(true),
        "s3tc" => Packing::BlocksBest,
        "rawrgb" => raw([8, 8, 8, 0]),
        "rawrgba" => raw([8; 4]),
        _ => {
            return Err(format!(
                "--format is Bink, BinkAlpha, S3TC, RawRGB or RawRGBA, not {format}"
            ));
        }
    };
    match (compression, packing) {
        (Some(0), _) => Err("--compression has to be more than 0".to_string()),
        (Some(_), Packing::Bink { .. }) | (None, _) => Ok(packing),
        _ => Err("--compression is only for Bink".to_string()),
    }
}

fn load(path: &str) -> Outcome<Picture> {
    let opened = ImageReader::open(path).and_then(ImageReader::with_guessed_format);
    let opened = opened.map_err(|error| format!("{path}: {error}"))?;
    let decoded = opened
        .decode()
        .map_err(|error| format!("{path}: {error}"))?;
    let pixels = decoded.to_rgba8();
    Ok(Picture {
        width: pixels.width() as usize,
        height: pixels.height() as usize,
        pixels: pixels.pixels().map(|pixel| pixel.0).collect(),
    })
}

/// Pictures with a name that is there already take its place.
pub fn add(args: &Args) -> Outcome {
    let database = args.need("database")?;
    args.need("add")?;
    let packing = packing(args)?;
    let mut added = Vec::new();
    for path in args.all("add") {
        let picture = load(path)?;
        let size = [picture.width, picture.height];
        let packed = Texture::pack(size, &[picture], 1, Filter::default(), packing);
        let packed = packed.map_err(|error| format!("{path}: {error}"))?;
        added.push(Texture {
            file_name: path.to_string(),
            ..packed
        });
    }
    let into = |scene: &mut Scene| {
        for texture in added {
            let same = |old: &&mut Texture| old.file_name.eq_ignore_ascii_case(&texture.file_name);
            match scene.textures.iter_mut().find(same) {
                Some(old) => *old = texture,
                None => scene.textures.push(texture),
            }
        }
        scene
            .textures
            .sort_by_cached_key(|t| t.file_name.to_ascii_lowercase());
    };
    if Path::new(database).exists() {
        let mut job = Job::open(database)?;
        let own = job.scene()?;
        // Sorting would mix up what the materials refer to.
        if !own.materials.is_empty() {
            return Err(format!("{database} has more than textures"));
        }
        into(own);
        return job.save(Path::new(database));
    }
    warn(format!("{database} is new"));
    let mut scene = Scene::default();
    into(&mut scene);
    let data = scene.build().and_then(|file| file.write()).map_err(text)?;
    job::write(Path::new(database), &data)
}
