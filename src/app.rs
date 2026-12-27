// The state of the window, and everything that opens, saves and closes projects. The parts of the
// window are drawn in view.rs.

mod actions;
mod compiling;
mod dialogs;
mod open_project;
mod pages;
pub use pages::{ordered_sel, PdfSelection};

pub use actions::TopAction;
#[cfg(test)]
pub use compiling::COMPLETE_EVERY;
pub use compiling::{no_tex_help, News};
pub use dialogs::Dialog;
pub use open_project::ProjectState;
pub use pages::{page_column, render_width, PdfState, Zoom, PAGE_GAP};

use super::*;

pub const AUTOSAVE_DELAY: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, Debug, PartialEq, Hash)]
pub enum BottomTab {
    Problems,
    Log,
    Search,
}

/// Asks TeX for its version without making the window wait. Starting TeX once in the background
/// also loads it from the disk, so the first compilation is faster.
pub fn ask_tex_version(texbin: Option<PathBuf>) -> Arc<OnceLock<String>> {
    let version = Arc::new(OnceLock::new());
    if let (Some(texbin), false) = (texbin, cfg!(test)) {
        let version = version.clone();
        std::thread::spawn(move || version.set(tex_version(&texbin)));
    }
    version
}

/// Work in the background that the user waits for, and what happens after it.
pub struct Busy {
    pub text: String,
    pub since: Instant,
    pub done: Receiver<After>,
}

pub type After = Box<dyn FnOnce(&mut App, &egui::Context) + Send>;

pub struct App {
    pub cfg: Config,
    pub busy: Option<Busy>,
    pub project: Option<ProjectState>,
    pub dialog: Dialog,
    pub show_log: bool,
    pub log: String,
    pub errors: Vec<help::Problem>,
    pub compile_rx: Option<Receiver<News>>,
    /// The chapter is already shown, and only the rest is still being compiled.
    pub drafted: Option<Duration>,
    /// When the last complete document was ready.
    pub completed: Instant,
    pub compile_started: Option<Instant>,
    /// Ends the running compilation.
    pub compile_stop: compile::Stop,
    /// How long the last compilation took.
    pub compile_took: Duration,
    /// The text changed after the running compilation began.
    pub outdated: bool,
    /// The previous compilation was stopped, so this one must finish.
    pub stopped: bool,
    pub compile_msg: String,
    pub pdf: Option<PdfState>,
    pub texbin: Option<PathBuf>,
    /// Name and version of the engine, filled in by a background thread.
    pub tex_version: Arc<OnceLock<String>>,
    pub cursor: (usize, usize),
    pub toast: Option<(String, bool, Instant)>,
    pub show_about: bool,
    pub update_rx: Option<Receiver<Option<String>>>,
    pub update: Option<String>,
    pub show_update: bool,
    /// Where the colors are between the light (0) and dark (1) theme.
    pub darkness: f32,
    pub show_files: bool,
    pub bottom_tab: BottomTab,
    /// Place to show in the editor on the next frame.
    pub goto: Option<editor::Goto>,
    /// Changes whenever the text in the editor does.
    pub revision: u64,
    /// Cursor position and selection, in characters.
    pub caret: usize,
    pub selection: Option<std::ops::Range<usize>>,
    /// Line with the cursor, or the first one in view.
    pub reading_line: usize,
    /// Editor that should get the keyboard focus.
    pub focus_editor: Option<egui::Id>,
    pub tab_drag: Option<(String, f32)>,
    /// How far the tabs are scrolled, and the last one that this showed, with the width of the bar.
    pub tab_scroll: f32,
    pub tab_shown: Option<(String, f32)>,
    pub find: editor::Find,
    pub completion: Option<editor::Completion>,
    pub completion_since: Instant,
    /// Look for suggestions although nothing was typed.
    pub suggest_now: bool,
    pub speller: Speller,
    /// Misspelled words in the visible lines, in characters, and the revision and lines they were computed for.
    pub misspelled: Vec<std::ops::Range<usize>>,
    pub spelled_for: Option<(u64, std::ops::Range<usize>)>,
    /// Language found in the document, and the revision it was found in.
    pub document_language: Language,
    pub language_for: Option<u64>,
    /// The word under an open context menu, with suggestions.
    pub spell_menu: Option<(std::ops::Range<usize>, String, Vec<String>)>,
    pub palette: Option<CommandPalette>,
    pub presentation: Option<preview::Presentation>,
    pub focus: bool,
    pub show_pdf: bool,
    pub show_outline: bool,
    /// The list of files should scroll to the open one.
    pub show_row: bool,
    pub show_thumbs: bool,
    pub tools: tools::Tools,
    pub git: sync::GitPanel,
    pub share: Option<share::Share>,
    pub packages: tools::Packages,
    /// The picture shown instead of the text, relative to the project.
    pub picture: Option<String>,
    pub pictures: visual::Images,
    pub small_pictures: visual::Images,
    /// Shared with the thread that compiles.
    pub build: Arc<std::sync::Mutex<compile::BuildFolder>>,
    pub sync: Option<SyncTex>,
    /// The folder in the project that names in `sync` start from, and the one of the running compilation.
    pub sync_folder: String,
    pub compiling_in: String,
    /// Compile as soon as possible, without disturbing the user about errors.
    pub recompile: bool,
    pub quiet: bool,
    /// When the welcome page appeared, for its entrance animation.
    pub welcome_since: Instant,
    /// The user was told that the text cannot be saved, so closing again closes the window.
    pub warned: bool,
}

