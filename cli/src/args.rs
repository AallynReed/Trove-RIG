//! What stands behind a command.

use std::fs;
use std::path::Path;
use std::str::FromStr;

use crate::Outcome;
use crate::commands::{Command, OUTPUT};

/// Capitals and dashes don't matter, so names can also be written the way the original has them.
pub fn plain(name: &str) -> String {
    let letters = name.chars().filter(|&c| c != '-');
    letters.collect::<String>().to_ascii_lowercase()
}

/// Whether `*` and `?` in a pattern can stand for what the name has there. Capitals don't matter.
fn fits(pattern: &[char], name: &[char]) -> bool {
    match pattern {
        [] => name.is_empty(),
        ['*', rest @ ..] => (0..=name.len()).any(|skipped| fits(rest, &name[skipped..])),
        [first, rest @ ..] => name.split_first().is_some_and(|(own, others)| {
            (*first == '?' || own.to_lowercase().eq(first.to_lowercase())) && fits(rest, others)
        }),
    }
}

/// The files that a name with `*` or `?` stands for. Shells on Windows leave that to programs.
fn expand(word: String) -> Outcome<Vec<String>> {
    let path = Path::new(&word);
    let name = path.file_name().map(|name| name.to_string_lossy());
    let Some(name) = name.filter(|name| cfg!(windows) && name.contains(['*', '?'])) else {
        return Ok(vec![word]);
    };
    let pattern: Vec<char> = name.chars().collect();
    let folder = path.parent().unwrap_or(Path::new(""));
    let here = if folder == Path::new("") {
        Path::new(".")
    } else {
        folder
    };
    let entries = fs::read_dir(here).map_err(|error| format!("{}: {error}", here.display()))?;
    let mut found = Vec::new();
    for entry in entries.flatten().filter(|entry| entry.path().is_file()) {
        let name = entry.file_name();
        if fits(
            &pattern,
            &name.to_string_lossy().chars().collect::<Vec<_>>(),
        ) {
            found.push(folder.join(name).to_string_lossy().into_owned());
        }
    }
    found.sort();
    match found.is_empty() {
        true => Err(format!("there is no file {word}")),
        false => Ok(found),
    }
}

#[derive(Debug, Default)]
pub struct Args {
    pub files: Vec<String>,
    options: Vec<(&'static str, String)>,
}

impl Args {
    pub fn read(command: &Command, words: impl IntoIterator<Item = String>) -> Outcome<Self> {
        let mut args = Self::default();
        let mut words = words.into_iter();
        while let Some(word) = words.next() {
            if !word.starts_with('-') || word == "-" {
                args.files.extend(expand(word)?);
                continue;
            }
            let (name, value) = match word.split_once('=') {
                Some((name, value)) => (name.to_string(), Some(value.to_string())),
                None => (word, None),
            };
            let short = if name == "-o" { OUTPUT.name } else { &name };
            let known = command.options();
            let mut known = known.filter(|option| plain(option.name) == plain(short));
            let Some(option) = known.next() else {
                return Err(format!("{} has no option {name}", command.name));
            };
            let Some(value) = value.or_else(|| words.next()) else {
                return Err(format!("{name} needs a value after it"));
            };
            args.options.push((option.name, value));
        }
        Ok(args)
    }

    pub fn all<'a>(&'a self, name: &'static str) -> impl Iterator<Item = &'a str> {
        let own = self.options.iter().filter(move |option| option.0 == name);
        own.map(|option| option.1.as_str())
    }

    pub fn find(&self, name: &'static str) -> Option<&str> {
        self.all(name).next()
    }

    pub fn need(&self, name: &'static str) -> Outcome<&str> {
        self.find(name)
            .ok_or_else(|| format!("--{name} is missing"))
    }

    pub fn number<T: FromStr>(&self, name: &'static str) -> Outcome<Option<T>> {
        let read = |text: &str| {
            let number = text.parse();
            number.map_err(|_| format!("--{name} can't be {text}"))
        };
        self.find(name).map(read).transpose()
    }

    pub fn two_files(&self, what: &str) -> Outcome<[&str; 2]> {
        match self.files.as_slice() {
            [first, second] => Ok([first, second]),
            _ => Err(format!("this takes two files: {what}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_patterns() {
        let fits = |pattern: &str, name: &str| {
            let [pattern, name] = [pattern, name].map(|text| text.chars().collect::<Vec<_>>());
            fits(&pattern, &name)
        };
        assert!(fits("*.gr2", "Hero.GR2") && fits("h*o?.gr2", "heroo1.gr2") && fits("*", ""));
        assert!(!fits("*.gr2", "hero.gr2.part") && !fits("?.gr2", "ab.gr2"));
    }
}
