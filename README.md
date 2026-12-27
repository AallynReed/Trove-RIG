# Trove-RIG

An editor for Granny 3D rigs and animations (`.gr2`), and the library it is made with.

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

## The library

`rig` does in Rust what the runtime of Granny 3D 2.11.8 does.

`cargo test` needs no files. The ignored tests read the folders listed in `GRANNY_FILES`,
and on Windows compare with the original library, the x64 DLL named in `GRANNY_DLL`:

```powershell
$env:GRANNY_FILES = 'C:\models;D:\more'
$env:GRANNY_DLL = 'C:\granny2_x64.dll'
cargo test --release -- --ignored
```

Granny 3D belongs to its owner. Nothing of it is in this repository.

Licensed under AGPL-3.0-or-later.
