//! The same commands with the original's own tool.

#[path = "../../rig/tests/common/same.rs"]
mod same;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use trove_rig::bundle::Bundle;
use trove_rig::mesh::{Mesh, Topology};
use trove_rig::{File, Layout, Limits, Scene, Tree};

use same::compare;

const OURS: &str = env!("CARGO_BIN_EXE_trove-rig-cli");

/// What has to be the same.
#[derive(Clone, Copy, PartialEq)]
enum Same {
    /// Everything, down to the sections things are in.
    Stored,
    /// What a program gets to see, and how it is packed.
    Seen,
    /// Only what a program gets to see.
    Held,
    /// How much there is of everything, where the original's order is up to chance.
    Counted,
    /// What each mesh is made of. The original leaves the old vertices in the lists, and numbers the triangle of each
    /// vertex by an order from before it sorted them.
    Meshes,
}
use Same::{Counted, Held, Meshes, Seen, Stored};

fn collect(folder: &Path, ending: &str, found: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(folder).unwrap().flatten().collect();
    entries.sort_by_key(|entry| entry.path());
    for path in entries.iter().map(|entry| entry.path()) {
        if path.is_dir() {
            collect(&path, ending, found);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ending))
        {
            found.push(path);
        }
    }
}

/// Up to 60 files from each folder in `GRANNY_FILES`, from all over it.
fn files() -> Vec<PathBuf> {
    ending_with("gr2")
}

fn ending_with(ending: &str) -> Vec<PathBuf> {
    let folders = env::var_os("GRANNY_FILES").expect("GRANNY_FILES lists no folders");
    let mut files = Vec::new();
    for folder in env::split_paths(&folders) {
        let mut found = Vec::new();
        collect(&folder, ending, &mut found);
        let step = found.len().div_ceil(60).max(1);
        files.extend(found.into_iter().step_by(step));
    }
    assert!(!files.is_empty());
    files
}

struct Tools {
    original: PathBuf,
    folder: PathBuf,
}

impl Tools {
    fn new(name: &str) -> Self {
        let original = env::var_os("GRANNY_PREPROCESSOR").expect("GRANNY_PREPROCESSOR isn't set");
        let folder = env::temp_dir().join(format!("trove-rig-cli-{name}"));
        fs::create_dir_all(&folder).unwrap();
        Self {
            original: original.into(),
            folder,
        }
    }

    /// The results of both, if they worked.
    fn run(&self, inputs: &[&Path], words: &[&str]) -> [Result<File, String>; 2] {
        [self.original.as_path(), Path::new(OURS)].map(|tool| {
            let which = if tool == Path::new(OURS) {
                "ours.gr2"
            } else {
                "theirs.gr2"
            };
            let output = self.folder.join(which);
            let _ = fs::remove_file(&output);
            let mut command = Command::new(tool);
            command.arg(words[0]).args(inputs).args(&words[1..]);
            command
                .arg("-output")
                .arg(&output)
                .current_dir(&self.folder);
            let done = command.output().unwrap();
            if !done.status.success() {
                let said = String::from_utf8_lossy(&done.stderr).trim().to_string();
                return Err(format!("{}: {said}", done.status));
            }
            let data = fs::read(&output).map_err(|error| error.to_string())?;
            File::read(&data, Limits::default()).map_err(|error| error.to_string())
        })
    }