impl App {
    pub fn new(ctx: &egui::Context, cfg: Config, open: Option<PathBuf>) -> Self {
        theme::install_fonts(ctx);
        let darkness = if cfg.dark { 1.0 } else { 0.0 };
        theme::apply(ctx, darkness);

        let texbin = find_texbin();
        let tex_version = ask_tex_version(texbin.clone());

        let mut app = Self {
            cfg,
            project: None,
            dialog: Dialog::None,
            show_log: false,
            log: String::new(),
            errors: Vec::new(),
            compile_rx: None,
            compile_started: None,
            compile_stop: Default::default(),
            compile_took: Duration::ZERO,
            drafted: None,
            completed: Instant::now(),
            outdated: false,
            stopped: false,
            compile_msg: t!("Ready").into(),
            pdf: None,
            texbin,
            tex_version,
            cursor: (1, 1),
            toast: None,
            show_about: false,
            update_rx: None,
            update: None,
            show_update: false,
            darkness,
            show_files: true,
            bottom_tab: BottomTab::Problems,
            goto: None,
            revision: 0,
            caret: 0,
            selection: None,
            reading_line: 1,
            focus_editor: None,
            tab_drag: None,
            tab_scroll: 0.0,
            tab_shown: None,
            find: Default::default(),
            completion: None,
            completion_since: Instant::now(),
            suggest_now: false,
            speller: Speller::default(),
            misspelled: Vec::new(),
            spelled_for: None,
            document_language: Language::English,
            language_for: None,
            spell_menu: None,
            palette: None,
            presentation: None,
            focus: false,
            show_pdf: true,
            show_outline: true,
            show_row: false,
            show_thumbs: false,
            tools: Default::default(),
            git: Default::default(),
            share: None,
            packages: Default::default(),
            busy: None,
            picture: None,
            pictures: Default::default(),
            small_pictures: visual::Images::small(),
            build: Arc::new(std::sync::Mutex::new(
                if cfg!(test) { None } else { kept::start() }.map_or_else(compile::BuildFolder::new, compile::BuildFolder::lasting),
            )),
            sync: None,
            sync_folder: String::new(),
            compiling_in: String::new(),
            recompile: false,
            quiet: false,
            // At the start the page is there at once, without the animation.
            welcome_since: Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now),
            warned: false,
        };
        if app.cfg.check_updates {
            app.start_update_check(ctx);
        }

