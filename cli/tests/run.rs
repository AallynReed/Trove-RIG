//! Commands as they are typed.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::{env, fs};

use trove_rig::bundle::Bundle;
use trove_rig::material::Material;
use trove_rig::{File, Limits, Scene, Tree};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = env::temp_dir().join(format!("trove-rig-run-{name}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn run(&self, words: &str) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_trove-rig-cli"));
        let command = command.args(words.split(' ')).current_dir(&self.0);
        command.output().unwrap()
    }

    fn code(&self, words: &str) -> i32 {
        self.run(words).status.code().unwrap()
    }

    fn scene(&self, name: &str) -> Scene {
        let data = fs::read(self.0.join(name)).unwrap();
        Scene::open(&File::read(&data, Limits::default()).unwrap()).unwrap()
    }

    fn names(&self) -> Vec<String> {
        let entries = fs::read_dir(&self.0).unwrap().flatten();
        let mut names: Vec<_> = entries
            .map(|entry| entry.file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn save(path: &Path, material: &str) {
    let scene = Scene {
        materials: vec![Material {
            name: material.to_string(),
            ..Material::default()
        }],
        ..Scene::default()
    };
    fs::write(path, scene.build().unwrap().write().unwrap()).unwrap();
}

#[test]
fn changes_files() {
    let folder = Folder::new("changes");
    save(&folder.0.join("a.gr2"), "Robot:skin");
    save(&folder.0.join("b.gr2"), "steel");
    assert_eq!(folder.code("compress a.gr2 -o c.gr2"), 0);
    let said = String::from_utf8(folder.run("info c.gr2").stdout).unwrap();
    assert!(
        said.contains("BitKnit 2") && said.contains("Robot:skin"),
        "{said}"
    );
    // The way the original has it.
    assert_eq!(
        folder.code("CombineElements a.gr2 b.gr2 -combine Materials -output c.gr2"),
        0
    );
    let names = |name: &str| -> Vec<String> {
        let materials = folder.scene(name).materials.into_iter();
        materials.map(|material| material.name).collect()
    };
    assert_eq!(names("c.gr2"), ["Robot:skin", "steel"]);
    assert_eq!(folder.code("clean-materials a.gr2 b.gr2 --output=out/"), 0);
    assert!(names("out/a.gr2").is_empty() && names("out/b.gr2").is_empty());
    assert_eq!(names("a.gr2"), ["Robot:skin"]);
    if cfg!(windows) {
        assert_eq!(folder.code("compress ?.gr2 -o packed/"), 0);
        assert_eq!(fs::read_dir(folder.0.join("packed")).unwrap().count(), 3);
        fs::remove_dir_all(folder.0.join("packed")).unwrap();
    }
    assert_eq!(folder.names(), ["a.gr2", "b.gr2", "c.gr2", "out"]);
}

#[test]
fn bundles_files() {
    let folder = Folder::new("bundle");
    save(&folder.0.join("a.gr2"), "skin");
    save(&folder.0.join("b c.gr2"), "steel");
    let list = "// all of them\nGR2 a.gr2\n\ngr2 \"b c.gr2\"\n";
    fs::write(folder.0.join("list.txt"), list).unwrap();
    let line = "create-file-db --file-list list.txt -o all.fdb";
    assert_eq!(folder.code(line), 0);
    let data = fs::read(folder.0.join("all.fdb")).unwrap();
    let file = File::read(&data, Limits::default()).unwrap();
    let tree = Tree::new(&file);
    let bundle = Bundle::read(&tree).unwrap();
    let scenes = bundle.scenes.iter();
    let found = scenes.map(|(name, scene)| (name.as_str(), scene.materials[0].name.as_str()));
    let expected = [("a.gr2", "skin"), ("b c.gr2", "steel")];
    assert_eq!(found.collect::<Vec<_>>(), expected);
    let said = String::from_utf8(folder.run("info all.fdb").stdout).unwrap();
    assert!(said.contains("file b c.gr2"), "{said}");
    fs::write(folder.0.join("list.txt"), "a.gr2\n").unwrap();
    assert_eq!(folder.code(line), 1);
}

#[test]
fn says_what_is_wrong() {
    let folder = Folder::new("wrong");
    save(&folder.0.join("a.gr2"), "skin");
    fs::write(folder.0.join("b.gr2"), "nothing").unwrap();
    for words in ["what", "compress a.gr2 --what 1", "compress a.gr2 -o"] {
        assert_eq!(folder.code(words), 2, "{words}");
    }
    for words in [
        "compress a.gr2",
        "compress b.gr2 -o c.gr2",
        "compress a.gr2 b.gr2 -o c.gr2",
        "remove-elements a.gr2 --remove Nothing -o c.gr2",
        "bones-per-mesh a.gr2 --bone-limit 0 -o c.gr2",
        "set-vertex-format a.gr2 --format Q -o c.gr2",
        "warn-crc-mismatch a.gr2",
    ] {
        let output = folder.run(words);
        assert_eq!(output.status.code(), Some(1), "{words}");
        assert!(output.stderr.starts_with(b"error: "), "{words}");
    }
    assert_eq!(folder.names(), ["a.gr2", "b.gr2"]);
    assert_eq!(folder.code("help bones-per-mesh"), 0);
}

#[test]
fn collects_pictures() {
    let folder = Folder::new("pictures");
    let picture = image::RgbaImage::from_pixel(8, 8, image::Rgba([10, 200, 30, 128]));
    picture.save(folder.0.join("b.png")).unwrap();
    let small = image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]));
    small.save(folder.0.join("a.png")).unwrap();
    let add = "add-texture --database t.gr2 --format RawRGBA --add";
    assert_eq!(folder.code(&format!("{add} b.png")), 0);
    assert_eq!(folder.code(&format!("{add} a.png --add b.png")), 0);
    assert_eq!(folder.code("generate-mipmaps t.gr2 -o t.gr2"), 0);
    let textures = folder.scene("t.gr2").textures;
    let names: Vec<_> = textures.iter().map(|t| t.file_name.as_str()).collect();
    assert_eq!(names, ["a.png", "b.png"]);
    assert_eq!(textures[1].images[0].len(), 3);
    assert_eq!(
        textures[1].picture(0, 0).unwrap().pixels[0],
        [10, 200, 30, 128]
    );
    assert_eq!(
        folder.code("add-texture --database t.gr2 --add none.png"),
        1
    );
}