    fn compare(&self, inputs: &[&Path], words: &[&str], same: Same) -> Result<(), String> {
        let (theirs, ours) = match self.run(inputs, words) {
            [Ok(theirs), Ok(ours)] => (theirs, ours),
            [Err(_), Err(_)] => return Ok(()),
            [Ok(_), Err(problem)] => return Err(format!("only we fail: {problem}")),
            [Err(problem), Ok(_)] => return Err(format!("only they fail: {problem}")),
        };
        let formats = |file: &File| -> Vec<_> {
            let formats = file.sections.iter().map(|s| (s.compression, s.alignment));
            formats.collect()
        };
        let packed = theirs.platform == ours.platform && formats(&theirs) == formats(&ours);
        if !packed && same != Held {
            return Err(format!(
                "stored as {:?} {:?} and not {:?} {:?}",
                ours.platform,
                formats(&ours),
                theirs.platform,
                formats(&theirs)
            ));
        }
        if same == Stored {
            let [theirs, ours] = [theirs, ours].map(|mut file| {
                // Trove's files have garbage there, which the original doesn't keep.
                file.string_database_checksum = 0;
                Layout::of(&file).apply(&file).unwrap()
            });
            return match theirs == ours {
                true => Ok(()),
                false => Err("stored differently".to_string()),
            };
        }
        let [theirs, ours] = [theirs, ours].map(|file| Scene::open(&file).unwrap());
        if same == Counted {
            let count = |scene: &Scene| {
                let groups = scene.animations.iter().flat_map(|a| &a.groups);
                let mut names: Vec<_> = scene.materials.iter().map(|m| m.name.clone()).collect();
                names.extend(scene.textures.iter().map(|t| t.file_name.clone()));
                names.extend(groups.flat_map(|g| &g.tracks).map(|t| t.name.clone()));
                names.sort();
                names
            };
            return match count(&theirs) == count(&ours) {
                true => Ok(()),
                false => Err("not as many of everything".to_string()),
            };
        }
        let [theirs, ours] = match same {
            Meshes => [&theirs, &ours].map(only_meshes),
            _ => [theirs, ours],
        };
        // Numbers that are no numbers aren't equal to themselves.
        let bytes = |scene: &Scene| scene.build().unwrap().write().unwrap();
        match bytes(&theirs) == bytes(&ours) {
            true => Ok(()),
            false => Err(format!("different {}", difference(&theirs, &ours))),
        }
    }
}

/// The shape of every mesh, in their order.
fn only_meshes(scene: &Scene) -> Scene {
    let mut new = Scene::default();
    for mesh in &scene.meshes {
        let mut mesh = Mesh {
            materials: Vec::new(),
            extra: None,
            ..mesh.clone()
        };
        let morphs = mesh.morphs.iter_mut().map(|morph| &mut morph.vertices);
        for place in [&mut mesh.vertices].into_iter().chain(morphs).flatten() {
            new.vertices.push(scene.vertices[*place].clone());
            *place = new.vertices.len() - 1;
        }
        if let Some(place) = &mut mesh.topology {
            new.topologies.push(Topology {
                triangles: Vec::new(),
                ..scene.topologies[*place].clone()
            });
            *place = new.topologies.len() - 1;
        }
        new.meshes.push(mesh);
    }
    new
}

fn difference(theirs: &Scene, ours: &Scene) -> String {
    let lines = |scene: &Scene| format!("{scene:#?}");
    let (theirs, ours) = (lines(theirs), lines(ours));
    let mut pairs = theirs.lines().zip(ours.lines()).enumerate();
    match pairs.find(|(_, (a, b))| a != b) {
        Some((line, (a, b))) => {
            let before: Vec<_> = ours.lines().take(line).collect();
            let head = before.iter().rev().filter(|l| l.ends_with(['{', '[']));
            let head: Vec<_> = head.take(4).map(|line| line.trim()).collect();
            format!("in {head:?}: {} and not {}", b.trim(), a.trim())
        }
        None => "in length or in what is no number".to_string(),
    }
}

fn check(name: &str, commands: &[(&[&str], Same)]) {
    let tools = Tools::new(name);
    let mut files = files();
    // The original crashes on most of what has its texts elsewhere.
    files.retain(|file| {
        let read = File::read(&fs::read(file).unwrap(), Limits::default()).unwrap();
        let tree = Tree::new(&read);
        let root = tree.root().unwrap();
        let mut fields = root.structure().fields.iter();
        fields.all(|field| field.name.is_some())
    });
    check_files(&tools, &files, commands);
}

