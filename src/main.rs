// rustyteX — native offline LaTeX editor for Fedora Linux and Windows.

// Do not open a console window next to the app in Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod compile;
mod pdf;
mod project;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Frame, Id, Layout, Margin, Order, RichText,
    Stroke, Vec2,
};

use compile::{compile_project, find_texbin, pick_root, tex_version, CompileResult};
use pdf::{PageInfo, RenderedPage};
use project::{
    collapse_ancestors, create_project, ensure_welcome, export_zip, import_zip, is_text, is_tex,
    list_tree, load_config, recent_add, save_config, Config, Template, TreeItem,
};

const ACCENT: Color32 = Color32::from_rgb(236, 112, 52);
const ACCENT_HOVER: Color32 = Color32::from_rgb(245, 130, 72);
const OK_GREEN: Color32 = Color32::from_rgb(88, 190, 130);
const ERR_RED: Color32 = Color32::from_rgb(240, 100, 100);
const MUTED: Color32 = Color32::from_rgb(145, 152, 166);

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
    page: usize,
    zoom: Zoom,
    last_scale: f32,
    texture: Option<egui::TextureHandle>,
    tex_key: Option<RenderKey>,
    render_err: Option<String>,
}

impl PdfState {
    fn new(bytes: Vec<u8>) -> Result<Self, String> {
        let bytes = Arc::new(bytes);
        let pages = pdf::inspect(bytes.clone())?;
        Ok(Self {
            bytes,
            pages,
            page: 0,
            zoom: Zoom::Fit,
            last_scale: 1.0,
            texture: None,
            tex_key: None,
            render_err: None,
        })
    }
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

enum TopAction {
    NewProject,
    NewFile,
    OpenFolder,
    OpenRecent(PathBuf),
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
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> Self {
        let cfg = load_config();
        apply_theme(&cc.egui_ctx, cfg.dark);
        cc.egui_ctx.all_styles_mut(|style| {
            style.spacing.item_spacing = Vec2::new(8.0, 6.0);
            style.spacing.button_padding = Vec2::new(10.0, 6.0);
            style.spacing.interact_size.y = 30.0;
        });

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
        };

        if let Some(path) = open {
            if app.open_path(&path, &cc.egui_ctx) {
                return app;
            }
        }
        let start = app
            .cfg
            .last_project
            .clone()
            .filter(|p| p.is_dir())
            .or_else(|| app.cfg.recent.iter().find(|p| p.is_dir()).cloned())
            .unwrap_or_else(|| {
                let ws = project::default_workspace();
                let _ = fs::create_dir_all(&ws);
                ensure_welcome(&ws)
            });
        app.open_project(start, &cc.egui_ctx, true);
        app
    }