/// Puts a scene together like the Blender add-on does: numbers as 4 bytes each after the text.
fn exchange(text: &str, numbers: &[&[f32]], places: &[&[i32]]) -> Vec<u8> {
    let mut lists: Vec<Vec<u8>> = Vec::new();
    lists.extend(
        numbers
            .iter()
            .map(|list| list.iter().flat_map(|n| n.to_le_bytes()).collect()),
    );
    lists.extend(
        places
            .iter()
            .map(|list| list.iter().flat_map(|n| n.to_le_bytes()).collect()),
    );
    let (mut text, mut data) = (text.to_string(), Vec::new());
    for (i, list) in lists.iter().enumerate() {
        let place = format!(r#"{{"at": {}, "count": {}}}"#, data.len(), list.len() / 4);
        text = text.replace(&format!("${i}$"), &place);
        data.extend(list);
    }
    while !text.len().is_multiple_of(4) {
        text.push(' ');
    }
    let size = u32::try_from(text.len()).unwrap().to_le_bytes();
    [b"TRIGSCN1", &size[..], text.as_bytes(), &data].concat()
}

#[test]
fn trades_scenes() {
    let folder = Folder::new("scenes");
    let still = r#""position": [0, 0, 0], "orientation": [0, 0, 0, 1], "scale_shear": [1, 0, 0, 0, 1, 0, 0, 0, 1]"#;
    let text = r#"{
        "blender": "5.3.1", "source": "a.blend", "tangents": false,
        "axes": {"units_per_meter": 100, "right": [1, 0, 0], "up": [0, 1, 0], "back": [0, 0, 1]},
        "precision": {"position": 0.001, "turn": 0.1, "size": 0.001},
        "textures": [], "materials": [{"name": "Red", "texture": null}],
        "skeletons": [{"name": "Rig", "bones": [{"name": "Root", "parent": null, STILL}]}],
        "meshes": [{
            "name": "Flag", "materials": [0], "bones": ["Root"], "positions": $0$, "corners": $5$,
            "triangle_materials": $6$, "normals": $1$, "colors": [], "coordinates": [{"name": "map", "values": $2$}],
            "bones_per_point": 1, "point_bones": $7$, "point_weights": $3$,
            "shapes": [{"name": "Wide", "positions": $4$, "normals": $1$}]
        }],
        "models": [{"name": "Rig", "skeleton": 0, "placement": {STILL}, "meshes": [0]}],
        "animations": []
    }"#
    .replace("STILL", still);
    let points = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 2.0];
    let wide = [0.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0, 2.0];
    let normals = [0.0, -1.0, 0.0].repeat(3);
    let coordinates = [0.0, 1.0, 1.0, 1.0, 0.0, 0.0];
    let numbers: [&[f32]; 5] = [&points, &normals, &coordinates, &[1.0; 3], &wide];
    let data = exchange(&text, &numbers, &[&[0, 1, 2], &[0], &[0; 3]]);
    fs::write(folder.0.join("a.scene"), &data).unwrap();

    assert_eq!(folder.code("from-scene a.scene --output a.gr2"), 0);
    let scene = folder.scene("a.gr2");
    let mesh = &scene.meshes[0];
    let vertices = &scene.vertices[mesh.vertices.unwrap()].rows;
    let mut found = vertices.floats::<3>("Position").unwrap();
    found.sort_by(|a, b| a.partial_cmp(b).unwrap());
    for (found, wanted) in found
        .iter()
        .zip([[0.0; 3], [0.0, 200.0, 0.0], [100.0, 0.0, 0.0]])
    {
        assert!(found.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 1e-3));
    }
    // Morphs have all that the mesh has.
    let morph = &scene.vertices[mesh.morphs[0].vertices.unwrap()].rows;
    assert!(morph.floats::<2>("TextureCoordinates0").is_some());

    assert_eq!(folder.code("to-scene a.gr2 --output b.scene"), 0);
    let back = fs::read(folder.0.join("b.scene")).unwrap();
    assert!(back.starts_with(b"TRIGSCN1"));

    for (name, broken) in [
        ("short", data[..data.len() - 4].to_vec()),
        ("cut", data[..40].to_vec()),
        ("other", b"TRIGSCN9".to_vec()),
        (
            "far",
            exchange(&text, &numbers, &[&[0, 1, 9], &[0], &[0; 3]]),
        ),
    ] {
        fs::write(folder.0.join(name), broken).unwrap();
        let said = folder.run(&format!("from-scene {name} --output c.gr2"));
        assert_eq!(said.status.code(), Some(1), "{name}");
        assert!(said.stderr.starts_with(b"error: "), "{name}");
    }
    assert!(!folder.names().contains(&"c.gr2".to_string()));
}
