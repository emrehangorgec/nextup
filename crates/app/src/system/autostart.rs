//! Opening at login.

use auto_launch::{AutoLaunch, AutoLaunchBuilder};

fn entry() -> Result<AutoLaunch, String> {
    let path = std::env::current_exe().map_err(|e| e.to_string())?;
    // An AppImage runs from a temporary mount. The file itself is what has to be started.
    let path = std::env::var_os("APPIMAGE").map(Into::into).unwrap_or(path);
    AutoLaunchBuilder::new()
        .set_app_name("nextup")
        .set_app_path(&path.to_string_lossy())
        .set_args(&["--hidden"])
        .build()
        .map_err(|e| e.to_string())
}

pub fn set(on: bool) -> Result<(), String> {
    let entry = entry()?;
    if on { entry.enable() } else { entry.disable() }.map_err(|e| e.to_string())
}