    /// Opens a project folder, or a file inside its parent folder. Used for command-line
    /// arguments, file associations and drag and drop.
    fn open_path(&mut self, path: &Path, ctx: &egui::Context) -> bool {
        if path.is_dir() {
            return self.open_project(path.to_path_buf(), ctx, true);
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

        self.cfg.last_project = Some(dir.clone());
        recent_add(&mut self.cfg.recent, &dir);
        save_config(&self.cfg);

        if auto_compile && self.project.as_ref().and_then(|p| p.active.as_ref()).is_some() {
            self.start_compile(ctx);
        }
        true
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
        self.errors.clear();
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
            self.compile_msg = "Nothing to compile".into();
            return;
        };
        let Some(texbin) = self.texbin.clone() else {
            let msg = "No native TeX engine found. Install MiKTeX or TeX Live, or set TEXBIN to a folder containing xelatex, then restart rustyteX.".to_string();
            self.errors = vec![msg.clone()];
            self.log = msg;
            self.show_log = true;
            self.compile_msg = "No TeX engine".into();
            self.toast("No TeX engine found — set TEXBIN", true);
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
            self.show_log = false;
            let passes = if res.passes == 1 { "1 pass".to_string() } else { format!("{} passes", res.passes) };
            self.compile_msg = format!("Compiled in {} ms · {}", res.elapsed_ms, passes);
            if let Some(bytes) = res.pdf {
                let kb = bytes.len() as f32 / 1024.0;
                match PdfState::new(bytes) {
                    Ok(state) => {
                        self.toast(
                            format!("Compiled in {} ms · {} page{} · {:.0} KB", res.elapsed_ms, state.pages.len(), if state.pages.len() == 1 { "" } else { "s" }, kb),
                            false,
                        );
                        self.pdf = Some(state);
                        self.render_rx = None;
                        self.render_pending = None;
                        self.render_want = None;
                    }
                    Err(e) => {
                        self.errors = vec![e.clone()];
                        self.show_log = true;
                        self.compile_msg = "PDF preview failed".into();
                        self.toast(e, true);
                    }
                }
            } else {
                self.errors = vec!["Compiler reported success but produced no PDF.".into()];
                self.show_log = true;
            }
        } else {
            let mut errs = extract_errors(&res.log);
            if errs.is_empty() {
                errs.push(format!("Compilation failed (exit status {}). Open the log for details.", res.status));
            }
            self.errors = errs;
            self.show_log = true;
            self.compile_msg = format!("Compilation failed · {} ms", res.elapsed_ms);
            self.toast("Compilation failed — see errors and log", true);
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
                pdf.texture = Some(texture);
                pdf.tex_key = Some(msg.key);
                pdf.render_err = None;
            }
            Err(e) => {
                pdf.tex_key = None;
                pdf.render_err = Some(e);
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
                    self.toast("Open or create a project first.", true);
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
            TopAction::ImportZip => {
                let start = project::default_workspace();
                let _ = fs::create_dir_all(&start);
                if let Some(zip) = rfd::FileDialog::new()
                    .set_title("Import project ZIP")
                    .add_filter("ZIP archive", &["zip"])
                    .set_directory(&start)
                    .pick_file()
                {
                    match import_zip(&zip, &start) {
                        Ok(dir) => {
                            self.open_project(dir, ctx, true);
                            self.toast("Project imported from ZIP", false);
                        }
                        Err(e) => self.toast(e, true),
                    }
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
                if self.save_active() {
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
        let (save, compile, open) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::S),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::O),
            )
        });
        if save {
            self.handle_action(TopAction::Save, ctx);
        }
        if open {
            self.handle_action(TopAction::OpenFolder, ctx);
        }
        if compile {
            self.start_compile(ctx);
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

    fn top_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let top_fill = if self.cfg.dark { Color32::from_rgb(20, 22, 27) } else { Color32::from_rgb(255, 255, 255) };
        let mut action: Option<TopAction> = None;
        let mut compile_clicked = false;
        let mut toggle_theme = false;
        let mut toggle_log = false;

        egui::Panel::top("top_bar")
            .exact_size(54.0)
            .frame(Frame::new().fill(top_fill).inner_margin(Margin::symmetric(14, 8)))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new("rusty").size(20.0).strong().color(ui.visuals().text_color()));
                    ui.add_space(-ui.spacing().item_spacing.x);
                    ui.label(RichText::new("TeX").size(20.0).strong().color(ACCENT));
                    ui.add_space(8.0);

