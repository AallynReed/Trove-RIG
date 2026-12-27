//! Several commands for the same files, without writing them in between.

use std::fs;
use std::path::{Path, PathBuf};

use crate::Outcome;
use crate::args::Args;
use crate::commands::{self, OUTPUT, Run};
use crate::job::{self, Job, Step};

/// The words of a line. Those with spaces stand between quotes.
pub fn words(line: &str) -> Outcome<Vec<String>> {
    let mut words = Vec::new();
    let mut rest = line.trim_start();
    while !rest.is_empty() {
        let (word, after) = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').ok_or("a quote has no end")?,
            None => rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len())),
        };
        words.push(word.to_string());
        rest = after.trim_start();
    }
    Ok(words)
}

fn steps(script: &str) -> Outcome<Vec<(Step, Args)>> {
    let mut steps = Vec::new();
    for (number, line) in script.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") || line.starts_with('#') {
            continue;
        }
        let problem = |problem: String| format!("line {}: {problem}", number + 1);
        let mut words = words(line).map_err(problem)?.into_iter();
        let name = words.next().unwrap_or_default();
        let command = commands::named(&name);
        let command = command.ok_or_else(|| problem(format!("there is no command {name}")))?;
        let Run::Step(step) = command.run else {
            return Err(problem(format!("{name} can't be part of a batch")));
        };
        let args = Args::read(command, words).map_err(problem)?;
        if !args.files.is_empty() || args.find(OUTPUT.name).is_some() {
            return Err(problem("the files belong to the batch".to_string()));
        }
        steps.push((step, args));
    }
    Ok(steps)
}

/// `a.gr2` becomes `a.postfix.gr2`.
fn beside(path: &str, postfix: &str) -> Outcome<PathBuf> {
    let path = Path::new(path);
    let (Some(stem), Some(ending)) = (path.file_stem(), path.extension()) else {
        return Err(format!("{} has no ending", path.display()));
    };
    let mut name = stem.to_os_string();
    name.push(".");
    name.push(postfix);
    name.push(".");
    name.push(ending);
    Ok(path.with_file_name(name))
}

pub fn run(args: &Args) -> Outcome {
    let batch = args.need("batch")?;
    let script = fs::read_to_string(batch).map_err(|error| format!("{batch}: {error}"))?;
    let steps = steps(&script).map_err(|problem| format!("{batch}: {problem}"))?;
    let targets = match (args.find(OUTPUT.name), args.find("postfix")) {
        (Some(_), None) => job::targets(args)?,
        (None, Some(postfix)) => {
            let targets = args.files.iter().map(|file| beside(file, postfix));
            targets.collect::<Outcome<_>>()?
        }
        _ => return Err("either --output or --postfix has to be there".to_string()),
    };
    for (file, target) in args.files.iter().zip(targets) {
        let mut job = Job::open(file)?;
        let mut done = Ok(());
        for (step, args) in &steps {
            done = done.and_then(|()| job.step(*step, args));
        }
        done.and_then(|()| job.save(&target))
            .map_err(|problem| format!("{file}: {problem}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_scripts() {
        let line = "RenameElement -rename Meshes[0]\t-newname \"the arm\"";
        let words = words(line).unwrap();
        assert_eq!(words[2..], ["Meshes[0]", "-newname", "the arm"]);
        let script = format!("// a comment\n\n{line}\nCompress\n");
        let steps = steps(&script).unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].1.find("new-name"), Some("the arm"));
        for wrong in [
            "Nothing",
            "Compress a.gr2",
            "Info",
            "Compress \"a",
            "Compress -x 1",
        ] {
            assert!(super::steps(wrong).is_err(), "{wrong}");
        }
        assert_eq!(beside("a/b.c.gr2", "x").unwrap(), Path::new("a/b.c.x.gr2"));
    }
}
