//! What there is to do.

use std::fmt::Write;

use crate::args::{Args, plain};
use crate::job::Step;
use crate::{
    Outcome, batch, bundle, check, exchange, info, look, picture, shape, store, strings, tidy,
    tracks,
};

pub struct Choice {
    pub name: &'static str,
    /// What comes after it.
    pub value: &'static str,
    pub about: &'static str,
}

const fn choice(name: &'static str, value: &'static str, about: &'static str) -> Choice {
    Choice { name, value, about }
}

pub const OUTPUT: Choice = choice(
    "output",
    "FILE",
    "Where the result goes, or a folder for it",
);

#[derive(Clone, Copy)]
pub enum Run {
    /// Changes one file, and can be part of a batch.
    Step(Step),
    Whole(fn(&Args) -> Outcome),
}

pub struct Command {
    pub name: &'static str,
    pub files: &'static str,
    pub about: &'static str,
    pub choices: &'static [Choice],
    pub run: Run,
}

const fn step(name: &'static str, about: &'static str, step: Step) -> Command {
    Command {
        name,
        files: "FILE...",
        about,
        choices: &[],
        run: Run::Step(step),
    }
}

const fn whole(
    name: &'static str,
    files: &'static str,
    about: &'static str,
    run: fn(&Args) -> Outcome,
) -> Command {
    Command {
        name,
        files,
        about,
        choices: &[],
        run: Run::Whole(run),
    }
}

impl Command {
    const fn with(self, choices: &'static [Choice]) -> Self {
        Self { choices, ..self }
    }

    pub fn options(&self) -> impl Iterator<Item = &'static Choice> + use<> {
        let output = matches!(self.run, Run::Step(_)).then_some(&OUTPUT);
        output.into_iter().chain(self.choices)
    }

    pub fn help(&self) -> String {
        let mut help = format!("{}\n\n  trove-rig-cli {}", self.about, self.name);
        if !self.files.is_empty() {
            help += &format!(" {}", self.files);
        }
        let options = self
            .options()
            .map(|o| (format!("--{} {}", o.name, o.value), o));
        let options: Vec<_> = options.collect();
        if options.is_empty() {
            return help + "\n";
        }
        help += " [options]\n\n";
        let width = options.iter().map(|o| o.0.len()).max().unwrap_or(0);
        for (option, choice) in options {
            let _ = writeln!(help, "  {option:width$}  {}", choice.about);
        }
        help
    }
}

const DATABASE: Choice = choice("database", "FILE", "The text database");