                    ui.menu_button("File", |ui| {
                        ui.set_min_width(230.0);
                        if ui.button("New project…").clicked() {
                            action = Some(TopAction::NewProject);
                            ui.close();
                        }
                        if ui.button("New file…").clicked() {
                            action = Some(TopAction::NewFile);
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Open project folder…    Ctrl+O").clicked() {
                            action = Some(TopAction::OpenFolder);
                            ui.close();
                        }
                        if !self.cfg.recent.is_empty() {
                            ui.menu_button("Open recent", |ui| {
                                ui.set_min_width(300.0);
                                for p in self.cfg.recent.clone() {
                                    let label = p
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| p.display().to_string());
                                    if ui
                                        .button(label)
                                        .on_hover_text(p.display().to_string())
                                        .clicked()
                                    {
                                        action = Some(TopAction::OpenRecent(p));
                                        ui.close();
                                    }
                                }
                            });
                        }
                        ui.separator();
                        if ui.button("Import ZIP…").clicked() {
                            action = Some(TopAction::ImportZip);
                            ui.close();
                        }
                        if ui.button("Export project as ZIP…").clicked() {
                            action = Some(TopAction::ExportZip);
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Save    Ctrl+S").clicked() {
                            action = Some(TopAction::Save);
                            ui.close();
                        }
                        if ui.button("Export PDF as…").clicked() {
                            action = Some(TopAction::ExportPdf);
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Quit").clicked() {
                            action = Some(TopAction::Quit);
                            ui.close();
                        }
                    });

                    if ui
                        .button("Save")
                        .on_hover_text("Save current file (Ctrl+S)")
                        .clicked()
                    {
                        action = Some(TopAction::Save);
                    }
                    if ui
                        .button("Help")
                        .on_hover_text("About rustyteX")
                        .clicked()
                    {
                        action = Some(TopAction::About);
                    }

                    if let Some(p) = self.project.as_ref() {
                        ui.separator();
                        ui.label(RichText::new(p.name()).color(MUTED));
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let btn = egui::Button::new(RichText::new("Compile").strong().color(Color32::WHITE))
                            .fill(ACCENT)
                            .stroke(Stroke::NONE);
                        let resp = ui
                            .add_enabled(self.compile_rx.is_none() && self.project.is_some(), btn)
                            .on_hover_text("Compile the project with XeTeX (Ctrl+Enter)");
                        if resp.clicked() {
                            compile_clicked = true;
                        }
                        if self.show_log {
                            if ui.selectable_label(true, "Log").clicked() {
                                toggle_log = true;
                            }
                        } else if ui.button("Log").clicked() {
                            toggle_log = true;
                        }
                        if ui
                            .button(if self.cfg.dark { "Light" } else { "Dark" })
                            .on_hover_text("Switch color theme")
                            .clicked()
                        {
                            toggle_theme = true;
                        }
                        ui.add_space(4.0);
                        if self.compile_rx.is_some() {
                            ui.spinner();
                            ui.label(RichText::new("Compiling…").color(ACCENT));
                        } else {
                            let color = if self.errors.is_empty() { MUTED } else { ERR_RED };
                            ui.label(RichText::new(&self.compile_msg).color(color).small());
                        }
                    });
                });
            });

        if toggle_theme {
            self.cfg.dark = !self.cfg.dark;
            apply_theme(ctx, self.cfg.dark);
            save_config(&self.cfg);
        }
        if toggle_log {
            self.show_log = !self.show_log;
        }
        if let Some(a) = action {
            self.handle_action(a, ctx);
        }
        if compile_clicked {
            self.start_compile(ctx);
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui, _ctx: &egui::Context) {
        let fill = if self.cfg.dark { Color32::from_rgb(20, 22, 27) } else { Color32::from_rgb(236, 237, 240) };
        let mut font_delta = 0.0f32;
        let mut export_clicked = false;
        egui::Panel::bottom("status_bar")
            .exact_size(28.0)
            .frame(Frame::new().fill(fill).inner_margin(Margin::symmetric(12, 4)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(p) = self.project.as_ref() {
                        let path_text = p.root.display().to_string();
                        ui.label(RichText::new(path_text).small().color(MUTED));
                        if p.active.is_some() {
                            ui.separator();
                            let text = &p.buffer;
                            let lines = text.lines().count().max(1);
                            let words = text.split_whitespace().count();
                            let (ln, col) = self.cursor;
                            ui.label(RichText::new(format!("{lines} lines · {words} words · Ln {ln}, Col {col}")).small().color(MUTED));
                        }
                    } else {
                        ui.label(RichText::new("No project open").small().color(MUTED));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("A+").on_hover_text("Larger editor font").clicked() {
                            font_delta = 1.0;
                        }
                        if ui.small_button("A−").on_hover_text("Smaller editor font").clicked() {
                            font_delta = -1.0;
                        }
                        ui.label(RichText::new(format!("{:.0} pt", self.cfg.font_size)).small().color(MUTED));
                        if self.pdf.is_some() {
                            ui.separator();
                            if ui.small_button("Export PDF").clicked() {
                                export_clicked = true;
                            }
                        }
                        ui.separator();
                        if self.texbin.is_some() {
                            ui.label(RichText::new("Native XeTeX ready").small().color(OK_GREEN))
                                .on_hover_text(if self.tex_version.is_empty() { "Engine found" } else { &self.tex_version });
                        } else {
                            ui.label(RichText::new("No TeX engine").small().color(ERR_RED))
                                .on_hover_text("Install MiKTeX or TeX Live, or set TEXBIN to a folder containing xelatex");
                        }
                    });
                });
            });
        if font_delta != 0.0 {
            self.cfg.font_size = (self.cfg.font_size + font_delta).clamp(10.0, 28.0);
            save_config(&self.cfg);
        }
        if export_clicked {
            self.export_pdf();
        }
    }

    fn log_panel(&mut self, ui: &mut egui::Ui, _ctx: &egui::Context) {
        if !self.show_log {
            return;
        }
        let fill = if self.cfg.dark { Color32::from_rgb(22, 24, 29) } else { Color32::from_rgb(246, 247, 249) };
        egui::Panel::bottom("log_panel")
            .resizable(true)
            .default_size(180.0)
            .min_size(90.0)
            .max_size(520.0)
            .frame(Frame::new().fill(fill).inner_margin(Margin::symmetric(12, 8)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("COMPILATION LOG").small().strong().color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Close").clicked() {
                            self.show_log = false;
                        }
                        if ui.small_button("Copy").clicked() {
                            ui.ctx().copy_text(self.log.clone());
                            self.toast("Log copied to clipboard", false);
                        }
                    });
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("log_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.log.trim().is_empty() {
                            ui.label(RichText::new("The compilation log will appear here.").color(MUTED));
                        } else {
                            ui.add(
                                egui::Label::new(RichText::new(&self.log).monospace().size(12.0))
                                    .selectable(true)
                                    .wrap(),
                            );
                        }
                    });
            });
    }

    fn left_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut select: Option<String> = None;
        let mut toggle: Option<String> = None;
        let mut new_file = false;
        let mut new_project = false;
        let mut refresh = false;

        egui::Panel::left("files_panel")
            .resizable(true)
            .default_size(250.0)
            .min_size(190.0)
            .max_size(400.0)
            .show(ui, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("PROJECT").small().strong().color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("+ Project").on_hover_text("New project").clicked() {
                            new_project = true;
                        }
                        if ui.small_button("+ File").on_hover_text("New file in this project").clicked() {
                            new_file = true;
                        }
                    });
                });
                if let Some(p) = self.project.as_ref() {
                    let name = p.name();
                    ui.label(RichText::new(name).strong().size(15.0))
                        .on_hover_text(p.root.display().to_string());
                }
                ui.separator();

                let Some(p) = self.project.as_ref() else {
                    ui.add_space(20.0);
                    ui.label(RichText::new("No project open.").color(MUTED));
                    return;
                };

                egui::ScrollArea::vertical()
                    .id_salt("files_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for item in &p.items {
                            if collapse_ancestors(&item.rel, &p.collapsed) {
                                continue;
                            }
                            ui.horizontal(|ui| {
                                ui.add_space(item.depth as f32 * 13.0);
                                if item.is_dir {
                                    let is_collapsed = p.collapsed.contains(&item.rel);
                                    let arrow = if is_collapsed { "+" } else { "-" };
                                    let label = RichText::new(format!("{arrow} {}", item.name)).strong();
                                    if ui.selectable_label(false, label).clicked() {
                                        toggle = Some(item.rel.clone());
                                    }
                                } else if is_text(&item.rel) {
                                    let selected = p.active.as_deref() == Some(item.rel.as_str());
                                    let label = RichText::new(format!("  {}", item.name));
                                    let resp = ui.selectable_label(selected, label);
                                    if resp.clicked() {
                                        select = Some(item.rel.clone());
                                    }
                                    resp.on_hover_text(&item.rel);
                                } else {
                                    ui.label(RichText::new(format!("  {}", item.name)).weak())
                                        .on_hover_text(format!("{} (binary file)", item.rel));
                                }
                            });
                        }
                        if p.items.is_empty() {
                            ui.add_space(12.0);
                            ui.label(RichText::new("Empty folder. Use + File to create main.tex.").color(MUTED));
                        }
                    });
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.add_space(4.0);
                    if ui.small_button("Refresh tree").clicked() {
                        refresh = true;
                    }
                });
            });

        if let Some(rel) = toggle {
            if let Some(p) = self.project.as_mut() {
                if !p.collapsed.remove(&rel) {
                    p.collapsed.insert(rel);
                }
            }
        }
        if let Some(rel) = select {
            self.select_file(&rel);
        }
        if refresh {
            if let Some(p) = self.project.as_mut() {
                p.refresh();
            }
        }
        if new_file {
            self.handle_action(TopAction::NewFile, ctx);
        }
        if new_project {
            self.handle_action(TopAction::NewProject, ctx);
        }
    }

    fn pdf_panel(&mut self, ui: &mut egui::Ui, _ctx: &egui::Context) {
        let mut export_clicked = false;
        egui::Panel::right("pdf_panel")
            .resizable(true)
            .default_size(560.0)
            .min_size(320.0)
            .max_size(1300.0)
            .show(ui, |ui| {
                ui.add_space(6.0);
                let has_pdf = self.pdf.is_some();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("PDF PREVIEW").small().strong().color(MUTED));
                    if let Some(pdf) = self.pdf.as_mut() {
                        ui.separator();
                        if ui
                            .add_enabled(pdf.page > 0, egui::Button::new("<"))
                            .on_hover_text("Previous page")
                            .clicked()
                        {
                            pdf.page -= 1;
                        }
                        ui.label(format!("{} / {}", pdf.page + 1, pdf.pages.len()));
                        if ui
                            .add_enabled(pdf.page + 1 < pdf.pages.len(), egui::Button::new(">"))
                            .on_hover_text("Next page")
                            .clicked()
                        {
                            pdf.page += 1;
                        }
                        ui.separator();
                        if ui.button("−").on_hover_text("Zoom out").clicked() {
                            let base = pdf.last_scale.clamp(0.2, 5.0);
                            pdf.zoom = Zoom::Custom((base / 1.15).clamp(0.25, 4.0));
                        }
                        let zoom_label = match pdf.zoom {
                            Zoom::Fit => "Fit".to_string(),
                            Zoom::Custom(z) => format!("{:.0}%", z * 100.0),
                        };
                        ui.label(RichText::new(zoom_label).monospace());
                        if ui.button("+").on_hover_text("Zoom in").clicked() {
                            let base = pdf.last_scale.clamp(0.2, 5.0);
                            pdf.zoom = Zoom::Custom((base * 1.15).clamp(0.25, 4.0));
                        }
                        if ui
                            .selectable_label(matches!(pdf.zoom, Zoom::Fit), "Fit")
                            .on_hover_text("Fit page width")
                            .clicked()
                        {
                            pdf.zoom = Zoom::Fit;
                        }
                        if ui
                            .selectable_label(false, "100%")
                            .on_hover_text("Actual size")
                            .clicked()
                        {
                            pdf.zoom = Zoom::Custom(1.0);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Export PDF").clicked() {
                                export_clicked = true;
                            }
                        });
                    }
                });
                ui.separator();

                if !has_pdf {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("No PDF preview yet").size(17.0).strong());
                        ui.add_space(6.0);
                        ui.label(RichText::new("Press Compile to build your project with native XeTeX.").color(MUTED));
                        ui.add_space(18.0);
                        if self.texbin.is_some() {
                            ui.label(RichText::new("Native engine available").color(OK_GREEN).strong());
                            ui.label(RichText::new(&self.tex_version).small().color(MUTED));
                        } else {
                            ui.colored_label(ERR_RED, "No TeX engine found");
                            ui.label(
                                RichText::new("Install MiKTeX or TeX Live, or set TEXBIN to a folder containing xelatex.")
                                    .small()
                                    .color(MUTED),
                            );
                        }
                    });
                    return;
                }

                let mut want: Option<RenderKey> = None;
                if let Some(pdf) = self.pdf.as_mut() {
                    pdf.page = pdf.page.min(pdf.pages.len().saturating_sub(1));
                    let page_index = pdf.page;
                    let info = pdf.pages[page_index];
                    egui::ScrollArea::both()
                        .id_salt("pdf_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let avail_w = ui.available_width().max(120.0);
                            let logical_w = match pdf.zoom {
                                Zoom::Fit => (avail_w - 28.0).max(100.0),
                                Zoom::Custom(z) => (info.width * z).max(60.0),
                            };
                            let logical_h = logical_w * info.height / info.width;
                            let ppp = ui.ctx().pixels_per_point();
                            let mut target_px = ((logical_w * ppp).round() as u32).clamp(160, 2600);
                            let max_w_for_height = (2900.0 * info.width / info.height) as u32;
                            target_px = target_px.min(max_w_for_height.max(160));
                            target_px = ((target_px + 8) / 16) * 16;
                            let key: RenderKey = (page_index, target_px.max(160));
                            pdf.last_scale = logical_w / info.width;

                            let same_page_tex = pdf.tex_key.map(|k| k.0) == Some(page_index);
                            if pdf.texture.is_some() && same_page_tex {
                                let tex = pdf.texture.as_ref().unwrap();
                                let ratio = if pdf.tex_key.map(|k| k.0) == Some(page_index) {
                                    // Keep the aspect ratio of the rendered page.
                                    info.height / info.width
                                } else {
                                    logical_h / logical_w
                                };
                                let disp_size = Vec2::new(logical_w, logical_w * ratio);
                                let extra = ((avail_w - 28.0 - logical_w) * 0.5).max(0.0);
                                ui.add_space(14.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(14.0 + extra);
                                    Frame::new()
                                        .fill(Color32::WHITE)
                                        .corner_radius(CornerRadius::same(2))
                                        .shadow(egui::epaint::Shadow {
                                            offset: [0, 4],
                                            blur: 18,
                                            spread: 0,
                                            color: Color32::from_black_alpha(90),
                                        })
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::Image::new(egui::load::SizedTexture::new(
                                                    tex.id(),
                                                    disp_size,
                                                ))
                                                .fit_to_exact_size(disp_size),
                                            );
                                        });
                                });
                                ui.add_space(20.0);
                            } else if let Some(err) = &pdf.render_err {
                                ui.add_space(50.0);
                                ui.vertical_centered(|ui| {
                                    ui.colored_label(ERR_RED, format!("Could not render preview: {err}"));
                                });
                            } else {
                                ui.add_space(90.0);
                                ui.vertical_centered(|ui| {
                                    ui.spinner();
                                    ui.add_space(4.0);
                                    ui.label(RichText::new("Rendering page…").color(MUTED));
                                });
                            }

                            if pdf.tex_key != Some(key) || !same_page_tex {
                                want = Some(key);
                            }
                        });
                }
                if let Some(key) = want {
                    let changed = self.render_want != Some(key);
                    self.render_want = Some(key);
                    if changed {
                        self.render_want_since = Instant::now();
                    }
                }
            });
        if export_clicked {
            self.export_pdf();
        }
    }

    fn center_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut select_show_log = false;
        let mut save_clicked = false;
        let mut changed = false;
        let mut cursor_char: Option<usize> = None;

        let editor_bg = if self.cfg.dark { Color32::from_rgb(17, 19, 23) } else { Color32::WHITE };
        egui::CentralPanel::default()
            .frame(Frame::new().fill(editor_bg).inner_margin(Margin::same(0)))
            .show(ui, |ui| {
                // File header
                let header_fill = if self.cfg.dark { Color32::from_rgb(25, 27, 33) } else { Color32::from_rgb(248, 249, 251) };
                Frame::new()
                    .fill(header_fill)
                    .inner_margin(Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if let Some(p) = self.project.as_ref() {
                                if let Some(rel) = &p.active {
                                    ui.label(RichText::new(rel).strong());
                                    if p.dirty() {
                                        ui.label(RichText::new("unsaved").small().color(ACCENT));
                                    } else {
                                        ui.label(RichText::new("saved").small().color(OK_GREEN));
                                    }
                                } else {
                                    ui.label(RichText::new("No file open").color(MUTED));
                                }
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let dirty = self.project.as_ref().is_some_and(ProjectState::dirty);
                                let active = self.project.as_ref().and_then(|p| p.active.as_ref()).is_some();
                                if ui.add_enabled(active, egui::Button::new("Save")).clicked() {
                                    save_clicked = true;
                                }
                                if dirty {
                                    ui.label(RichText::new("Ctrl+S").small().color(MUTED));
                                }
                            });
                        });
                    });

                if !self.errors.is_empty() {
                    Frame::new()
                        .fill(Color32::from_rgba_unmultiplied(180, 50, 50, 55))
                        .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(240, 100, 100, 120)))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Compilation failed").strong().color(ERR_RED));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button("Show log").clicked() {
                                        select_show_log = true;
                                    }
                                });
                            });
                            for e in self.errors.iter().take(4) {
                                ui.add(
                                    egui::Label::new(RichText::new(e).monospace().size(12.0).color(ERR_RED))
                                        .wrap(),
                                );
                            }
                            if self.errors.len() > 4 {
                                ui.label(RichText::new(format!("… and {} more errors (see log)", self.errors.len() - 4)).small().color(ERR_RED));
                            }
                        });
                }

                let has_active = self.project.as_ref().and_then(|p| p.active.as_ref()).is_some();
                if !has_active {
                    ui.add_space(70.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("No file selected").size(18.0).strong());
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("Choose a .tex file in the project tree, or create a new one with + File.")
                                .color(MUTED),
                        );
                        ui.add_space(16.0);
                        if let Some(p) = self.project.as_ref() {
                            if p.items.is_empty() {
                                let btn = egui::Button::new(RichText::new("Create main.tex").strong().color(Color32::WHITE))
                                    .fill(ACCENT)
                                    .stroke(Stroke::NONE);
                                if ui.add(btn).clicked() {
                                    save_clicked = false;
                                    self.dialog = Dialog::NewFile {
                                        name: "main.tex".into(),
                                        error: None,
                                        first: true,
                                    };
                                }
                            }
                        }
                    });
                    return;
                }

                let font_size = self.cfg.font_size;
                if let Some(p) = self.project.as_mut() {
                    egui::ScrollArea::vertical()
                        .id_salt(("editor_scroll", p.active.clone().unwrap_or_default()))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let output = egui::TextEdit::multiline(&mut p.buffer)
                                .code_editor()
                                .font(FontId::monospace(font_size))
                                .desired_width(f32::INFINITY)
                                .desired_rows(40)
                                .lock_focus(true)
                                .margin(Margin::symmetric(14, 12))
                                .show(ui);
                            if output.response.changed() {
                                changed = true;
                            }
                            if let Some(range) = output.cursor_range {
                                cursor_char = Some(range.primary.index.0);
                            }
                        });
                }
            });

        if select_show_log {
            self.show_log = true;
        }
        if save_clicked {
            self.handle_action(TopAction::Save, ctx);
        }
        if let Some(idx) = cursor_char {
            if let Some(p) = self.project.as_ref() {
                let mut line = 1usize;
                let mut col = 1usize;
                for c in p.buffer.chars().take(idx) {
                    if c == '\n' {
                        line += 1;
                        col = 1;
                    } else {
                        col += 1;
                    }
                }
                self.cursor = (line, col);
            }
        }
        if changed {
            if let Some(p) = self.project.as_mut() {
                p.last_edit = Some(Instant::now());
            }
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
                egui::Window::new("New project")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        ui.set_width(440.0);
                        ui.label(RichText::new("Project name").small().color(MUTED));
                        let resp = ui.add(egui::TextEdit::singleline(name).hint_text("My thesis").desired_width(f32::INFINITY));
                        if *first {
                            resp.request_focus();
                            *first = false;
                        }
                        ui.add_space(8.0);
                        ui.label(RichText::new("Location").small().color(MUTED));
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(location).desired_width(330.0));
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
                        ui.label(RichText::new("Template").small().color(MUTED));
                        egui::ComboBox::from_id_salt("template_combo")
                            .selected_text(template.label())
                            .width(220.0)
                            .show_ui(ui, |ui| {
                                for t in Template::ALL {
                                    ui.selectable_value(template, t, t.label());
                                }
                            });
                        if let Some(err) = error {
                            ui.add_space(8.0);
                            ui.colored_label(ERR_RED, err);
                        }
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            let btn = egui::Button::new(RichText::new("Create project").strong().color(Color32::WHITE))
                                .fill(ACCENT)
                                .stroke(Stroke::NONE);
                            if ui.add(btn).clicked() {
                                create = true;
                            }
                            if ui.button("Cancel").clicked() {
                                keep = false;
                            }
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
                egui::Window::new("New file")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                    .show(ctx, |ui| {
                        ui.set_width(400.0);
                        ui.label(RichText::new("File name (relative to the project folder)").small().color(MUTED));
                        let resp = ui.add(
                            egui::TextEdit::singleline(name)
                                .hint_text("chapter1.tex")
                                .desired_width(f32::INFINITY),
                        );
                        if *first {
                            resp.request_focus();
                            *first = false;
                        }
                        if let Some(err) = error {
                            ui.add_space(8.0);
                            ui.colored_label(ERR_RED, err);
                        }
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            let btn = egui::Button::new(RichText::new("Create file").strong().color(Color32::WHITE))
                                .fill(ACCENT)
                                .stroke(Stroke::NONE);
                            if ui.add(btn).clicked() {
                                create = true;
                            }
                            if ui.button("Cancel").clicked() {
                                keep = false;
                            }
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
        let mut open = true;
        egui::Window::new("About rustyteX")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(430.0);
                ui.heading("rustyteX");
                ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                ui.add_space(6.0);
                ui.label("A native, offline LaTeX editor and compiler for Fedora Linux and Windows.");
                ui.label("Projects stay in plain folders on your computer; nothing is uploaded.");
                ui.add_space(10.0);
                ui.separator();
                ui.label(RichText::new("Engine").strong());
                if self.texbin.is_some() {
                    ui.label(RichText::new(&self.tex_version).monospace().small());
                    if let Some(bin) = &self.texbin {
                        ui.label(RichText::new(bin.display().to_string()).small().color(MUTED));
                    }
                } else {
                    ui.colored_label(ERR_RED, "No xelatex found. Install MiKTeX or TeX Live, or set TEXBIN.");
                }
                ui.add_space(10.0);
                ui.separator();
                ui.label(RichText::new("Shortcuts").strong());
                ui.label("Ctrl+Enter — Compile");
                ui.label("Ctrl+S — Save");
                ui.label("Ctrl+O — Open project folder");
                ui.add_space(10.0);
                ui.label(RichText::new("Source: github.com/mouradbenabdallah/rustyteX").small().color(MUTED));
                ui.label(RichText::new("MIT License · PDF preview by hayro · TeX by TinyTeX / TeX Live").small().color(MUTED));
            });
        if !open {
            self.show_about = false;
        }
    }

    fn show_toast(&mut self, ctx: &egui::Context) {
        let expired = self
            .toast
            .as_ref()
            .is_some_and(|(_, err, at)| at.elapsed() > Duration::from_secs(if *err { 6 } else { 3 }));
        if expired {
            self.toast = None;
            return;
        }
        let Some((msg, err, _)) = self.toast.as_ref() else {
            return;
        };
        let msg = msg.clone();
        let err = *err;
        ctx.request_repaint_after(Duration::from_millis(300));
        let fill = if err { Color32::from_rgb(120, 38, 38) } else { Color32::from_rgb(34, 92, 62) };
        let stroke = Stroke::new(1.0, if err { ERR_RED } else { OK_GREEN });
        egui::Area::new(Id::unique("toast"))
            .anchor(Align2::RIGHT_BOTTOM, [-18.0, -42.0])
            .order(Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(fill)
                    .stroke(stroke)
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(14, 9))
                    .show(ui, |ui| {
                        ui.label(RichText::new(msg).color(Color32::WHITE));
                    });
            });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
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

        self.top_bar(ui, &ctx);
        self.status_bar(ui, &ctx);
        self.log_panel(ui, &ctx);
        self.left_panel(ui, &ctx);
        self.pdf_panel(ui, &ctx);
        self.center_panel(ui, &ctx);
        self.dialogs(&ctx);
        self.about_window(&ctx);
        self.show_toast(&ctx);

        // Debounced PDF page rendering.
        if let Some(want) = self.render_want {
            let current = self.pdf.as_ref().and_then(|p| p.tex_key);
            let already_done = current == Some(want);
            let already_pending = self.render_pending == Some(want);
            if !already_done && !already_pending {
                if self.render_want_since.elapsed() >= RENDER_DEBOUNCE {
                    if self.render_rx.is_some() {
                        // A stale render is still running; give it a little more time.
                        if self.render_want_since.elapsed() >= RENDER_DEBOUNCE * 4 {
                            self.render_rx = None;
                            self.render_pending = None;
                            self.start_render(&ctx, want);
                        } else {
                            ctx.request_repaint_after(Duration::from_millis(40));
                        }
                    } else {
                        self.start_render(&ctx, want);
                    }
                } else {
                    ctx.request_repaint_after(Duration::from_millis(30));
                }
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_active();
        save_config(&self.cfg);
    }
}

