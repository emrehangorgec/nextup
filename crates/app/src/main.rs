#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod cli;
mod config;
mod demo;
mod google;
mod store;
mod sync;
mod system;
mod ui;

use std::process::ExitCode;

use config::{Config, Paths};
use eframe::egui;
use store::Store;
use system::instance::{self, Request};

fn main() -> ExitCode {
    #[cfg(windows)]
    attach_console();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = cli::run(&arguments) {
        return code;
    }
    match window(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("nextup: {message}");
            ExitCode::FAILURE
        }
    }
}

fn window(arguments: &[String]) -> Result<(), String> {
    let has = |flag: &str| arguments.iter().any(|a| a == flag);
    let (demo, hidden, quick) = (has("--demo"), has("--hidden"), has("quick"));
    let paths = Paths::new().map_err(|e| e.to_string())?;
    if !demo && !hidden {
        let request = if quick { Request::QuickAdd } else { Request::Show };
        if instance::ask(&paths, request) {
            return Ok(());
        }
    }

    // Settings that cannot be read are set aside, never overwritten.
    let mut message = None;
    let mut config = paths.load().unwrap_or_else(|error| {
        let aside = paths.config().with_extension("broken.json");
        let _ = std::fs::rename(paths.config(), &aside);
        message = Some(format!("{error}. Kept as {}", aside.display()));
        Config::default()
    });
    let zone = store::local_zone();
    let mut store = Store::open(paths, &config, zone);
    if demo {
        let now = std::env::var("NEXTUP_DEMO_NOW").ok().and_then(|t| t.parse().ok());
        let lang = config.lang();
        demo::fill(&mut store, &mut config, now.unwrap_or_else(|| demo::now(&zone)), lang);
    }

    if hidden {
        system::tray::wait_for_panel();
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png"))
        .unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("nextup")
            .with_app_id("nextup")
            .with_icon(icon)
            .with_inner_size([1120.0, 760.0])
            .with_min_inner_size([360.0, 420.0])
            .with_visible(!hidden),
        // Windows would put it wherever it likes, even partly off the screen.
        centered: cfg!(windows),
        ..Default::default()
    };
    let start = ui::Start { config, store, demo, hidden, quick, message };
    eframe::run_native("nextup", options, Box::new(|cc| Ok(Box::new(ui::App::new(cc, start)))))
        .map_err(|e| e.to_string())
}

/// Opens a link in the browser. Links come from calendars, so only web pages qualify:
/// anything else could start a program. `false` means no browser was found.
pub fn open(url: &str) -> bool {
    url.starts_with("https://") && webbrowser::open(url).is_ok()
}

pub fn wayland() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

/// A Windows program has either a window or a console. This borrows the console it was
/// started from, so that `nextup next` can answer.
#[cfg(windows)]
fn attach_console() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: no pointers involved. It fails when there is no console, which is fine.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}
