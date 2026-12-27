#![allow(dead_code)]

use trove_rig::{Platform, TypeId, Types};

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