/// The original only finds what a file lists. This makes files that list everything, whatever version they had.
fn listed(tools: &Tools) -> Vec<PathBuf> {
    // The ones that keep their texts elsewhere stay out.
    made(tools, &files(), "touch-version")
}

/// What one of our commands makes of files, without those it fails for.
fn made(tools: &Tools, files: &[PathBuf], command: &str) -> Vec<PathBuf> {
    let files = files.iter().enumerate();
    let files = files.filter_map(|(i, file)| {
        let to = tools.folder.join(format!("{command}-{i}.gr2"));
        let mut run = Command::new(OURS);
        let run = run.arg(command).arg(file).arg("-o").arg(&to);
        run.status().unwrap().success().then_some(to)
    });
    files.collect()
}

fn check_files(tools: &Tools, files: &[PathBuf], commands: &[(&[&str], Same)]) {
    let mut failed = 0;
    for (words, same) in commands {
        let mut bad = Vec::new();
        for file in files {
            if let Err(problem) = tools.compare(&[file], words, *same) {
                bad.push(format!("{}: {problem}", file.display()));
            }
        }
        println!(
            "{}: {} good, {} bad",
            words.join(" "),
            files.len() - bad.len(),
            bad.len()
        );
        bad.iter()
            .take(6)
            .for_each(|problem| println!("  {problem}"));
        failed += bad.len();
    }
    assert_eq!(failed, 0);
}

#[test]
#[ignore = "needs GRANNY_PREPROCESSOR and GRANNY_FILES"]
fn stores_files() {
    check(
        "store",
        &[
            (&["Compress"], Stored),
            (&["CompressBitKnit"], Stored),
            (&["CompressOodle1"], Stored),
            (&["Decompress"], Stored),
            (
                &["PlatformConvert", "-pointer", "32", "-endian", "big"],
                Stored,
            ),
            (
                &["PlatformConvert", "-pointer", "64", "-endian", "little"],
                Stored,
            ),
            (
                &["SetInternalAlignment", "-align", "64", "-section", "0"],
                Seen,
            ),
            (&["SetFileAlignment", "-align", "512"], Seen),
            (&["ResectionFile"], Held),
            (&["TouchVersion"], Seen),
        ],
    );
}

#[test]
#[ignore = "needs GRANNY_PREPROCESSOR and GRANNY_FILES"]
fn changes_files() {
    let tools = Tools::new("change");
    check_files(
        &tools,
        &listed(&tools),
        &[
            (&["TransformFile"], Seen),
            (
                &[
                    "TransformFile",
                    "-unitsPerMeter",
                    "3",
                    "-right",
                    "NegZ",
                    "-up",
                    "PosY",
                    "-back",
                    "PosX",
                ],
                Seen,
            ),
            (&["MeshIndices16Bit"], Seen),
            (&["BindMeshes"], Seen),
            (&["CleanMaterials"], Counted),
            (&["KillUncommonData"], Seen),
            (&["RemoveTextTracks"], Seen),
            (&["RemoveVectorTracks"], Seen),
            (
                &[
                    "RemoveElements",
                    "-remove",
                    "Meshes",
                    "-remove",
                    "ExtendedData",
                ],
                Seen,
            ),
            (&["RemoveElements", "-remove", "Textures"], Seen),
            (&["RemoveElements", "-remove", "Animations"], Seen),
            (&["RemoveElements", "-remove", "TrackGroups"], Seen),
            (&["RemoveElements", "-remove", "Skeletons"], Seen),
            (&["RemoveElements", "-remove", "VertexDatas"], Seen),
            (
                &["RenameElement", "-rename", "FilePath", "-newname", "x"],
                Seen,
            ),
            (
                &[
                    "RenameElement",
                    "-rename",
                    "Skeletons[0]",
                    "-newname",
                    "a b",
                ],
                Seen,
            ),
            (
                &[
                    "RenameElement",
                    "-rename",
                    "Animations[0]",
                    "-newname",
                    "a b",
                ],
                Seen,
            ),
            (&["RemoveAllNamespaces"], Counted),
            (&["RemoveNamespace", "-namespace", "Bip01"], Seen),
            (&["RebaseTextureFiles", "-basepath", "C:/Users/"], Seen),
        ],
    );
}

