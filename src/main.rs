// rustyteX — native offline LaTeX editor for Fedora Linux and Windows.

// Do not open a console window next to the app in Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod compile;
mod highlight;
mod pdf;
mod project;
mod theme;
mod update;
mod view;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};

use compile::{compile_project, find_texbin, pick_root, tex_version, CompileResult};
use pdf::{PageInfo, RenderedPage};
use project::{
    create_project, ensure_welcome, export_zip, import_zip, is_text, is_tex,
    list_tree, load_config, recent_add, save_config, Config, Template, TreeItem,
};

const NO_TEX_HELP: &str = if cfg!(windows) {
    "Install rustyteX with its Windows installer, which includes TeX, or install MiKTeX or TeX Live."
} else {
    "Install it with: sudo dnf install texlive-xetex texlive-collection-latexrecommended"
};

const AUTOSAVE_DELAY: Duration = Duration::from_millis(900);
const RENDER_DEBOUNCE: Duration = Duration::from_millis(90);

#[derive(Clone, Copy, PartialEq)]
enum Zoom {
    Fit,
    Custom(f32),
}

type RenderKey = (usize, u32);

struct RenderMsg {
    seq: u64,
    key: RenderKey,
    result: Result<RenderedPage, String>,
}

struct PdfState {
    bytes: Arc<Vec<u8>>,
    pages: Vec<PageInfo>,
    /// Page at the reading position, shown in the toolbar.
    page: usize,
    zoom: Zoom,
    last_scale: f32,
    /// Rendered pages near the visible area, with the pixel width they were rendered for.
    textures: HashMap<usize, (u32, egui::TextureHandle)>,
    errors: HashMap<usize, (u32, String)>,
    offset_y: f32,
    /// Page to scroll to on the next frame.
    jump: Option<usize>,
    /// Scroll animation: start offset, end offset and start time.
    glide: Option<(f32, f32, Instant)>,
    /// When each page image appeared, to fade it in.
    shown: HashMap<usize, Instant>,
}

impl PdfState {
    fn new(bytes: Vec<u8>) -> Result<Self, String> {
        let pages = pdf::inspect(Arc::new(bytes.clone()))?;
        Ok(Self::with_pages(bytes, pages))
    }

    fn with_pages(bytes: Vec<u8>, pages: Vec<PageInfo>) -> Self {
        Self {
            bytes: Arc::new(bytes),
            pages,
            page: 0,
            zoom: Zoom::Fit,
            last_scale: 1.0,
            textures: HashMap::new(),
            errors: HashMap::new(),
            offset_y: 0.0,
            jump: None,
            glide: None,
            shown: HashMap::new(),
        }
    }

    /// Keeps the reader's place when a document is compiled again.
    fn keep_view_of(&mut self, old: &PdfState) {
        self.zoom = old.zoom;
        self.last_scale = old.last_scale;
        self.offset_y = old.offset_y;
        self.page = old.page.min(self.pages.len() - 1);
        // Show the old images until the new ones are ready. Width 0 marks them as outdated.
        self.textures = old.textures.iter().map(|(page, (_, image))| (*page, (0, image.clone()))).collect();
        self.shown = old.shown.clone();
    }

    fn is_current(&self, (page, px): RenderKey) -> bool {
        self.textures.get(&page).is_some_and(|(w, _)| *w == px)
            || self.errors.get(&page).is_some_and(|(w, _)| *w == px)
    }
}

/// Space around pages, in PDF points. It scales with the zoom like the pages do.
const PAGE_GAP: f32 = 12.0;

/// The top of every page in a continuous column, and the column's height, in PDF points.
fn page_column(pages: &[PageInfo]) -> (Vec<f32>, f32) {
    let mut y = PAGE_GAP;
    let tops = pages
        .iter()
        .map(|p| {
            let top = y;
            y += p.height + PAGE_GAP;
            top
        })
        .collect();
    (tops, y)
}

/// Pixel width to render a page at, in steps so that small size changes reuse the image.
fn render_width(info: PageInfo, scale: f32, pixels_per_point: f32) -> u32 {
    let px = ((info.width * scale * pixels_per_point).round() as u32).clamp(160, 2600);
    let max_for_height = (2900.0 * info.width / info.height) as u32;
    px.min(max_for_height.max(160)).div_ceil(16) * 16
}

