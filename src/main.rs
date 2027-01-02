// rustyteX — native offline LaTeX editor for Windows and Linux.

// Do not open a console window next to the app in Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// First, because the macros for texts are in there.
#[macro_use]
mod lang;

mod app;
mod archive;
mod chapters;
mod collab;
mod commands;
mod compile;
mod editor;
mod format;
mod git;
mod goal;
mod help;
mod highlight;
mod history;
mod images;
mod kept;
mod latex;
#[cfg(target_os = "macos")]
mod macos_menu;
mod math;
mod packages;
mod pdf;
mod pictures;
mod placement;
mod preamble;
mod preview;
mod project;
mod report;
mod search;
mod share;
mod slides;
mod spell;
mod store;
mod submit;
mod symbols;
mod sync;
mod synctex;
mod table;
mod templates;
mod theme;
mod tools;
mod update;
mod view;
mod visual;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};

use app::*;
use commands::CommandPalette;
use compile::{compile_in, find_texbin, tex_version, CompileResult};
use latex::Heading;
use pdf::{Document, PageInfo, RenderKey};
#[cfg(test)]
use project::create_project;
use project::{ensure_welcome, is_tex, is_text, list_tree, load_config, recent_add, save_config, Config, TreeItem};
use spell::{Language, Speller};
use synctex::SyncTex;
use tools::Tool;

/// Text files from older programs may not be in UTF-8.
fn read_text(path: &Path) -> std::io::Result<String> {
    Ok(help::decode(&fs::read(path)?).0)
}

/// Why there is no window. Windows shows nothing by itself.
fn no_window(error: Option<&eframe::Error>) -> String {
    match error.map(ToString::to_string) {
        Some(e) => {
            // A list of technical settings can follow.
            let short = e.split(" {").next().unwrap_or(&e);
            let advice =
                t!("rustyteX cannot open its window. Update the driver of your graphics card, restart the computer, then try again.");
            format!("{advice}\n\n({short})")
        }
        None => t!("rustyteX cannot start because of a mistake in the program. Install the newest version.").into(),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("rustyteX {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Some(at) = args.iter().position(|a| a == "--relay") {
        if let Err(e) = collab::run_relay(args.get(at + 1).map(String::as_str)) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("rustyteX {} — native offline LaTeX editor", env!("CARGO_PKG_VERSION"));
        println!();
        println!("Usage: rustytex [FILE.tex | PROJECT_FOLDER] [--version] [--help]");
        println!("       rustytex --relay [ADDRESS:PORT]   connect people who work together over the internet");
        println!();
        println!("Environment variables:");
        println!("  TEXBIN   folder containing xelatex (default: the included TeX, or an installed one)");
        return;
    }
    store::note_crashes();
    let cfg = load_config();
    lang::choose(&cfg.language);
    let open = std::env::args_os().nth(1).and_then(|a| std::path::absolute(a).ok());
    // Opening a file starts the app in the file's folder, where Windows would also look for programs
    // and libraries.
    #[cfg(windows)]
    if let Some(folder) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
        let _ = std::env::set_current_dir(folder);
    }
    let initial_size = cfg.window_size.map_or(DEFAULT_WINDOW_SIZE, |(w, h)| [w, h]);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("rustyteX")
        // Lets Wayland desktops match the window to rustytex.desktop.
        .with_app_id("rustytex")
        .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../packaging/rustytex.png")).expect("the bundled icon is a valid PNG"))
        .with_inner_size(initial_size)
        .with_min_inner_size(MIN_WINDOW_SIZE)
        .with_clamp_size_to_monitor_size(true);
    if cfg.maximized {
        viewport = viewport.with_maximized(true);
    }
    #[cfg(target_os = "macos")]
    {
        viewport = viewport.with_titlebar_shown(false).with_fullsize_content_view(true).with_title_shown(false);
    }
    let options = eframe::NativeOptions { viewport, centered: !cfg.maximized, ..Default::default() };
    let started = std::sync::atomic::AtomicBool::new(false);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let start = |cc: &eframe::CreationContext| -> Result<Box<dyn eframe::App>, _> {
            let app = App::new(&cc.egui_ctx, cfg, open);
            started.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(Box::new(app))
        };
        eframe::run_native("rustyteX", options, Box::new(start))
    }));
    let problem = match &result {
        Ok(Ok(())) => return,
        Ok(Err(e)) => Some(no_window(Some(e))),
        // Later, the window itself says what happened.
        Err(_) => (!started.into_inner()).then(|| no_window(None)),
    };
    if let Some(problem) = problem {
        eprintln!("{problem}");
        rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("rustyteX").set_description(&problem).show();
    }
    std::process::exit(1);
}

#[cfg(test)]
mod random_tests;

#[cfg(test)]
mod tests {
    /// A new version needs new addresses, or the buttons would still offer the old one.
    #[test]
    fn the_download_buttons_give_this_version() {
        let (readme, v) = (include_str!("../README.md"), env!("CARGO_PKG_VERSION"));
        let base = format!("{}/releases/download/v{v}/", env!("CARGO_PKG_REPOSITORY"));
        for file in [
            format!("rustyteX-{v}-windows-x64-setup.exe"),
            format!("rustytex_{v}_amd64.deb"),
            format!("rustytex-{v}-1.x86_64.rpm"),
            format!("rustytex-bin-{v}-1-x86_64.pkg.tar.zst"),
        ] {
            assert!(readme.contains(&format!("]({base}{file})")), "README.md has no button for {file}");
        }
    }

    use super::*;
    use crate::project::unique_dir;

    #[test]
    fn create_project_writes_template() {
        let parent = unique_dir(&std::env::temp_dir(), "rustytex-project-test");
        fs::create_dir_all(&parent).unwrap();
        let dir = create_project(&parent, "My Thesis", &templates::find("article").unwrap()).unwrap();
        let main = fs::read_to_string(dir.join("main.tex")).unwrap();
        assert!(main.contains("My Thesis"));
        let err = create_project(&parent, "My Thesis", &templates::find("article").unwrap()).unwrap_err();
        assert!(err.contains("already exists"));
        let _ = fs::remove_dir_all(&parent);
    }
}
