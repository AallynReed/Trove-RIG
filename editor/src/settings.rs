//! What the system or the user wants everywhere.

use std::fs;
use std::path::PathBuf;

fn file() -> Option<PathBuf> {
    let folder = match cfg!(windows) {
        true => PathBuf::from(std::env::var_os("APPDATA")?),
        false => match std::env::var_os("XDG_CONFIG_HOME") {
            Some(folder) => PathBuf::from(folder),
            None => PathBuf::from(std::env::var_os("HOME")?).join(".config"),
        },
    };
    Some(folder.join("Trove-RIG").join("theme"))
}

/// Whether the user chose the light theme, or `None` to follow the system.
pub fn light() -> Option<bool> {
    match fs::read_to_string(file()?).ok()?.trim() {
        "light" => Some(true),
        "dark" => Some(false),
        _ => None,
    }
}

pub fn set_light(light: bool) -> std::io::Result<()> {
    let Some(file) = file() else {
        return Ok(());
    };
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(file, if light { "light" } else { "dark" })
}

/// Whether the system shows animations.
#[cfg(windows)]
pub fn motion() -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SystemParametersInfoW(action: u32, size: u32, value: *mut i32, change: u32) -> i32;
    }
    const GET_CLIENT_AREA_ANIMATION: u32 = 0x1042;
    let mut on = 1;
    let known = unsafe { SystemParametersInfoW(GET_CLIENT_AREA_ANIMATION, 0, &mut on, 0) };
    known == 0 || on != 0
}

#[cfg(not(windows))]
pub fn motion() -> bool {
    true
}
