# Trove-RIG

An editor for Granny 3D rigs and animations (`.gr2`), a command line tool, an add-on for Blender, and the library.

The app is on the [releases page](https://github.com/AallynReed/Trove-RIG/releases): a setup for Windows, and
packages for Ubuntu, Debian, Fedora and Arch.

## The app

- **Rig**: add, remove, rename and move bones, and hang them from others.
- **Animate**: play animations, set, move and remove keys, and edit curves.

Files with only animations are added to the rig that is open. Everything else in a file stays as it is.

| Key | What it does |
| --- | --- |
| Drag, middle button, wheel | Turn, move and come closer |
| V, G, R | Choose, move, rotate |
| X | Handles along the bone |
| F | Show the bone, again to show everything |
| 1, 3, 7 | Look from the front, the right, the top |
| Ctrl+Tab | The other tab |
| A, Delete | Add or remove a bone |
| Space, Left, Right, Home, End | Play, step, start, end |
| K, Delete | Set or remove keys |
| Ctrl+N, Ctrl+O, Ctrl+S, Ctrl+Shift+S | New, open, save, save as |
| Ctrl+Z, Ctrl+Y | Undo, redo |

To build it: `cargo run --release -p trove-rig-editor`.

## The command line tool

`trove-rig-cli` changes files without the app: it packs and unpacks them, turns axes and units, renames and removes
things, breaks up meshes, and more. `trove-rig-cli help` lists the commands, and `trove-rig-cli help COMMAND` says what
one takes.

```powershell
trove-rig-cli info hero.gr2
trove-rig-cli compress hero.gr2 --output packed.gr2
trove-rig-cli remove-text-tracks *.gr2 --output changed/
```

Command lines for the original preprocessor work too, such as `RemoveTextTracks a.gr2 -output b.gr2`.

To build it: `cargo build --release -p trove-rig-cli`.

## The Blender add-on

It imports and exports `.gr2` files in Blender 5.0 and newer: armatures, meshes with their weights, shape keys and
textures, and animations. Open `File > Import > Granny` or drop files into the window. Animations without a mesh go onto
the active armature if its bones have the same names.

It needs `trove-rig-cli`, which comes with the app. If it is not found, choose it in the preferences of the add-on.
Blender can't skew bones, so animations that do look a little different there, and the add-on says which.

To build it: `blender --command extension build --source-dir blender/trove_rig`. Then choose the zip in
`Edit > Preferences > Get Extensions > Install from Disk`. To test it with files of your own once it is
installed:

```powershell
blender --background --python-exit-code 1 --python blender/test.py -- C:\results C:\hero.gr2 C:\hero.gr2+C:\run.gr2
```

## The library

`rig` does in Rust what the runtime of Granny 3D 2.11.8 does.

`cargo test` needs no files. The ignored tests read the folders listed in `GRANNY_FILES`,
and on Windows compare with the original library, the x64 DLL named in `GRANNY_DLL`,
and with the original preprocessor named in `GRANNY_PREPROCESSOR`:

```powershell
$env:GRANNY_FILES = 'C:\models;D:\more'
$env:GRANNY_DLL = 'C:\granny2_x64.dll'
$env:GRANNY_PREPROCESSOR = 'C:\preprocessor.exe'
cargo test --release -- --ignored
```

Granny 3D belongs to its owner. Nothing of it is in this repository.

Licensed under AGPL-3.0-or-later.
