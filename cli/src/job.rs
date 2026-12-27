//! One file on its way from the disk through some steps and back.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use trove_rig::file::Section;
use trove_rig::{File, FileError, Layout, Limits, Scene};

use crate::args::Args;
use crate::commands::OUTPUT;
use crate::{Outcome, warn};

pub type Step = fn(&mut Job, &Args) -> Outcome;

pub struct Job {
    name: String,
    pub file: File,
    /// How the file is going to be stored.
    pub layout: Layout,
    /// What parts of the file start at a multiple of on the disk.
    pub blocks: usize,
    scene: Option<Scene>,
    /// Its texts are somewhere else, so nothing can be changed any more.
    closed: bool,
}

pub fn text(error: FileError) -> String {
    error.to_string()
}

pub fn read(path: &str) -> Outcome<File> {
    let data = fs::read(path).map_err(|error| format!("{path}: {error}"))?;
    File::read(&data, Limits::default()).map_err(|error| format!("{path}: {error}"))
}

pub fn read_scene(path: &str) -> Outcome<Scene> {
    Scene::open(&read(path)?).map_err(|error| format!("{path}: {error}"))
}

/// Goes through a file beside it, so that there is never half a file.
pub fn write(path: &Path, data: &[u8]) -> Outcome {
    let problem = |error: std::io::Error| format!("{}: {error}", path.display());
    let mut beside = path.as_os_str().to_owned();
    beside.push(format!(".{}.part", std::process::id()));
    let beside = PathBuf::from(beside);
    let written = fs::File::create(&beside).and_then(|mut file| {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&beside, path)
    });
    written.map_err(|error| {
        let _ = fs::remove_file(&beside);
        problem(error)
    })
}

impl Job {
    pub fn open(path: &str) -> Outcome<Self> {
        let file = read(path)?;
        Ok(Self {
            name: path.to_string(),
            layout: Layout::of(&file),
            file,
            blocks: 4,
            scene: None,
            closed: false,
        })
    }

    /// Everything in the file. Once this was used, the file is written from it.
    pub fn scene(&mut self) -> Outcome<&mut Scene> {
        if self.scene.is_none() {
            self.scene = Some(Scene::open(&self.file).map_err(text)?);
        }
        self.scene
            .as_mut()
            .ok_or_else(|| "nothing in it".to_string())
    }

    pub fn warn(&self, what: impl AsRef<str>) {
        warn(format!("{}: {}", self.name, what.as_ref()));
    }

    pub fn step(&mut self, step: Step, args: &Args) -> Outcome {
        if self.closed {
            return Err("nothing can come after its texts have moved".to_string());
        }
        step(self, args)
    }

    fn lay(&self) -> Result<File, FileError> {
        match &self.scene {
            _ if self.closed => Ok(self.file.clone()),
            Some(scene) => scene.to_file(self.layout.platform, &self.layout.sections),
            None => {
                let sections = self.file.sections.iter().zip(&self.layout.sections);
                let packed = sections.map(|(own, new)| Section {
                    compression: new.0,
                    ..own.clone()
                });
                let packed = File {
                    sections: packed.collect(),
                    ..self.file.clone()
                };
                // This also works for files whose texts are somewhere else.
                match Layout::of(&packed) == self.layout {
                    true => Ok(packed),
                    false => self.layout.apply(&self.file),
                }
            }
        }
    }

    /// Moves the texts, after which this can only be saved.
    pub fn close(
        &mut self,
        make: impl FnOnce(&File, &Layout) -> Result<File, FileError>,
    ) -> Outcome {
        if self.scene.is_some() {
            self.file = self.lay().map_err(text)?;
            self.layout = Layout::of(&self.file);
            self.scene = None;
        }
        self.file = make(&self.file, &self.layout).map_err(text)?;
        self.closed = true;
        Ok(())
    }

    pub fn save(self, path: &Path) -> Outcome {
        let data = self.lay().and_then(|file| file.write_aligned(self.blocks));
        write(path, &data.map_err(text)?)
    }
}

/// Where the result for each file goes: `--output`, or the same name in there if that is a folder.
pub fn targets(args: &Args) -> Outcome<Vec<PathBuf>> {
    let output = args.need(OUTPUT.name)?;
    let folder = Path::new(output);
    let inside = folder.is_dir() || output.ends_with(['/', '\\']);
    match args.files.as_slice() {
        [] => Err("there is no file to change".to_string()),
        [_] if !inside => Ok(vec![folder.to_path_buf()]),
        _ if !inside => Err("for several files, --output has to be a folder".to_string()),
        files => {
            fs::create_dir_all(folder).map_err(|error| format!("{output}: {error}"))?;
            let targets = files.iter().map(|file| {
                let name = Path::new(file).file_name();
                name.map(|name| folder.join(name))
                    .ok_or_else(|| format!("{file} is no file"))
            });
            let targets: Vec<PathBuf> = targets.collect::<Outcome<_>>()?;
            for (i, target) in targets.iter().enumerate() {
                if targets[..i].contains(target) {
                    return Err(format!("two files would become {}", target.display()));
                }
            }
            Ok(targets)
        }
    }
}

pub fn run_step(step: Step, args: &Args) -> Outcome {
    for (file, target) in args.files.iter().zip(targets(args)?) {
        let mut job = Job::open(file)?;
        let done = job.step(step, args).and_then(|()| job.save(&target));
        done.map_err(|problem| format!("{file}: {problem}"))?;
    }
    Ok(())
}
