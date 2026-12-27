# Trove-RIG

Granny 3D 2.11.8 in Rust, the base of an app to design rigs and animations.

`cargo test` needs no files. The ignored tests read the folders listed in `GRANNY_FILES`:

```powershell
$env:GRANNY_FILES = 'C:\models;D:\more'
cargo test --release -- --ignored
```

Licensed under AGPL-3.0-or-later.