struct ProjectState {
    root: PathBuf,
    items: Vec<TreeItem>,
    collapsed: HashSet<String>,
    active: Option<String>,
    /// Document the user opened directly; compiled instead of main.tex.
    main: Option<String>,
    buffer: String,
    saved: String,
    last_edit: Option<Instant>,
}

impl ProjectState {
    fn dirty(&self) -> bool {
        self.active.is_some() && self.buffer != self.saved
    }
    fn refresh(&mut self) {
        self.items = list_tree(&self.root);
    }
    fn name(&self) -> String {
        self.root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.root.display().to_string())
    }
}

enum Dialog {
    None,
    NewProject {
        name: String,
        location: String,
        template: Template,
        error: Option<String>,
        first: bool,
    },
    NewFile {
        name: String,
        error: Option<String>,
        first: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Hash)]
enum BottomTab {
    Problems,
    Log,
}

enum TopAction {
    NewProject,
    NewFile,
    OpenFolder,
    OpenRecent(PathBuf),
    OpenExample,
    CloseProject,
    ImportZip,
    ExportZip,
    Save,
    ExportPdf,
    About,
    Quit,
}

struct App {
    cfg: Config,
    project: Option<ProjectState>,
    dialog: Dialog,
    show_log: bool,
    log: String,
    errors: Vec<String>,
    compile_rx: Option<Receiver<CompileResult>>,
    compile_started: Option<Instant>,
    compile_msg: String,
    pdf: Option<PdfState>,
    texbin: Option<PathBuf>,
    tex_version: String,
    render_rx: Option<Receiver<RenderMsg>>,
    render_seq: u64,
    render_pending: Option<RenderKey>,
    render_want: Option<RenderKey>,
    render_want_since: Instant,
    cursor: (usize, usize),
    toast: Option<(String, bool, Instant)>,
    show_about: bool,
    update_rx: Option<Receiver<Option<String>>>,
    update: Option<String>,
    show_update: bool,
    /// Where the colors are between the light (0) and dark (1) theme.
    darkness: f32,
    show_files: bool,
    bottom_tab: BottomTab,
    /// Line to show in the editor on the next frame.
    goto_line: Option<usize>,
    /// When the welcome page appeared, for its entrance animation.
    welcome_since: Instant,
}

