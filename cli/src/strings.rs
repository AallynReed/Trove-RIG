//! Texts that several files share.

use std::path::Path;

use trove_rig::Strings;

use crate::Outcome;
use crate::args::Args;
use crate::job::{self, Job, text};

fn open(path: &str) -> Outcome<Strings> {
    let file = job::read(path)?;
    Strings::read(&file).map_err(|error| format!("{path}: {error}"))
}

pub fn extract(args: &Args) -> Outcome {
    let database = args.need("database")?;
    if args.files.is_empty() {
        return Err("there is no file to take texts from".to_string());
    }
    let mut files = Vec::new();
    for path in &args.files {
        files.push(job::read(path)?);
    }
    let strings = Strings::gather(&files).map_err(text)?;
    let strings = match Path::new(database).exists() {
        true => strings.with(&open(database)?),
        false => strings,
    };
    let data = strings.to_file().write().map_err(text)?;
    job::write(Path::new(database), &data)?;
    println!("{} texts in {database}", strings.texts.len());
    Ok(())
}

pub fn remap(job: &mut Job, args: &Args) -> Outcome {
    let strings = open(args.need("database")?)?;
    job.close(|file, layout| strings.take_from(file, layout))
}

pub fn restore(job: &mut Job, args: &Args) -> Outcome {
    let strings = open(args.need("database")?)?;
    job.close(|file, layout| strings.give_back(file, layout))
}