        if let Some(path) = open {
            if app.open_path(&path, ctx) {
                return app;
            }
        }
        app
    }

    /// Opens a project folder, or a file inside its parent folder. Used for command-line
    /// arguments, file associations and drag and drop.
    pub fn open_path(&mut self, path: &Path, ctx: &egui::Context) -> bool {
        if path.is_dir() {
            return self.open_project(path.to_path_buf(), ctx, true);
        }
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return false;
        };
        let name = name.to_string_lossy().into_owned();
        if let Err(e) = path.metadata() {
            self.toast(t!("Could not open {name}: {reason}.", name, reason = store::reason(&e)), true);
            return false;
        }
        if name.to_ascii_lowercase().ends_with(".zip") {
            self.import(path, ctx);
            return true;
        }
        if !is_text(&name) {
            self.toast(help::cannot_open(&name), true);
            return false;
        }
        // A file of the project that is open.
        let inside = self.project.as_ref().and_then(|p| path.strip_prefix(&p.root).ok());
        if let Some(rel) = inside.map(|rel| rel.to_string_lossy().replace('\\', "/")) {
            return self.select_file(&rel);
        }
        // A chapter comes with the document it belongs to.
        let above = if is_tex(&name) { project::document_above(path) } else { None };
        let full = path.canonicalize().ok();
        let place = above.and_then(|folder| {
            let rel = full.as_ref()?.strip_prefix(folder.canonicalize().ok()?).ok()?.to_string_lossy().replace('\\', "/");
            Some((folder, rel))
        });
        let (folder, rel) = place.unwrap_or((dir.to_path_buf(), name));
        if !self.open_project(folder, ctx, false) || !self.select_file(&rel) {
            return false;
        }
        self.start_compile(ctx);
        true
    }

    pub fn start_update_check(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(update::newer_version());
            ctx.request_repaint();
        });
        self.update_rx = Some(rx);
    }

    pub fn toast(&mut self, msg: impl Into<String>, err: bool) {
        self.toast = Some((msg.into(), err, Instant::now()));
    }

    pub fn save_active(&mut self) -> bool {
        let Some(p) = self.project.as_mut() else {
            return true;
        };
        if p.dirty() {
            let Some(rel) = p.active.clone() else {
                return true;
            };
            let path = p.root.join(&rel);
            // Another program changed the file while the user typed: keep that version as well.
            let other = fs::read(&path).ok().filter(|now| help::decode(now).0 != p.saved && *now != p.buffer.as_bytes());
            let kept = other.and_then(|bytes| {
                let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                store::rescue(&p.root, &rel, &format!("other-{time}"), &bytes)
            });
            match store::write(&path, p.buffer.as_bytes()) {
                Ok(()) => {
                    p.saved = p.buffer.clone();
                    p.last_edit = None;
                    self.outdated = true;
                    self.git.refresh = true;
                    if let Some(kept) = kept {
                        self.toast(
                            t!("Another program also changed {name}. Its version is in {path}", name = rel, path = kept.display()),
                            true,
                        );
                    }
                }
                Err(e) => {
                    // Try again after a while. Looking whether the file is free takes a moment.
                    p.last_edit = Some(Instant::now() + Duration::from_secs(4));
                    let copy = store::rescue(&p.root, &rel, &std::process::id().to_string(), p.buffer.as_bytes());
                    let copy = copy.map_or(String::new(), |c| t!(" Your text is kept in {path}", path = c.display()));
                    let msg = t!("Could not save {name}: {reason}.{copy}", name = rel, reason = store::reason(&e), copy);
                    self.toast(msg, true);
                    return false;
                }
            }
        }
        true
    }

    pub fn open_project(&mut self, dir: PathBuf, ctx: &egui::Context, auto_compile: bool) -> bool {
        if let Err(e) = fs::read_dir(&dir) {
            self.toast(
                t!("Could not open the folder {folder}: {reason}.", folder = project::short_path(&dir), reason = store::reason(&e)),
                true,
            );
            if e.kind() == std::io::ErrorKind::NotFound {
                self.cfg.recent.retain(|p| *p != dir);
            }
            return false;
        }
        // Never drop unsaved text: stay on the current file if it cannot be saved.
        if !self.save_active() {
            return false;
        }
        let mut p = ProjectState {
            root: dir.clone(),
            items: Vec::new(),
            collapsed: HashSet::new(),
            active: None,
            last: None,
            buffer: String::new(),
            saved: String::new(),
            last_edit: None,
            tabs: Vec::new(),
            index: BTreeMap::new(),
            outline: Vec::new(),
            stale: false,
        };
        p.refresh();
        let first = p.document();
        // A folder that only has chapters belongs to the document that includes them.
        if first.as_ref().is_some_and(|f| p.index.contains_key(f)) && latex::documents(&p.index).is_empty() {
            if let Some(whole) = project::document_above(&dir).filter(|whole| *whole != dir) {
                let part = p.name();
                let opened = self.open_project(whole, ctx, auto_compile);
                if let Some(p) = self.project.as_ref().filter(|_| opened) {
                    self.toast(
                        t!("“{part}” belongs to a document in “{folder}”, so that folder was opened", part, folder = p.name()),
                        false,
                    );
                }
                return opened;
            }
        }
        if let Some(rel) = first {
            match read_text(&p.root.join(&rel)) {
                Ok(text) => {
                    p.tabs.push(editor::Tab::new(&rel));
                    p.active = Some(rel);
                    p.buffer = text.clone();
                    p.saved = text;
                    p.update_index();
                }
                Err(e) => {
                    self.toast(t!("Could not open {name}: {reason}.", name = rel, reason = store::reason(&e)), true);
                }
            }
        }
        // In a long list, the folders are closed at first.
        if p.items.len() > view::LONG_LIST {
            let shown = p.active.clone().unwrap_or_default();
            p.collapsed =
                p.items.iter().filter(|i| i.is_dir && !shown.starts_with(&format!("{}/", i.rel))).map(|i| i.rel.clone()).collect();
        }
        self.project = Some(p);
        self.show_row = true;
        self.reset_document();

        self.cfg.last_project = Some(dir.clone());
        recent_add(&mut self.cfg.recent, &dir);
        save_config(&self.cfg);

        if auto_compile && self.project.as_ref().and_then(|p| p.active.as_ref()).is_some() {
            self.start_compile(ctx);
        }
        true
    }

    /// Forgets everything that belongs to the project that was open.
    pub fn reset_document(&mut self) {
        self.picture = None;
        self.pictures = Default::default();
        self.small_pictures = visual::Images::small();
        self.tools.images = Default::default();
        self.sync = None;
        self.git = Default::default();
        self.recompile = false;
        self.quiet = false;
        self.goto = None;
        self.revision += 1;
        self.caret = 0;
        self.selection = None;
        self.completion = None;
        self.find = Default::default();
        self.focus = false;
        self.presentation = None;
        self.pdf = None;
        self.errors.clear();
        self.log.clear();
        self.show_log = false;
        self.compile_stop.request();
        self.compile_rx = None;
        self.drafted = None;
        self.compile_started = None;
        self.compile_msg = t!("Ready").into();
        self.cursor = (1, 1);
    }

    /// Goes back to the welcome page.
    pub fn close_project(&mut self) {
        if self.save_active() {
            self.project = None;
            self.reset_document();
            self.welcome_since = Instant::now();
        }
    }

    /// Opens the example project, creating it the first time.
    pub fn open_example(&mut self, ctx: &egui::Context) {
        let ws = project::default_workspace();
        let existing = ws.join("Welcome");
        match if existing.is_dir() { Ok(existing) } else { ensure_welcome(&ws) } {
            Ok(dir) => drop(self.open_project(dir, ctx, true)),
            Err(e) => self.toast(e, true),
        }
    }

    /// Does something in the background, and then `after` with the result. The user sees `text` if
    /// it takes a while.
    pub fn work<T: Send + 'static>(
        &mut self,
        ctx: &egui::Context,
        text: String,
        work: impl FnOnce() -> T + Send + 'static,
        after: impl FnOnce(&mut App, &egui::Context, T) + Send + 'static,
    ) {
        // One after the other. The first one is mostly done in a moment.
        if self.busy.is_some() {
            return;
        }
        let (tx, done) = mpsc::channel::<After>();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = work();
            let _ = tx.send(Box::new(move |app, ctx| after(app, ctx, result)));
            ctx.request_repaint();
        });
        self.busy = Some(Busy { text, since: Instant::now(), done });
    }

    pub fn update_busy(&mut self, ctx: &egui::Context) {
        let Some(busy) = &self.busy else {
            return;
        };
        match busy.done.try_recv() {
            Ok(after) => {
                self.busy = None;
                after(self, ctx);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.busy = None;
                self.toast(t!("That did not work. Try again."), true);
            }
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(50));
                // A window that is gone again at once would only be a flash.
                if busy.since.elapsed() > Duration::from_millis(300) {
                    theme::dialog(ctx, "busy").show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(16.0));
                            ui.add_space(4.0);
                            ui.label(&busy.text);
                        });
                    });
                }
            }
        }
    }

    pub fn import(&mut self, zip: &Path, ctx: &egui::Context) {
        let text = t!("Importing {name}…", name = zip.file_name().unwrap_or_default().to_string_lossy());
        let zip = zip.to_owned();
        let workspace = if cfg!(test) { zip.with_extension("imported") } else { project::default_workspace() };
        self.work(
            ctx,
            text,
            move || archive::import(&zip, &workspace),
            |app, ctx, result| match result {
                Ok((dir, renamed)) => {
                    if app.open_project(dir, ctx, true) {
                        let note = match renamed {
                            0 => t!("Project imported from ZIP").to_owned(),
                            1 => t!("Project imported. One file has a new name, because Windows does not allow the old one").into(),
                            n => {
                                t!("Project imported. {count} files have new names, because Windows does not allow the old ones", count = n)
                            }
                        };
                        app.toast(note, false);
                    }
                }
                Err(e) => app.toast(e, true),
            },
        );
    }

    pub fn export_zip(&mut self, root: PathBuf, zip: PathBuf, ctx: &egui::Context) {
        // Otherwise the ZIP file would have an older text. The message says why it cannot be saved.
        if !self.save_active() {
            return;
        }
        let text = t!("Exporting {name}…", name = zip.file_name().unwrap_or_default().to_string_lossy());
        let to = zip.clone();
        self.work(
            ctx,
            text,
            move || archive::export(&root, &to),
            move |app, _, result| match result {
                Ok(left_out) if left_out.is_empty() => app.toast(t!("Project exported to {path}", path = zip.display()), false),
                Ok(left_out) => app.toast(t!("Exported, but without {names}", names = left_out.join("; ")), true),
                Err(e) => app.toast(e, true),
            },
        );
    }

    /// Shows `rel` in the editor. Returns whether it is now the active file.
    pub fn select_file(&mut self, rel: &str) -> bool {
        self.write_shared();
        let Some(p) = self.project.as_ref() else {
            return false;
        };
        if p.active.as_deref() == Some(rel) {
            self.picture = None;
            return true;
        }
        self.picture = None;
        if project::is_picture(rel) {
            if let Some(p) = self.project.as_mut() {
                let path = p.root.join(rel);
                self.pictures.forget(&path);
                self.small_pictures.forget(&path);
                // One tab shows all pictures, so looking through a folder does not fill the bar.
                if let Some(tab) = p.tabs.iter_mut().find(|t| project::is_picture(&t.rel)) {
                    tab.rel = rel.to_owned();
                } else {
                    let current = p.tabs.iter().position(|t| Some(&t.rel) == p.active.as_ref());
                    p.tabs.insert(current.map_or(p.tabs.len(), |i| i + 1), editor::Tab::new(rel));
                }
            }
            self.picture = Some(rel.to_owned());
            return false;
        }
        if !is_text(rel) {
            self.toast(help::cannot_open(rel.rsplit('/').next().unwrap_or(rel)), false);
            return false;
        }
        let text = match read_text(&p.root.join(rel)) {
            Ok(t) => t,
            Err(e) => {
                self.toast(t!("Could not open {name}: {reason}.", name = rel, reason = store::reason(&e)), true);
                return false;
            }
        };
        if !self.save_active() {
            return false;
        }
        if let Some(p) = self.project.as_mut() {
            if !p.tabs.iter().any(|t| t.rel == rel) {
                // New tabs open next to the current one.
                let current = p.tabs.iter().position(|t| Some(&t.rel) == p.active.as_ref());
                p.tabs.insert(current.map_or(p.tabs.len(), |i| i + 1), editor::Tab::new(rel));
            }
            p.active = Some(rel.to_string());
            p.saved = text.clone();
            p.buffer = text;
            p.last_edit = None;
            p.collapsed.retain(|folder| !rel.starts_with(&format!("{folder}/")));
            p.update_index();
        }
        self.show_row = true;
        self.revision += 1;
        self.cursor = (1, 1);
        self.caret = 0;
        self.selection = None;
        self.completion = None;
        true
    }

    /// Loads the dictionary for the language of the document.
    pub fn update_spelling(&mut self, ctx: &egui::Context) {
        let language = match self.cfg.spelling {
            _ if self.project.is_none() => return,
            Language::Auto => {
                if self.language_for != Some(self.revision) {
                    self.language_for = Some(self.revision);
                    let project = self.project.as_ref();
                    // The packages may be in a file that the document includes.
                    let french = project.is_some_and(|p| p.document().is_some_and(|d| latex::is_french(&p.index, &d)));
                    self.document_language = if french { Language::French } else { Language::English };
                }
                self.document_language
            }
            language => language,
        };
        let ctx = ctx.clone();
        self.speller.set_language(language, move || ctx.request_repaint());
        if self.speller.poll() || language == Language::Off {
            self.spelled_for = None;
        }
    }

    pub fn autosave(&mut self, ctx: &egui::Context) {
        let due = self.project.as_ref().is_some_and(|p| p.dirty() && p.last_edit.is_some_and(|t| t.elapsed() >= AUTOSAVE_DELAY));
        if due {
            if self.save_active() && self.cfg.live_preview {
                self.recompile = true;
            }
        } else if self.project.as_ref().is_some_and(ProjectState::dirty) {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    pub fn rescue_after_failure(&mut self) {
        self.write_shared();
        let saved = self.save_active();
        let place = self.toast.take().filter(|_| !saved).map_or(t!("Your text is saved.").into(), |(message, ..)| message);
        if !cfg!(test) {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("rustyteX")
                .set_description(t!("rustyteX has to close because of a mistake in the program. {note}", note = place))
                .show();
        }
    }

    /// Keeps the window open once if the text cannot be saved.
    pub fn check_closing(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.warned && !self.save_active() {
            self.warned = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if let Some((message, ..)) = &mut self.toast {
                *message = t!("{message} Close the window again to leave anyway.", message);
            }
        }
    }

    pub fn update(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.check_closing(&ctx);
        self.shortcuts(&ctx);
        self.poll_compile(&ctx);
        self.update_busy(&ctx);
        self.update_packages(&ctx);
        if let Some(pdf) = self.pdf.as_mut() {
            pdf.poll(&ctx);
        }
        self.autosave(&ctx);
        let dropped = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
        let images = self.take_images(&ctx);
        if let Some(path) = dropped.filter(|_| !images) {
            self.open_path(&path, &ctx);
        }

        if self.recompile && self.project.is_some() && (self.compile_rx.is_none() || self.should_stop()) {
            self.compile(&ctx, true);
        }
        if self.compile_rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        if let Some(project) = self.project.as_mut().filter(|p| p.stale) {
            project.update_index();
        }
        self.update_spelling(&ctx);
        self.update_formulas(&ctx);
        self.update_git(&ctx);
        self.update_share(&ctx);

        self.animate_theme(&ctx);
        self.show(ui, &ctx);
        self.command_palette(&ctx);
        self.dialogs(&ctx);
        self.about_window(&ctx);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Whatever goes wrong while drawing, the text is saved first.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.update(ui)));
        if let Err(cause) = result {
            self.rescue_after_failure();
            std::panic::resume_unwind(cause);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_active();
        save_config(&self.cfg);
        // Leaves no program behind, and no files that are not used again.
        self.compile_stop.request();
        drop(std::mem::replace(&mut *self.build.lock().unwrap_or_else(|e| e.into_inner()), compile::BuildFolder::new()));
    }
}