impl App {
    fn new(ctx: &egui::Context, cfg: Config, open: Option<PathBuf>) -> Self {
        theme::install_fonts(ctx);
        let darkness = if cfg.dark { 1.0 } else { 0.0 };
        theme::apply(ctx, darkness);

        let texbin = find_texbin();
        let tex_version = texbin.as_deref().map(tex_version).unwrap_or_default();

        let mut app = Self {
            cfg,
            project: None,
            dialog: Dialog::None,
            show_log: false,
            log: String::new(),
            errors: Vec::new(),
            compile_rx: None,
            compile_started: None,
            compile_msg: "Ready".into(),
            pdf: None,
            texbin,
            tex_version,
            render_rx: None,
            render_seq: 0,
            render_pending: None,
            render_want: None,
            render_want_since: Instant::now(),
            cursor: (1, 1),
            toast: None,
            show_about: false,
            update_rx: None,
            update: None,
            show_update: false,
            darkness,
            show_files: true,
            bottom_tab: BottomTab::Problems,
            goto_line: None,
            welcome_since: Instant::now(),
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
    fn open_path(&mut self, path: &Path, ctx: &egui::Context) -> bool {
        if path.is_dir() {
            return self.open_project(path.to_path_buf(), ctx, true);
        }
        if path.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
            return self.import(path, ctx);
        }
        let (true, Some(dir), Some(name)) = (path.is_file(), path.parent(), path.file_name()) else {
            self.toast(format!("File not found: {}", path.display()), true);
            return false;
        };
        let name = name.to_string_lossy().into_owned();
        if !is_text(&name) {
            self.toast(format!("Not a LaTeX or text file: {}", path.display()), true);
            return false;
        }
        if !self.open_project(dir.to_path_buf(), ctx, false) || !self.select_file(&name) {
            return false;
        }
        // Compile exactly the document that was opened, even next to a main.tex.
        if is_tex(&name) {
            if let Some(p) = self.project.as_mut() {
                p.main = Some(name);
            }
        }
        self.start_compile(ctx);
        true
    }

    fn start_update_check(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(update::newer_version());
            ctx.request_repaint();
        });
        self.update_rx = Some(rx);
    }

    fn toast(&mut self, msg: impl Into<String>, err: bool) {
        self.toast = Some((msg.into(), err, Instant::now()));
    }

    fn save_active(&mut self) -> bool {
        let Some(p) = self.project.as_mut() else {
            return true;
        };
        if p.dirty() {
            let Some(rel) = p.active.clone() else {
                return true;
            };
            let path = p.root.join(&rel);
            match fs::write(&path, p.buffer.as_bytes()) {
                Ok(()) => {
                    p.saved = p.buffer.clone();
                    p.last_edit = None;
                }
                Err(e) => {
                    let msg = format!("Could not save {}: {e}", path.display());
                    self.toast(msg, true);
                    return false;
                }
            }
        }
        true
    }

    fn open_project(&mut self, dir: PathBuf, ctx: &egui::Context, auto_compile: bool) -> bool {
        if !dir.is_dir() {
            self.toast(format!("Folder not found: {}", dir.display()), true);
            self.cfg.recent.retain(|p| *p != dir);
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
            main: None,
            buffer: String::new(),
            saved: String::new(),
            last_edit: None,
        };
        p.refresh();
        let first = p
            .items
            .iter()
            .find(|i| !i.is_dir && i.rel == "main.tex")
            .or_else(|| p.items.iter().find(|i| !i.is_dir && is_tex(&i.rel)))
            .map(|i| i.rel.clone());
        if let Some(rel) = first {
            let path = p.root.join(&rel);
            match fs::read_to_string(&path) {
                Ok(text) => {
                    p.active = Some(rel);
                    p.buffer = text.clone();
                    p.saved = text;
                }
                Err(e) => {
                    self.toast(format!("Could not read {}: {e}", path.display()), true);
                }
            }
        }
        self.project = Some(p);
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
    fn reset_document(&mut self) {
        self.pdf = None;
        self.render_rx = None;
        self.render_pending = None;
        self.render_want = None;
        self.errors.clear();
        self.log.clear();
        self.show_log = false;
        self.compile_rx = None;
        self.compile_started = None;
        self.compile_msg = "Ready".into();
        self.cursor = (1, 1);
    }

    /// Goes back to the welcome page.
    fn close_project(&mut self) {
        if self.save_active() {
            self.project = None;
            self.reset_document();
            self.welcome_since = Instant::now();
        }
    }

    /// Opens the example project, creating it the first time.
    fn open_example(&mut self, ctx: &egui::Context) {
        let ws = project::default_workspace();
        let existing = ws.join("Welcome");
        let dir = if existing.is_dir() { existing } else { ensure_welcome(&ws) };
        self.open_project(dir, ctx, true);
    }

    fn import(&mut self, zip: &Path, ctx: &egui::Context) -> bool {
        let workspace = project::default_workspace();
        let _ = fs::create_dir_all(&workspace);
        match import_zip(zip, &workspace) {
            Ok(dir) => {
                let opened = self.open_project(dir, ctx, true);
                if opened {
                    self.toast("Project imported from ZIP", false);
                }
                opened
            }
            Err(e) => {
                self.toast(e, true);
                false
            }
        }
    }

    /// Shows `rel` in the editor. Returns whether it is now the active file.
    fn select_file(&mut self, rel: &str) -> bool {
        let Some(p) = self.project.as_ref() else {
            return false;
        };
        if p.active.as_deref() == Some(rel) {
            return true;
        }
        if !is_text(rel) {
            self.toast("This file is not a text document and cannot be edited.", false);
            return false;
        }
        let path = p.root.join(rel);
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                self.toast(format!("Could not read {}: {e}", path.display()), true);
                return false;
            }
        };
        if !self.save_active() {
            return false;
        }
        if let Some(p) = self.project.as_mut() {
            p.active = Some(rel.to_string());
            p.saved = text.clone();
            p.buffer = text;
            p.last_edit = None;
        }
        self.cursor = (1, 1);
        true
    }

    fn start_compile(&mut self, ctx: &egui::Context) {
        if self.compile_rx.is_some() {
            return;
        }
        if !self.save_active() {
            return;
        }
        let Some(project) = self.project.as_ref() else {
            return;
        };
        let project_root = project.root.clone();
        let active_path = project.active.as_ref().map(|r| project_root.join(r));
        let opened = project.main.as_ref().map(|r| project_root.join(r)).filter(|p| p.is_file());
        let Some(root_file) = opened.or_else(|| pick_root(&project_root, active_path.as_deref())) else {
            self.errors = vec!["No .tex file found in this project. Create main.tex first.".into()];
            self.log = "No .tex file found in this project. Create main.tex first.".into();
            self.show_log = true;
            self.bottom_tab = BottomTab::Problems;
            self.compile_msg = "Nothing to compile".into();
            return;
        };
        // TeX may have been installed since the app started.
        if self.texbin.is_none() {
            self.texbin = find_texbin();
            self.tex_version = self.texbin.as_deref().map(tex_version).unwrap_or_default();
        }
        let Some(texbin) = self.texbin.clone() else {
            let msg = format!("No TeX engine found. {NO_TEX_HELP}");
            self.errors = vec![msg.clone()];
            self.log = msg;
            self.show_log = true;
            self.bottom_tab = BottomTab::Problems;
            self.compile_msg = "No TeX engine".into();
            return;
        };

        self.errors.clear();
        self.compile_msg = "Compiling…".into();
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let result = compile_project(&project_root, &root_file, &texbin);
            let _ = tx.send(result);
            ctx2.request_repaint();
        });
        self.compile_rx = Some(rx);
        self.compile_started = Some(Instant::now());
    }

    fn poll_compile(&mut self) {
        let msg = self.compile_rx.as_ref().and_then(|rx| rx.try_recv().ok());
        let Some(res) = msg else {
            return;
        };
        self.compile_rx = None;
        self.compile_started = None;
        self.log = res.log.clone();
        if res.ok {
            self.errors.clear();
            if self.bottom_tab == BottomTab::Problems {
                self.show_log = false;
            }
            self.compile_msg = format!("Compiled in {:.1} s", res.elapsed_ms as f32 / 1000.0);
            if let Some(bytes) = res.pdf {
                match PdfState::new(bytes) {
                    Ok(mut state) => {
                        if let Some(old) = &self.pdf {
                            state.keep_view_of(old);
                        }
                        self.pdf = Some(state);
                        self.render_rx = None;
                        self.render_pending = None;
                        self.render_want = None;
                    }
                    Err(e) => {
                        self.errors = vec![e.clone()];
                        self.show_log = true;
            self.bottom_tab = BottomTab::Problems;
                        self.compile_msg = "PDF preview failed".into();
                        self.toast(e, true);
                    }
                }
            } else {
                self.errors = vec!["Compiler reported success but produced no PDF.".into()];
                self.show_log = true;
            self.bottom_tab = BottomTab::Problems;
            }
        } else {
            let mut errs = extract_errors(&res.log);
            if errs.is_empty() {
                errs.push(format!("Compilation failed (exit status {}). Open the log for details.", res.status));
            }
            self.errors = errs;
            self.show_log = true;
            self.bottom_tab = BottomTab::Problems;
            self.compile_msg = "Compilation failed".into();
        }
    }

    fn poll_render(&mut self, ctx: &egui::Context) {
        let msg = self.render_rx.as_ref().and_then(|rx| rx.try_recv().ok());
        let Some(msg) = msg else {
            return;
        };
        self.render_rx = None;
        self.render_pending = None;
        let Some(pdf) = self.pdf.as_mut() else {
            return;
        };
        match msg.result {
            Ok(page) => {
                let image = egui::ColorImage::from_rgba_unmultiplied(page.size, &page.rgba);
                let texture = ctx.load_texture(
                    format!("pdf-page-{}-{}-{}", msg.seq, msg.key.0, msg.key.1),
                    image,
                    egui::TextureOptions::LINEAR,
                );
                pdf.errors.remove(&msg.key.0);
                pdf.textures.insert(msg.key.0, (msg.key.1, texture));
            }
            Err(e) => {
                pdf.errors.insert(msg.key.0, (msg.key.1, e));
            }
        }
    }

    fn start_render(&mut self, ctx: &egui::Context, key: RenderKey) {
        let Some(pdf) = self.pdf.as_ref() else {
            return;
        };
        let bytes = pdf.bytes.clone();
        let (page, target_px) = key;
        self.render_seq += 1;
        let seq = self.render_seq;
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let result = pdf::render_page(bytes, page, target_px);
            let _ = tx.send(RenderMsg { seq, key, result });
            ctx2.request_repaint();
        });
        self.render_rx = Some(rx);
        self.render_pending = Some(key);
        self.render_want_since = Instant::now();
    }

    fn handle_action(&mut self, action: TopAction, ctx: &egui::Context) {
        match action {
            TopAction::NewProject => {
                let ws = project::default_workspace();
                self.dialog = Dialog::NewProject {
                    name: String::new(),
                    location: ws.display().to_string(),
                    template: Template::Report,
                    error: None,
                    first: true,
                };
            }
            TopAction::NewFile => {
                if self.project.is_some() {
                    self.dialog = Dialog::NewFile {
                        name: String::new(),
                        error: None,
                        first: true,
                    };
                } else {
                    self.handle_action(TopAction::NewProject, ctx);
                }
            }
            TopAction::OpenFolder => {
                let start = self
                    .project
                    .as_ref()
                    .map(|p| p.root.parent().map(|d| d.to_path_buf()).unwrap_or_else(|| p.root.clone()))
                    .unwrap_or_else(project::default_workspace);
                if let Some(dir) = rfd::FileDialog::new()
                    .set_title("Open LaTeX project folder")
                    .set_directory(start)
                    .pick_folder()
                {
                    self.open_project(dir, ctx, true);
                }
            }
            TopAction::OpenRecent(path) => {
                self.open_project(path, ctx, true);
            }
            TopAction::OpenExample => self.open_example(ctx),
            TopAction::CloseProject => self.close_project(),
            TopAction::ImportZip => {
                let start = project::default_workspace();
                let _ = fs::create_dir_all(&start);
                if let Some(zip) = rfd::FileDialog::new()
                    .set_title("Import project ZIP")
                    .add_filter("ZIP archive", &["zip"])
                    .set_directory(&start)
                    .pick_file()
                {
                    self.import(&zip, ctx);
                }
            }
            TopAction::ExportZip => {
                let Some((root, name, start)) = self.project.as_ref().map(|p| {
                    (
                        p.root.clone(),
                        p.name(),
                        p.root.parent().map(|d| d.to_path_buf()).unwrap_or_else(project::default_workspace),
                    )
                }) else {
                    self.toast("No project open.", true);
                    return;
                };
                let default_name = format!("{name}.zip");
                if let Some(mut path) = rfd::FileDialog::new()
                    .set_title("Export project as ZIP")
                    .add_filter("ZIP archive", &["zip"])
                    .set_directory(&start)
                    .set_file_name(&default_name)
                    .save_file()
                {
                    if path.extension().is_none() {
                        path.set_extension("zip");
                    }
                    let _ = self.save_active();
                    match export_zip(&root, &path) {
                        Ok(()) => self.toast(format!("Project exported to {}", path.display()), false),
                        Err(e) => self.toast(e, true),
                    }
                }
            }
            TopAction::Save => {
                if self.project.is_some() && self.save_active() {
                    self.toast("File saved", false);
                }
            }
            TopAction::ExportPdf => self.export_pdf(),
            TopAction::About => self.show_about = true,
            TopAction::Quit => {
                self.save_active();
                save_config(&self.cfg);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn export_pdf(&mut self) {
        let Some(pdf) = self.pdf.as_ref() else {
            self.toast("Compile first to produce a PDF.", true);
            return;
        };
        let default_name = self
            .project
            .as_ref()
            .map(|p| format!("{}.pdf", p.name()))
            .unwrap_or_else(|| "document.pdf".into());
        let start = self
            .project
            .as_ref()
            .map(|p| p.root.clone())
            .unwrap_or_else(project::default_workspace);
        if let Some(mut path) = rfd::FileDialog::new()
            .set_title("Export PDF")
            .add_filter("PDF document", &["pdf"])
            .set_directory(&start)
            .set_file_name(&default_name)
            .save_file()
        {
            if path.extension().is_none() {
                path.set_extension("pdf");
            }
            match fs::write(&path, pdf.bytes.as_slice()) {
                Ok(()) => self.toast(format!("PDF saved to {}", path.display()), false),
                Err(e) => self.toast(format!("Could not save PDF: {e}"), true),
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if !matches!(self.dialog, Dialog::None) {
            return;
        }
        let pressed = |key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, key));
        if pressed(egui::Key::S) {
            self.handle_action(TopAction::Save, ctx);
        }
        if pressed(egui::Key::O) {
            self.handle_action(TopAction::OpenFolder, ctx);
        }
        if pressed(egui::Key::N) {
            self.handle_action(TopAction::NewFile, ctx);
        }
        if pressed(egui::Key::W) {
            self.close_project();
        }
        // The rest needs an open project.
        if self.project.is_none() {
            return;
        }
        if pressed(egui::Key::E) {
            self.handle_action(TopAction::ExportPdf, ctx);
        }
        if pressed(egui::Key::B) {
            self.show_files = !self.show_files;
        }
        if pressed(egui::Key::L) {
            self.toggle_log();
        }
        if pressed(egui::Key::Enter) {
            self.start_compile(ctx);
        }
        // Pick up files added or removed by other programs.
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)))) {
            if let Some(p) = self.project.as_mut() {
                p.refresh();
            }
        }
    }

    fn autosave(&mut self, ctx: &egui::Context) {
        let due = self
            .project
            .as_ref()
            .is_some_and(|p| p.dirty() && p.last_edit.is_some_and(|t| t.elapsed() >= AUTOSAVE_DELAY));
        if due {
            self.save_active();
        } else if self.project.as_ref().is_some_and(ProjectState::dirty) {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let mut dlg = std::mem::replace(&mut self.dialog, Dialog::None);
        match &mut dlg {
            Dialog::None => {}
            Dialog::NewProject {
                name,
                location,
                template,
                error,
                first,
            } => {
                let mut keep = true;
                let mut create = false;
                theme::dialog(ctx, "New project").show(ctx, |ui| {
                        theme::dialog_title(ui, "New project", 420.0);
                        let label = ui.label(RichText::new("Project name").weak()).id;
                        let resp = ui.add(egui::TextEdit::singleline(name).hint_text("My thesis").desired_width(f32::INFINITY)).labelled_by(label);
                        if *first {
                            resp.request_focus();
                            *first = false;
                        }
                        ui.add_space(8.0);
                        let label = ui.label(RichText::new("Location").weak()).id;
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(location).desired_width(320.0)).labelled_by(label);
                            if ui.button("Browse…").clicked() {
                                let start = PathBuf::from(location.trim());
                                if let Some(dir) = rfd::FileDialog::new()
                                    .set_title("Choose parent folder")
                                    .set_directory(if start.is_dir() { start } else { project::default_workspace() })
                                    .pick_folder()
                                {
                                    *location = dir.display().to_string();
                                }
                            }
                        });
                        ui.add_space(8.0);
                        let label = ui.label(RichText::new("Template").weak()).id;
                        egui::ComboBox::from_id_salt("template_combo")
                            .selected_text(template.label())
                            .width(220.0)
                            .show_ui(ui, |ui| {
                                for t in Template::ALL {
                                    ui.selectable_value(template, t, t.label());
                                }
                            }).response.labelled_by(label);
                        if let Some(err) = error {
                            ui.add_space(8.0);
                            ui.label(RichText::new(err.as_str()).color(ui.visuals().error_fg_color));
                        }
                        ui.add_space(14.0);
                        let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
                        theme::dialog_buttons(ui, |ui| {
                            create = theme::primary_button(ui, true, "Create project").clicked() || enter;
                            keep = !(ui.button("Cancel").clicked() || escape);
                        });
                    });
                if create {
                    let parent = PathBuf::from(location.trim());
                    match create_project(&parent, name, *template) {
                        Ok(dir) => {
                            keep = false;
                            self.open_project(dir, ctx, true);
                        }
                        Err(e) => *error = Some(e),
                    }
                }
                if keep {
                    self.dialog = dlg;
                }
            }
            Dialog::NewFile { name, error, first } => {
                let mut keep = true;
                let mut create = false;
                theme::dialog(ctx, "New file").show(ctx, |ui| {
                        theme::dialog_title(ui, "New file", 420.0);
                        let label = ui.label(RichText::new("Name, with a folder if needed").weak()).id;
                        let resp = ui.add(
                            egui::TextEdit::singleline(name)
                                .hint_text("chapter1.tex")
                                .desired_width(f32::INFINITY),
                        ).labelled_by(label);
                        if *first {
                            resp.request_focus();
                            *first = false;
                        }
                        if let Some(err) = error {
                            ui.add_space(8.0);
                            ui.label(RichText::new(err.as_str()).color(ui.visuals().error_fg_color));
                        }
                        ui.add_space(14.0);
                        let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
                        theme::dialog_buttons(ui, |ui| {
                            create = theme::primary_button(ui, true, "Create file").clicked() || enter;
                            keep = !(ui.button("Cancel").clicked() || escape);
                        });
                    });
                if create {
                    let rel = name.trim().replace('\\', "/");
                    let valid = !rel.is_empty()
                        && !rel.starts_with('/')
                        && !rel.contains(':')
                        && rel.split('/').all(|part| !part.is_empty() && part != "." && part != "..");
                    if !valid {
                        *error = Some("Enter a valid relative path such as chapter1.tex or sections/intro.tex.".into());
                    } else if !is_text(&rel) {
                        *error = Some("Use a text/LaTeX extension: .tex, .bib, .sty, .cls, .txt or .md.".into());
                    } else if let Some(p) = self.project.as_ref() {
                        let path = p.root.join(&rel);
                        if path.exists() {
                            *error = Some("A file with this name already exists.".into());
                        } else {
                            let res = path
                                .parent()
                                .map(fs::create_dir_all)
                                .transpose()
                                .and_then(|_| fs::write(&path, b""));
                            match res {
                                Ok(()) => {
                                    keep = false;
                                    let rel2 = rel.clone();
                                    if let Some(p) = self.project.as_mut() {
                                        p.refresh();
                                    }
                                    self.select_file(&rel2);
                                }
                                Err(e) => *error = Some(format!("Could not create file: {e}")),
                            }
                        }
                    }
                }
                if keep {
                    self.dialog = dlg;
                }
            }
        }
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        if !self.show_about {
            return;
        }
        let mut close = false;
        let response = theme::dialog(ctx, "About").show(ctx, |ui| {
                theme::dialog_title(ui, "rustyteX", 380.0);
                ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                ui.label("An offline LaTeX reader and editor for Windows and Fedora.");
                ui.hyperlink_to("Project page", "https://github.com/mouradbenabdallah/rustyteX");
                ui.add_space(8.0);
                if ui.checkbox(&mut self.cfg.check_updates, "Check for updates at startup").changed() {
                    save_config(&self.cfg);
                }
                ui.add_space(8.0);
                ui.separator();
                if let Some(bin) = &self.texbin {
                    ui.label(&self.tex_version);
                    ui.label(RichText::new(bin.display().to_string()).weak());
                } else {
                    ui.label("TeX is not installed.");
                    ui.label(RichText::new(NO_TEX_HELP).weak());
                }
                ui.add_space(12.0);
                theme::dialog_buttons(ui, |ui| close = ui.button("Close").clicked());
            });
        if close || response.should_close() {
            self.show_about = false;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.update(ui);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_active();
        save_config(&self.cfg);
    }
}