#[test]
#[ignore = "needs GRANNY_PREPROCESSOR and GRANNY_FILES"]
fn changes_meshes() {
    let tools = Tools::new("mesh");
    let files = listed(&tools);
    check_files(
        &tools,
        &files,
        &[
            (&["BonesPerMesh", "-bonelimit", "20"], Seen),
            (
                &["BonesPerMesh", "-bonelimit", "12", "-modname", "yes"],
                Seen,
            ),
            (&["VertexCacheOptimize"], Seen),
        ],
    );
    // The original gets indices of 16 bits wrong here, and this leaves none.
    let wide = made(&tools, &files, "vertex-cache-optimize");
    check_files(&tools, &wide, &[(&["GenerateTangents"], Meshes)]);
}

/// A model for each animation: the file itself, or `a.gr2` for `a@run.gr2`.
#[test]
#[ignore = "needs GRANNY_PREPROCESSOR and GRANNY_FILES"]
fn measures_tracks() {
    let tools = Tools::new("tracks");
    let (mut good, mut bad) = (0, Vec::new());
    for file in files() {
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        let model = match name.split_once('@') {
            Some((model, _)) => file.with_file_name(format!("{model}.gr2")),
            None => file.clone(),
        };
        if !model.exists() {
            continue;
        }
        match tools.compare(&[&model, &file], &["LODCalc"], Seen) {
            Ok(()) => good += 1,
            Err(problem) if problem.contains("only they fail") => {
                println!("{}: {problem}", file.display());
            }
            Err(problem) => bad.push(format!("{}: {problem}", file.display())),
        }
    }
    println!("{good} good, {} bad", bad.len());
    bad.iter().for_each(|problem| println!("  {problem}"));
    assert!(good > 0 && bad.is_empty());
}

/// Needs an original built with `granny_file_database.h` packed to 4 bytes like `granny.h`. Without that it writes
/// what is between the members on 64 bit.
#[test]
#[ignore = "needs GRANNY_PREPROCESSOR and GRANNY_FILES"]
fn bundles_files() {
    let tools = Tools::new("bundle");
    let kinds = [("GSF", ending_with("gsf")), ("GR2", listed(&tools))];
    for (kind, files) in &kinds {
        let mut good = 0;
        for file in files {
            // The original doesn't take a name with spaces.
            fs::copy(file, tools.folder.join("one")).unwrap();
            fs::write(tools.folder.join("list.txt"), format!("{kind} one\n")).unwrap();
            let made = [tools.original.as_path(), Path::new(OURS)].map(|tool| {
                let mut command = Command::new(tool);
                let command = command.current_dir(&tools.folder).arg("CreateFileDB");
                let command = command.args(["-filelist", "list.txt", "-output", "out"]);
                let _ = fs::remove_file(tools.folder.join("out"));
                command.output().unwrap();
                let data = fs::read(tools.folder.join("out")).unwrap();
                File::read(&data, Limits::default()).unwrap()
            });
            let trees = made
                .each_ref()
                .map(|file| Tree::with_budget(file, usize::MAX));
            let [theirs, ours] = trees.each_ref().map(|tree| tree.root().unwrap());
            let count = |list: &str| ours.list(list).unwrap().len();
            assert_eq!(count("GR2Files") + count("GSFFiles"), 1);
            let result = if *kind == "GSF" {
                compare(&theirs, &ours, &mut HashSet::new())
            } else {
                let [theirs, ours] = trees.each_ref().map(|tree| {
                    let (name, scene) = Bundle::read(tree).unwrap().scenes.remove(0);
                    (name, scene.build().unwrap().write().unwrap())
                });
                (theirs == ours)
                    .then_some(())
                    .ok_or("different".to_string())
            };
            if let Err(problem) = result {
                panic!("{}: {problem}", file.display());
            }
            good += 1;
        }
        println!("{kind}: {good} good");
    }
}
