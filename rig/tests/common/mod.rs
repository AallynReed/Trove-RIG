#![allow(dead_code)]

#[cfg(windows)]
use trove_rig::{Moment, Platform, TypeId, Types};

#[cfg(windows)]
pub mod bench;
#[cfg(windows)]
pub mod both;
#[cfg(windows)]
pub mod original;

use std::path::{Path, PathBuf};
use std::{env, fs};

/// Every Granny file in the folders that `GRANNY_FILES` lists.
pub fn files() -> Vec<PathBuf> {
    let folders = env::var_os("GRANNY_FILES").expect("GRANNY_FILES lists no folders");
    let mut found = Vec::new();
    for folder in env::split_paths(&folders) {
        collect(&folder, &mut found);
    }
    found.sort();
    assert!(!found.is_empty(), "no Granny files in {folders:?}");
    found
}

pub fn files_with(extension: &str) -> Vec<PathBuf> {
    let fits = |path: &PathBuf| {
        let own = path.extension();
        own.is_some_and(|own| own.eq_ignore_ascii_case(extension))
    };
    files().into_iter().filter(fits).collect()
}

fn collect(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, found);
        } else if path.extension().is_some_and(|e| {
            ["gr2", "gsf", "gsd"]
                .iter()
                .any(|k| e.eq_ignore_ascii_case(k))
        }) {
            found.push(path);
        }
    }
}

pub fn u32_at(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

/// Prints the first few problems and fails if there are any.
pub fn finish(what: &str, good: usize, bad: &[(PathBuf, String)]) {
    println!("{what}: {good} good, {} bad", bad.len());
    for (path, problem) in bad.iter().take(20) {
        println!("  {}: {problem}", path.display());
    }
    assert!(bad.is_empty() && good > 0, "{what}");
}

/// Numbers from 0 up to 1, the same ones for the same seed.
pub fn random(mut state: u32) -> impl FnMut() -> f32 {
    move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 8) as f32 / (1 << 24) as f32
    }
}

/// Runs, repeats and noise in turn.
pub fn some_data(random: &mut impl FnMut() -> f32, size: usize) -> Vec<u8> {
    let mut data: Vec<u8> = Vec::new();
    while data.len() < size {
        let count = 1 + (random() * 40.0).exp2().min(700.0) as usize;
        let few = random() < 0.5;
        match (random() * 4.0) as usize {
            0 => data.extend(vec![(random() * 256.0) as u8; count]),
            1 if !data.is_empty() => {
                let from = data.len() - 1 - (random() * data.len() as f32) as usize;
                (from..from + count).for_each(|i| data.push(data[i]));
            }
            _ => data.extend((0..count).map(|_| (random() * if few { 5.0 } else { 256.0 }) as u8)),
        }
    }
    data.truncate(size);
    data
}