impl App {
    fn update(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.shortcuts(&ctx);
        self.poll_compile();
        self.poll_render(&ctx);
        self.autosave(&ctx);
        let dropped = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
        if let Some(path) = dropped {
            self.open_path(&path, &ctx);
        }

        if self.compile_rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }

        self.animate_theme(&ctx);
        self.show(ui, &ctx);
        self.dialogs(&ctx);
        self.about_window(&ctx);

        // Debounced PDF page rendering.
        if let Some(want) = self.render_want {
            let already_done = self.pdf.as_ref().is_none_or(|p| p.is_current(want));
            // Wait only when resizing a page that is already visible; show new pages at once.
            let resizing = self.pdf.as_ref().is_some_and(|p| p.textures.contains_key(&want.0));
            let debounce = if resizing { RENDER_DEBOUNCE } else { Duration::ZERO };
            let already_pending = self.render_pending == Some(want);
            if !already_done && !already_pending {
                if self.render_want_since.elapsed() >= debounce {
                    // One page at a time; a finished render repaints and starts the next.
                    if self.render_rx.is_none() {
                        self.start_render(&ctx, want);
                    }
                } else {
                    ctx.request_repaint_after(Duration::from_millis(30));
                }
            }
        }
    }
}

fn is_error_line(trimmed: &str) -> bool {
    let file_line_error = {
        let mut parts = trimmed.splitn(3, ':');
        match (parts.next(), parts.next()) {
            (Some(file), Some(line)) => {
                (file.ends_with(".tex") || file.ends_with(".sty") || file.ends_with(".cls") || file.ends_with(".ltx"))
                    && line.trim().parse::<u32>().is_ok()
            }
            _ => false,
        }
    };
    trimmed.contains(": error:")
        || file_line_error
        || trimmed.starts_with("! ")
        || trimmed.starts_with("! LaTeX Error")
        || trimmed.starts_with("! Package")
        || trimmed.contains("Fatal error occurred")
}

