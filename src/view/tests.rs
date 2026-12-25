// Tests that use the window like a person does, without showing it.

mod files;
mod pictures;
mod preview;
mod sharing;
mod speed;
mod window;
mod writing;

use super::*;
use crate::preview::GLIDE_TIME;
use eframe::egui::{Event, Key, Modifiers, Role};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use std::time::Instant;

/// Other tests and compilations may be using the whole computer.
pub const PATIENCE: Duration = Duration::from_secs(60);

pub fn open_app(name: &str) -> (PathBuf, Harness<'static, App>) {
    let dir = project::unique_dir(&std::env::temp_dir(), &format!("rustytex-ui-{name}"));
    fs::create_dir_all(dir.join("parts")).unwrap();
    fs::write(dir.join("main.tex"), "one\ntwo\nthree\nfour\n").unwrap();
    fs::write(dir.join("parts/intro.tex"), "Hello\n").unwrap();
    let mut harness = open_file(&dir);
    // These tests are about the window, not about compiling.
    let app = harness.state_mut();
    app.compile_rx = None;
    app.show_log = false;
    app.errors.clear();
    harness.run_steps(5);
    (dir, harness)
}

/// The app, started with a file or folder.
pub fn start_app(path: &Path) -> App {
    let cfg = Config { check_updates: false, live_preview: false, spelling: Language::Off, ..Default::default() };
    App::new(&egui::Context::default(), cfg, Some(path.to_owned()))
}

pub fn open_file(path: &Path) -> Harness<'static, App> {
    let app = start_app(path);
    let mut ready = false;
    let mut harness = Harness::builder().with_size(vec2(1300.0, 800.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut App| {
            if !ready {
                theme::install_fonts(ui.ctx());
                theme::apply(ui.ctx(), 1.0);
                ready = true;
                return;
            }
            app.update(ui);
        },
        app,
    );
    harness.run_steps(5);
    harness
}

pub fn buffer(ui: &Harness<App>) -> String {
    ui.state().project.as_ref().unwrap().buffer.clone()
}

/// Puts the cursor in the open file, after `text`.
pub fn write(ui: &mut Harness<App>, text: &str) {
    let end = text.chars().count();
    ui.state_mut().project.as_mut().unwrap().buffer = text.into();
    ui.state_mut().text_changed();
    ui.state_mut().goto = Some(editor::Goto::Range(end..end, true));
    ui.run_steps(4);
}

pub fn type_text(ui: &mut Harness<App>, text: &str) {
    ui.event(Event::Text(text.into()));
    ui.run_steps(4);
}

pub const DOCUMENT: &str = "\\documentclass{article}\n\\begin{document}\nHello world\n\\end{document}\n";

/// Opens the test project with a small document and the cursor in its text.
pub fn open_document(name: &str, select: &str) -> (PathBuf, Harness<'static, App>) {
    let (dir, mut ui) = open_app(name);
    let project = ui.state_mut().project.as_mut().unwrap();
    project.buffer = DOCUMENT.into();
    ui.state_mut().text_changed();
    let start = DOCUMENT.find(select).unwrap();
    ui.state_mut().goto = Some(editor::Goto::Range(start..start + select.len(), true));
    ui.run_steps(5);
    (dir, ui)
}

pub fn source(ui: &Harness<App>) -> String {
    ui.state().project.as_ref().unwrap().buffer.clone()
}

/// Waits for what the app does in the background, such as copying a picture.
pub fn finish_work(ui: &mut Harness<App>) {
    let started = Instant::now();
    while ui.state().busy.is_some() {
        assert!(started.elapsed() < PATIENCE, "still busy");
        std::thread::sleep(Duration::from_millis(5));
        ui.run_steps(1);
    }
    ui.run_steps(3);
}