pub const ALL: &[Command] = &[
    whole("info", "FILE...", "Says what is in a file.", info::info),
    step("compress", "Packs a file with BitKnit 2.", store::compress),
    step(
        "compress-bitknit2",
        "Packs a file with BitKnit 2.",
        store::compress,
    ),
    step(
        "compress-bitknit",
        "Packs a file with BitKnit.",
        store::compress_bitknit,
    ),
    step(
        "compress-oodle1",
        "Packs a file with Oodle 1.",
        store::compress_oodle1,
    ),
    step("decompress", "Stores a file unpacked.", store::decompress),
    step(
        "platform-convert",
        "Stores a file for another kind of machine.",
        store::platform,
    )
    .with(&[
        choice("pointer", "BITS", "32 or 64"),
        choice("endian", "ORDER", "little or big"),
    ]),
    step(
        "set-file-alignment",
        "Starts each part of a file at a multiple of some size on the disk.",
        store::blocks,
    )
    .with(&[choice("align", "BYTES", "A power of two from 4 up")]),
    step(
        "set-internal-alignment",
        "Starts everything in some sections at a multiple of some size.",
        store::alignment,
    )
    .with(&[
        choice("align", "BYTES", "A power of two from 4 up"),
        choice("section", "NUMBER", "One of the sections, can be repeated"),
    ]),
    step(
        "resection-file",
        "Puts vertices, indices and pixels into the sections that games expect.",
        store::sections,
    ),
    step(
        "touch-version",
        "Brings a file to the newest version.",
        store::touch,
    ),
    whole(
        "extract-strings",
        "FILE...",
        "Adds the texts of files to a database.",
        strings::extract,
    )
    .with(&[DATABASE]),
    step(
        "remap-strings",
        "Leaves the texts of a file to a database.",
        strings::remap,
    )
    .with(&[DATABASE]),
    step(
        "restore-strings",
        "Puts the texts from a database back into a file.",
        strings::restore,
    )
    .with(&[DATABASE]),
    step(
        "transform-file",
        "Turns and scales everything to other axes and units.",
        look::transform,
    )
    .with(&[
        choice("units-per-meter", "NUMBER", "1 if it isn't given"),
        choice(
            "right",
            "AXIS",
            "PosX, NegX, PosY and so on, PosX if it isn't given",
        ),
        choice("up", "AXIS", "PosY if it isn't given"),
        choice("back", "AXIS", "PosZ if it isn't given"),
    ]),
    step(
        "mesh-indices-16bit",
        "Stores the triangles of small meshes with 16 bits.",
        look::short_indices,
    ),
    step(
        "bind-meshes",
        "Gives each mesh to the model that has all its bones.",
        look::bind,
    ),
    step(
        "bones-per-mesh",
        "Breaks up meshes with more bones than a limit.",
        shape::split,
    )
    .with(&[
        choice("bone-limit", "NUMBER", "How many bones a mesh can have"),
        choice("mod-name", "yes", "Numbers the names of the new meshes"),
    ]),
    step(
        "vertex-cache-optimize",
        "Orders triangles so that graphics cards draw them faster.",
        shape::order,
    ),
    step(
        "generate-tangents",
        "Makes the tangents of meshes and their morphs anew.",
        shape::tangents,
    ),
    step(
        "set-vertex-format",
        "Changes what the vertices of meshes with several bones have.",
        shape::vertices,
    )
    .with(&[choice(
        "format",
        "NAME",
        "Such as PWNT3232, a letter for each part and how many numbers it has",
    )]),
    step(
        "generate-mipmaps",
        "Adds smaller sizes to textures that only have one.",
        picture::levels,
    ),
    whole(
        "add-texture",
        "",
        "Puts pictures into a file of textures.",
        picture::add,
    )
    .with(&[
        choice(
            "database",
            "FILE",
            "The file of textures, new if there is none",
        ),
        choice("add", "PICTURE", "A PNG, JPEG, BMP or TGA, can be repeated"),
        choice(
            "format",
            "FORMAT",
            "Bink, BinkAlpha, S3TC, RawRGB or RawRGBA, Bink if it isn't given",
        ),
        choice(
            "compression",
            "NUMBER",
            "How much smaller Bink makes it, 8 if it isn't given",
        ),
    ]),
    step(
        "clean-materials",
        "Removes materials that no mesh uses.",
        tidy::materials,
    ),
    step(
        "kill-uncommon-data",
        "Removes what only tools need.",
        tidy::tool_data,
    ),
    step(
        "remove-elements",
        "Removes whole lists from a file.",
        tidy::elements,
    )
    .with(&[choice(
        "remove",
        "LIST",
        "Such as Meshes or Animations, can be repeated",
    )]),
    step(
        "rename-element",
        "Gives something in a file another name.",
        tidy::rename,
    )
    .with(&[
        choice(
            "rename",
            "WHAT",
            "Such as Animations[0] or FilePath, can be repeated",
        ),
        choice("new-name", "NAME", "The new name"),
    ]),
    step(
        "remove-namespace",
        "Removes a text from the names of models, bones, meshes and tracks.",
        tidy::namespace,
    )
    .with(&[choice("namespace", "TEXT", "Such as Robot:")]),
    step(
        "remove-all-namespaces",
        "Removes everything up to the last colon from the same names.",
        tidy::all_namespaces,
    ),
    step(
        "rebase-texture-files",
        "Makes the paths of textures start at a folder.",
        tidy::rebase,
    )
    .with(&[choice("base-path", "FOLDER", "The start to remove")]),
    whole(
        "combine-elements",
        "FILE...",
        "Adds lists of other files to the first one.",
        tidy::combine,
    )
    .with(&[
        OUTPUT,
        choice("combine", "LIST", "Such as Animations, can be repeated"),
    ]),
    step(
        "remove-text-tracks",
        "Removes all text tracks.",
        tracks::no_texts,
    ),
    step(
        "remove-vector-tracks",
        "Removes all vector tracks.",
        tracks::no_vectors,
    ),
    whole(
        "remove-unchanging-tracks",
        "MODEL ANIMATION",
        "Removes tracks that keep a bone where it rests.",
        tracks::no_resting,
    )
    .with(&[OUTPUT]),
    whole(
        "lod-calc",
        "MODEL ANIMATION",
        "Measures which tracks matter from far away.",
        tracks::lod,
    )
    .with(&[
        OUTPUT,
        choice(
            "stand-in-model",
            "FILE",
            "A mesh that stands for what a bone holds",
        ),
        choice(
            "stand-in",
            "BONE:SIZE",
            "Where it is and how large, can be repeated",
        ),
    ]),
    step(
        "add-text-track",
        "Adds a note at some time of an animation.",
        tracks::add_note,
    )
    .with(&[
        choice("track-group", "NAME", "The model it is for"),
        choice(
            "track",
            "NAME",
            "The text track, which is made if there is none",
        ),
        choice("text", "TEXT", "The note"),
        choice("time", "SECONDS", "When it is"),
    ]),
    step(
        "threshold-vector-track",
        "Turns vector tracks into notes for when they pass a number.",
        tracks::threshold,
    )
    .with(&[
        choice("track", "NAME", "A vector track, can be repeated"),
        choice("track-name", "NAME", "The new text track"),
        choice("threshold", "NUMBER", "0.5 if it isn't given"),
    ]),
    whole(
        "create-file-db",
        "",
        "Puts many files and state graphs into one that loads at once.",
        bundle::create,
    )
    .with(&[
        OUTPUT,
        choice(
            "file-list",
            "FILE",
            "A text file with a line for each, such as: GR2 a.gr2, or: GSF b.gsf",
        ),
    ]),
    whole(
        "to-scene",
        "FILE",
        "Writes everything in a file as plain numbers for the Blender add-on.",
        exchange::to_scene,
    )
    .with(&[
        OUTPUT,
        choice(
            "rate",
            "NUMBER",
            "Samples for each second of an animation, or 30",
        ),
    ]),
    whole(
        "from-scene",
        "FILE",
        "Makes a Granny file from what the Blender add-on wrote.",
        exchange::from_scene,
    )
    .with(&[OUTPUT]),
    whole(
        "warn-scale-shear",
        "FILE...",
        "Fails if a bone or track is scaled.",
        check::scale_shear,
    ),
    whole(
        "warn-crc-mismatch",
        "GRAPH...",
        "Fails if animations of a state graph have changed.",
        check::sources,
    )
    .with(&[choice(
        "folder",
        "FOLDER",
        "Where the paths in the graph start, its own folder if it isn't given",
    )]),
    whole(
        "run-batch",
        "FILE...",
        "Runs the commands in a text file, one for each line.",
        batch::run,
    )
    .with(&[
        OUTPUT,
        choice("batch", "FILE", "The commands"),
        choice(
            "postfix",
            "TEXT",
            "Without --output, this goes before the ending of each name",
        ),
    ]),
];

pub fn named(name: &str) -> Option<&'static Command> {
    ALL.iter()
        .find(|command| plain(command.name) == plain(name))
}

pub fn overview() -> String {
    let mut text = String::from(
        "Changes Granny 3D files.\n\n  trove-rig-cli COMMAND FILE... [options]\n  trove-rig-cli help COMMAND\n\n",
    );
    let width = ALL.iter().map(|c| c.name.len()).max().unwrap_or(0);
    for command in ALL {
        let _ = writeln!(text, "  {:width$}  {}", command.name, command.about);
    }
    text
}