fn apply_theme(ctx: &egui::Context, dark: bool) {
    ctx.set_theme(if dark { egui::ThemePreference::Dark } else { egui::ThemePreference::Light });
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    if dark {
        v.panel_fill = Color32::from_rgb(24, 26, 31);
        v.window_fill = Color32::from_rgb(31, 34, 41);
        v.extreme_bg_color = Color32::from_rgb(17, 19, 23);
        v.faint_bg_color = Color32::from_rgb(34, 37, 45);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(48, 52, 62));
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(214, 218, 226));
        v.widgets.inactive.bg_fill = Color32::from_rgb(48, 52, 63);
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(40, 44, 53);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(220, 223, 230));
        v.widgets.hovered.bg_fill = Color32::from_rgb(62, 67, 82);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(54, 59, 72);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT_HOVER);
        v.widgets.active.bg_fill = ACCENT;
        v.widgets.active.weak_bg_fill = ACCENT;
        v.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        v.selection.bg_fill = Color32::from_rgba_unmultiplied(236, 112, 52, 95);
        v.selection.stroke = Stroke::new(1.0, Color32::from_rgb(255, 220, 200));
        v.hyperlink_color = ACCENT;
        v.window_stroke = Stroke::new(1.0, Color32::from_rgb(55, 60, 72));
    } else {
        v.panel_fill = Color32::from_rgb(247, 247, 249);
        v.window_fill = Color32::WHITE;
        v.extreme_bg_color = Color32::WHITE;
        v.faint_bg_color = Color32::from_rgb(238, 239, 242);
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(233, 234, 238);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(224, 226, 231);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
        v.widgets.active.bg_fill = ACCENT;
        v.widgets.active.weak_bg_fill = ACCENT;
        // egui also uses this color for all bold text, so it must be readable on white.
        v.widgets.active.fg_stroke = Stroke::new(1.0, Color32::from_rgb(28, 30, 36));
        v.selection.bg_fill = Color32::from_rgba_unmultiplied(236, 112, 52, 70);
        v.hyperlink_color = ACCENT;
        v.window_stroke = Stroke::new(1.0, Color32::from_rgb(210, 212, 218));
    }
    ctx.set_visuals(v);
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
        println!("  TEXBIN   folder containing xelatex (default: TinyTeX, MiKTeX or TeX Live, found automatically)");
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
            .with_title("rustyteX — Offline LaTeX Editor")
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
        Box::new(|cc| Ok(Box::new(App::new(cc, open)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::unique_dir;

    #[test]
    fn bold_text_is_readable_in_both_themes() {
        for dark in [true, false] {
            let ctx = egui::Context::default();
            apply_theme(&ctx, dark);
            let v = ctx.global_style().visuals.clone();
            let contrast = v.strong_text_color().intensity() - v.panel_fill.intensity();
            assert!(contrast.abs() > 0.5, "dark={dark}, contrast {contrast}");
        }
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
