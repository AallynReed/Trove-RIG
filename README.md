# Trove-RIG

Granny 3D 2.11.8 in Rust, the base of an app to design rigs and animations.

`cargo test` needs no files. The ignored tests read the folders listed in `GRANNY_FILES`,
and on Windows compare with the original library, the x64 DLL named in `GRANNY_DLL`:

```powershell
$env:GRANNY_FILES = 'C:\models;D:\more'
$env:GRANNY_DLL = 'C:\granny2_x64.dll'
cargo test --release -- --ignored
```

Licensed under AGPL-3.0-or-later.
