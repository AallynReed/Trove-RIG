//! Leaving things out, renaming them and putting files together.

use std::path::Path;

use trove_rig::scene::{Element, Part};

use crate::Outcome;
use crate::args::Args;
use crate::job::{self, Job};

pub fn materials(job: &mut Job, _: &Args) -> Outcome {
    job.scene()?.clean_materials();
    Ok(())
}

pub fn tool_data(job: &mut Job, _: &Args) -> Outcome {
    job.scene()?.remove_tool_data();
    Ok(())
}

fn part(name: &str) -> Outcome<Part> {
    let names = || Part::ALL.map(|(name, _)| name).join(", ");
    Part::named(name).ok_or_else(|| format!("{name} is none of {}", names()))
}

pub fn elements(job: &mut Job, args: &Args) -> Outcome {
    args.need("remove")?;
    for name in args.all("remove") {
        let part = part(name)?;
        job.scene()?.remove(part);
    }
    Ok(())
}

/// Such as `Meshes[2]`.
fn element(name: &str) -> Outcome<Element> {
    if name.eq_ignore_ascii_case("filepath") {
        let part = Part::Source;
        return Ok(Element { part, place: 0 });
    }
    let inside = name.strip_suffix(']').and_then(|name| name.split_once('['));
    let found = inside.and_then(|(list, place)| Some((list, place.parse().ok()?)));
    let Some((list, place)) = found else {
        return Err(format!("{name} should look like Meshes[0]"));
    };
    let part = part(list)?;
    Ok(Element { part, place })
}

pub fn rename(job: &mut Job, args: &Args) -> Outcome {
    let new = args.need("new-name")?;
    args.need("rename")?;
    for name in args.all("rename") {
        let renamed = job.scene()?.rename(element(name)?, new);
        renamed.map_err(|_| format!("there is no {name} to rename"))?;
    }
    Ok(())
}

/// `name` without every `what` in it, in small or capital letters.
fn without(name: &str, what: &str) -> String {
    let mut rest = name;
    let mut kept = String::new();
    while let Some(first) = rest.chars().next() {
        match rest.get(..what.len()) {
            Some(start) if start.eq_ignore_ascii_case(what) => rest = &rest[what.len()..],
            _ => {
                kept.push(first);
                rest = &rest[first.len_utf8()..];
            }
        }
    }
    kept
}

pub fn namespace(job: &mut Job, args: &Args) -> Outcome {
    let namespace = args.need("namespace")?;
    if namespace.is_empty() {
        return Err("--namespace can't be empty".to_string());
    }
    job.scene()?.change_names(|name| without(name, namespace));
    Ok(())
}

pub fn all_namespaces(job: &mut Job, _: &Args) -> Outcome {
    let last = |name: &str| match name.rsplit_once(':') {
        Some((_, last)) if !last.is_empty() => last.to_string(),
        _ => name.to_string(),
    };
    job.scene()?.change_names(last);
    Ok(())
}

/// The rest of a path in a folder. `/` and `\` are the same.
fn inside<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    let folder = folder.trim_end_matches(['/', '\\']);
    let (start, rest) = path.split_at_checked(folder.len())?;
    let slashes = |text: &str| text.replace('\\', "/");
    let same = slashes(start).eq_ignore_ascii_case(&slashes(folder));
    let inner = rest.trim_start_matches(['/', '\\']);
    (same && inner.len() < rest.len()).then_some(inner)
}

pub fn rebase(job: &mut Job, args: &Args) -> Outcome {
    let folder = args.need("base-path")?;
    for texture in &mut job.scene()?.textures {
        if let Some(rest) = inside(&texture.file_name, folder) {
            texture.file_name = rest.to_string();
        }
    }
    Ok(())
}

pub fn combine(args: &Args) -> Outcome {
    let output = args.need("output")?;
    let [first, others @ ..] = args.files.as_slice() else {
        return Err("there is no file to add to".to_string());
    };
    if others.is_empty() {
        return Err("this takes more than one file".to_string());
    }
    args.need("combine")?;
    let parts: Vec<Part> = args.all("combine").map(part).collect::<Outcome<_>>()?;
    if parts.iter().any(|part| !part.is_list()) {
        return Err("--combine only takes lists".to_string());
    }
    let mut job = Job::open(first)?;
    for path in others {
        let other = job::read_scene(path)?;
        job.scene()?.add_from(&other, &parts);
    }
    job.save(Path::new(output))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_names_apart() {
        assert_eq!(without("Robot:arm|robot:hand", "Robot:"), "arm|hand");
        assert_eq!(without("h\u{e9}ros", "ROS"), "h\u{e9}");
        assert_eq!(
            inside("C:\\game\\Data/x.png", "c:/game/"),
            Some("Data/x.png")
        );
        assert_eq!(inside("c:/gamedata/x.png", "c:/game"), None);
        let found = element("meshes[12]").unwrap();
        assert_eq!((found.part, found.place), (Part::Meshes, 12));
        assert!(element("Meshes").is_err() && element("Meshes[-1]").is_err());
    }
}