fn extract_errors(log: &str) -> Vec<String> {
    let lines: Vec<&str> = log.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() && out.len() < 8 {
        let trimmed = lines[i].trim();
        if is_error_line(trimmed) {
            let mut entry = trimmed.to_string();
            if i + 1 < lines.len() {
                let next = lines[i + 1].trim();
                if !next.is_empty() && !is_error_line(next) && next.len() < 160 && !next.starts_with("See the LaTeX manual") {
                    entry.push_str(" — ");
                    entry.push_str(next);
                    i += 1;
                }
            }
            if !out.contains(&entry) {
                out.push(entry);
            }
        }
        i += 1;
    }
    out
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("rustyteX {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("rustyteX {} — native offline LaTeX editor", env!("CARGO_PKG_VERSION"));
        println!();
        println!("Usage: rustytex [FILE.tex | PROJECT_FOLDER] [--version] [--help]");
        println!();
        println!("Environment variables:");
        println!("  TEXBIN   folder containing xelatex (default: the included TeX, or an installed one)");
        return Ok(());
    }
    if let Some(bin) = find_texbin() {
        println!("rustyteX {} — engine: {}", env!("CARGO_PKG_VERSION"), tex_version(&bin));
    } else {
        println!("rustyteX {} — no native xelatex found (install MiKTeX or TeX Live, or set TEXBIN)", env!("CARGO_PKG_VERSION"));
    }
    let open = std::env::args_os().nth(1).and_then(|a| std::path::absolute(a).ok());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("rustyteX")
            // Lets Wayland desktops match the window to rustytex.desktop.
            .with_app_id("rustytex")
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../packaging/rustytex.png"))
                    .expect("the bundled icon is a valid PNG"),
            )
            .with_inner_size([1380.0, 880.0])
            .with_min_inner_size([1000.0, 640.0]),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "rustyteX",
        options,
        Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx, load_config(), open)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::unique_dir;

    #[test]
    fn pages_form_one_column() {
        let a4 = PageInfo { width: 595.0, height: 842.0 };
        let slide = PageInfo { width: 400.0, height: 300.0 };
        let (tops, height) = page_column(&[a4, slide, a4]);
        assert_eq!(tops, [12.0, 866.0, 1178.0]);
        assert_eq!(height, 2032.0);
    }

    #[test]
    fn extracts_tex_errors() {
        let log = "This is XeTeX\n./main.tex:12: Undefined control sequence.\n! LaTeX Error: File `foo.sty' not found.\nSee the LaTeX manual.\n";
        let errs = extract_errors(log);
        assert!(errs.iter().any(|e| e.contains("Undefined control sequence")));
        assert!(errs.iter().any(|e| e.contains("File `foo.sty' not found")));
    }

    #[test]
    fn zip_roundtrip_keeps_project_files() {
        let base = unique_dir(&std::env::temp_dir(), "rustytex-zip-test");
        let src = base.join("src");
        let out = base.join("out.zip");
        fs::create_dir_all(src.join("chapters")).unwrap();
        fs::write(src.join("main.tex"), "\\documentclass{article}").unwrap();
        fs::write(src.join("chapters/one.tex"), "Hello").unwrap();
        fs::write(src.join("main.aux"), "junk").unwrap();
        export_zip(&src, &out).unwrap();
        let dest = base.join("workspace");
        fs::create_dir_all(&dest).unwrap();
        let extracted = import_zip(&out, &dest).unwrap();
        assert!(extracted.join("main.tex").is_file());
        assert!(extracted.join("chapters/one.tex").is_file());
        assert!(!extracted.join("main.aux").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn create_project_writes_template() {
        let parent = unique_dir(&std::env::temp_dir(), "rustytex-project-test");
        fs::create_dir_all(&parent).unwrap();
        let dir = create_project(&parent, "My Thesis", Template::Article).unwrap();
        let main = fs::read_to_string(dir.join("main.tex")).unwrap();
        assert!(main.contains("My Thesis"));
        let err = create_project(&parent, "My Thesis", Template::Article).unwrap_err();
        assert!(err.contains("already exists"));
        let _ = fs::remove_dir_all(&parent);
    }
}
