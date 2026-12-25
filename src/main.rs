// rustyteX — native offline LaTeX editor for Fedora Linux and Windows.

// Do not open a console window next to the app in Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod archive;
mod chapters;
mod collab;
mod commands;
mod compile;
mod editor;
mod format;
mod git;
mod help;
mod highlight;
mod images;
mod kept;
mod latex;
mod math;
mod pdf;
mod packages;
mod pictures;
mod preamble;
mod preview;
mod project;
mod report;
mod search;
mod share;
mod spell;
mod store;
mod symbols;
mod synctex;
mod sync;
mod table;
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

use compile::{compile_in, find_texbin, tex_version, CompileResult};
use commands::CommandPalette;
use latex::Heading;
use pdf::{Document, PageInfo, RenderKey};
use spell::{Language, Speller};
use synctex::SyncTex;
use tools::Tool;
use project::{
    create_project, ensure_welcome, is_text, is_tex,
    list_tree, load_config, recent_add, save_config, Config, Template, TreeItem,
};

const NO_TEX_HELP: &str = if cfg!(windows) {
    "Install rustyteX with its Windows installer, which includes TeX, or install MiKTeX or TeX Live."
} else {
    "Install it with: sudo dnf install texlive-xetex texlive-collection-latexrecommended"
};

const AUTOSAVE_DELAY: Duration = Duration::from_millis(400);
const RENDER_DEBOUNCE: Duration = Duration::from_millis(90);

#[derive(Clone, Copy, PartialEq)]
enum Zoom {
    Fit,
    Custom(f32),
}

/// What a compilation produced, what the user should know about it, and its PDF opened for the preview.
type Compiled = (CompileResult, Vec<help::Problem>, Option<Result<Document, String>>);

enum News {
    /// Pages to show until the complete document is ready, and how long they took if they are of
    /// the current text.
    Pages(Document, Option<SyncTex>, Option<Duration>),
    Done(Box<Compiled>),
}

/// While somebody writes without a break, the complete document is compiled at least so often.
const COMPLETE_EVERY: Duration = Duration::from_secs(60);

/// Page pictures that are not near the visible area are kept up to this many bytes.
const PICTURE_MEMORY: usize = 64 << 20;

struct PdfState {
    bytes: Arc<Vec<u8>>,
    pages: Vec<PageInfo>,
    /// See `Document`.
    looks: Vec<u64>,
    /// Missing in tests without a real PDF.
    painter: Option<pdf::Painter>,
    /// Page at the reading position, shown in the toolbar.
    page: usize,
    zoom: Zoom,
    last_scale: f32,
    /// Rendered pages, with the pixel width they were rendered for.
    textures: HashMap<usize, (u32, egui::TextureHandle)>,
    /// Pages with a texture, the ones seen last at the end.
    seen: Vec<usize>,
    errors: HashMap<usize, (u32, String)>,
    /// When the scale last changed.
    scaled: Instant,
    offset: egui::Vec2,
    /// Whether the scale is moving towards the chosen zoom.
    zooming: bool,
    /// The point of the view that stays still while zooming.
    anchor: Option<egui::Vec2>,
    /// Place to scroll to on the next frame: a height in the page column, in PDF points, and
    /// how far down the view to put it (0 is the top, 1 the bottom).
    jump: Option<(f32, f32)>,
    /// Scroll animation: start offset, end offset and start time.
    glide: Option<(f32, f32, Instant)>,
    /// When each page image appeared, to fade it in.
    shown: HashMap<usize, Instant>,
    /// Images from before the last compilation, shown while the new ones fade in.
    previous: HashMap<usize, egui::TextureHandle>,
    /// Small pictures of all pages, also shown until the sharp ones are ready.
    thumbs: HashMap<usize, egui::TextureHandle>,
    /// Thumbnails that are up to date.
    thumbs_done: HashSet<usize>,
    /// Page the thumbnails last scrolled to.
    thumb_page: Option<usize>,
    /// Area to highlight, and since when.
    flash: Option<(usize, synctex::Area, Instant)>,
}

impl PdfState {
    /// Shows a document. If it replaces an older version, the reader's place stays.
    fn new(mut document: Document, old: Option<&PdfState>, ctx: &egui::Context) -> Self {
        let mut state = Self::with_pages(Vec::new(), std::mem::take(&mut document.pages));
        state.bytes = document.bytes.clone();
        state.looks = std::mem::take(&mut document.looks);
        if let Some(old) = old {
            state.keep_view_of(old);
        }
        let missing = (0..state.pages.len()).filter(|page| !state.thumbs_done.contains(page)).collect();
        state.painter = Some(pdf::Painter::new(&document, ctx, missing, state.page));
        state
    }

    fn with_pages(bytes: Vec<u8>, pages: Vec<PageInfo>) -> Self {
        Self {
            bytes: Arc::new(bytes),
            pages,
            looks: Vec::new(),
            painter: None,
            page: 0,
            zoom: Zoom::Fit,
            last_scale: 1.0,
            textures: HashMap::new(),
            seen: Vec::new(),
            errors: HashMap::new(),
            scaled: Instant::now(),
            offset: egui::Vec2::ZERO,
            zooming: false,
            anchor: None,
            jump: None,
            glide: None,
            shown: HashMap::new(),
            previous: HashMap::new(),
            thumbs: HashMap::new(),
            thumbs_done: HashSet::new(),
            thumb_page: None,
            flash: None,
        }
    }

    /// Keeps the reader's place when a document is compiled again.
    fn keep_view_of(&mut self, old: &PdfState) {
        self.zoom = old.zoom;
        self.last_scale = old.last_scale;
        self.offset = old.offset;
        self.zooming = old.zooming;
        self.anchor = old.anchor;
        self.glide = old.glide;
        self.jump = old.jump;
        self.thumb_page = old.thumb_page;
        self.page = old.page.min(self.pages.len() - 1);
        let exists = |page: &usize| *page < self.pages.len();
        let same = |page: usize| self.looks.get(page).is_some_and(|look| old.looks.get(page) == Some(look));
        self.thumbs = old.thumbs.iter().filter(|(page, _)| exists(page)).map(|(page, image)| (*page, image.clone())).collect();
        self.thumbs_done = old.thumbs_done.iter().copied().filter(|page| same(*page)).collect();
        // Show the old images until the new ones are ready. Width 0 marks them as outdated.
        let width = |page: usize, width: u32| if same(page) { width } else { 0 };
        self.textures = old.textures.iter().filter(|(page, _)| exists(page)).map(|(page, (px, image))| (*page, (width(*page, *px), image.clone()))).collect();
        self.seen = old.seen.iter().copied().filter(exists).collect();
        self.shown = old.shown.clone();
        self.scaled = old.scaled;
    }

    fn is_current(&self, (page, px): RenderKey) -> bool {
        if px == pdf::THUMB_PX {
            return self.thumbs_done.contains(&page);
        }
        self.textures.get(&page).is_some_and(|(w, _)| *w == px)
            || self.errors.get(&page).is_some_and(|(w, _)| *w == px)
    }

    /// Whether to wait with drawing, because the size of the page still changes.
    fn is_resizing(&self, page: usize) -> bool {
        self.zooming || self.scaled.elapsed() < RENDER_DEBOUNCE && self.textures.get(&page).is_some_and(|(w, _)| *w != 0)
    }

    /// Asks for pictures, most important first.
    fn ask(&self, wanted: Vec<RenderKey>) {
        if let Some(painter) = &self.painter {
            painter.ask(wanted, self.page);
        }
    }

    /// Picks up the pictures that were drawn in the background.
    fn poll(&mut self, ctx: &egui::Context) {
        while let Some(((page, px), result)) = self.painter.as_ref().and_then(pdf::Painter::take) {
            let texture = result.map(|image| ctx.load_texture(format!("pdf-page-{page}-{px}"), image, egui::TextureOptions::LINEAR));
            match texture {
                Ok(texture) if px == pdf::THUMB_PX => {
                    self.thumbs.insert(page, texture);
                    self.thumbs_done.insert(page);
                }
                Ok(texture) => {
                    self.errors.remove(&page);
                    // The reader may have left the page meanwhile, so it is the first to go.
                    if !self.seen.contains(&page) {
                        self.seen.insert(0, page);
                    }
                    // Width 0 marks an image from before the last compilation: fade to the new one.
                    if let Some((0, old)) = self.textures.insert(page, (px, texture)) {
                        self.previous.insert(page, old);
                        self.shown.insert(page, Instant::now());
                    }
                }
                Err(_) if px == pdf::THUMB_PX => {
                    self.thumbs_done.insert(page);
                }
                Err(e) => {
                    self.errors.insert(page, (px, e));
                }
            }
        }
    }

    /// Forgets the pictures that were not seen for the longest time. The `near` ones stay.
    fn forget_pictures(&mut self, near: std::ops::RangeInclusive<usize>) {
        self.previous.retain(|page, _| near.contains(page));
        let textures = &self.textures;
        self.seen.retain(|page| !near.contains(page) && textures.contains_key(page));
        let mut free = PICTURE_MEMORY;
        let first = self.seen.iter().rposition(|page| {
            let size = textures[page].1.byte_size();
            free = free.saturating_sub(size);
            free == 0
        });
        for page in self.seen.drain(..first.map_or(0, |i| i + 1)) {
            self.textures.remove(&page);
            self.shown.remove(&page);
        }
        self.seen.extend(near.filter(|page| self.textures.contains_key(page)));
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
    /// The document that was compiled last.
    last: Option<String>,
    buffer: String,
    saved: String,
    last_edit: Option<Instant>,
    tabs: Vec<editor::Tab>,
    /// What the text files define, by project-relative name.
    index: latex::Files,
    outline: Vec<Heading>,
    /// The index does not include the latest changes to the open file.
    stale: bool,
}

impl ProjectState {
    fn dirty(&self) -> bool {
        self.active.is_some() && self.buffer != self.saved
    }
    fn refresh(&mut self) {
        self.items = list_tree(&self.root);
        self.index = self.texts(project::is_source).map(|(rel, text)| {
            let info = latex::scan(&text, rel.to_ascii_lowercase().ends_with(".bib"));
            (rel, info)
        }).collect();
        self.update_outline();
    }

    /// The names and contents of all text files with such a name, with unsaved changes.
    fn texts(&self, wanted: fn(&str) -> bool) -> impl Iterator<Item = (String, String)> {
        let active = self.active.clone().map(|rel| (rel, self.buffer.clone()));
        let names: Vec<String> = self.items.iter().filter(|i| !i.is_dir && wanted(&i.rel)).map(|i| i.rel.clone()).collect();
        let root = self.root.clone();
        names.into_iter().filter_map(move |rel| {
            if let Some((_, text)) = active.as_ref().filter(|(name, _)| *name == rel) {
                return Some((rel, text.clone()));
            }
            let path = root.join(&rel);
            let small = fs::metadata(&path).is_ok_and(|m| m.len() <= project::LARGEST_SOURCE);
            let text = small.then(|| read_text(&path).ok()).flatten()?;
            Some((rel, text))
        })
    }

    /// The document that the open file belongs to, relative to the project folder.
    fn document(&self) -> Option<String> {
        let sources = || self.items.iter().filter(|i| !i.is_dir && is_tex(&i.rel)).map(|i| &i.rel);
        // Without a complete document, there may be a file that will become one.
        let part = || sources().find(|name| *name == "main.tex").or(self.active.as_ref().filter(|a| is_tex(a))).or_else(|| sources().next()).cloned();
        latex::document_of(&self.index, self.active.as_deref(), self.last.as_deref()).or_else(part)
    }

    fn update_index(&mut self) {
        self.stale = false;
        if let Some(rel) = self.active.clone() {
            let info = latex::scan(&self.buffer, rel.to_ascii_lowercase().ends_with(".bib"));
            self.index.insert(rel, info);
        }
        self.update_outline();
    }

    fn update_outline(&mut self) {
        let document = self.document();
        self.outline = document.as_deref().map(|d| latex::outline(&self.index, d)).unwrap_or_default();
        // A file that the document does not include has its own outline.
        if let Some(active) = self.active.as_ref().filter(|a| is_tex(a) && Some(*a) != document.as_ref()) {
            let own = latex::outline(&self.index, active);
            if !own.is_empty() && !self.outline.iter().any(|h| h.file == *active) {
                self.outline = own;
            }
        }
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
    Table(tools::TableEditor),
    Git,
    Clone(sync::CloneForm),
    Share(share::ShareForm),
    /// Confirms replacing in all files.
    ReplaceAll,
    /// The text of a report, which the user can change.
    Report(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Hash)]
enum BottomTab {
    Problems,
    Log,
    Search,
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
    Report,
    Quit,
    Compile,
    Palette,
    Find,
    Replace,
    FindInProject,
    ShowInPdf,
    Present,
    Focus,
    ToggleFiles,
    ToggleOutline,
    TogglePdf,
    ToggleThumbs,
    ToggleLog,
    ToggleLive,
    ToggleVisual,
    SwitchTheme,
    FontSize(f32),
    Spelling(Language),
    OpenFile(String),
    GoTo(String, usize),
    CloseTab,
    Tool(tools::Tool),
    Git,
    Clone,
    Share,
}

/// Asks TeX for its version without making the window wait. Starting TeX once in the background
/// also loads it from the disk, so the first compilation is faster.
fn ask_tex_version(texbin: Option<PathBuf>) -> Arc<OnceLock<String>> {
    let version = Arc::new(OnceLock::new());
    if let (Some(texbin), false) = (texbin, cfg!(test)) {
        let version = version.clone();
        std::thread::spawn(move || version.set(tex_version(&texbin)));
    }
    version
}

/// Work in the background that the user waits for, and what happens after it.
struct Busy {
    text: String,
    since: Instant,
    done: Receiver<After>,
}

type After = Box<dyn FnOnce(&mut App, &egui::Context) + Send>;

struct App {
    cfg: Config,
    busy: Option<Busy>,
    project: Option<ProjectState>,
    dialog: Dialog,
    show_log: bool,
    log: String,
    errors: Vec<help::Problem>,
    compile_rx: Option<Receiver<News>>,
    /// The chapter is already shown, and only the rest is still being compiled.
    drafted: Option<Duration>,
    /// When the last complete document was ready.
    completed: Instant,
    compile_started: Option<Instant>,
    /// Ends the running compilation.
    compile_stop: compile::Stop,
    /// How long the last compilation took.
    compile_took: Duration,
    /// The text changed after the running compilation began.
    outdated: bool,
    /// The previous compilation was stopped, so this one must finish.
    stopped: bool,
    compile_msg: String,
    pdf: Option<PdfState>,
    texbin: Option<PathBuf>,
    /// Name and version of the engine, filled in by a background thread.
    tex_version: Arc<OnceLock<String>>,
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
    /// Place to show in the editor on the next frame.
    goto: Option<editor::Goto>,
    /// Changes whenever the text in the editor does.
    revision: u64,
    /// Cursor position and selection, in characters.
    caret: usize,
    selection: Option<std::ops::Range<usize>>,
    /// Line with the cursor, or the first one in view.
    reading_line: usize,
    /// Editor that should get the keyboard focus.
    focus_editor: Option<egui::Id>,
    tab_drag: Option<(String, f32)>,
    /// How far the tabs are scrolled, and the last one that this showed, with the width of the bar.
    tab_scroll: f32,
    tab_shown: Option<(String, f32)>,
    find: editor::Find,
    completion: Option<editor::Completion>,
    completion_since: Instant,
    /// Look for suggestions although nothing was typed.
    suggest_now: bool,
    speller: Speller,
    /// Misspelled words, in characters, and the revision they were computed for.
    misspelled: Vec<std::ops::Range<usize>>,
    spelled_for: Option<u64>,
    /// Language found in the document, and the revision it was found in.
    document_language: Language,
    language_for: Option<u64>,
    /// The word under an open context menu, with suggestions.
    spell_menu: Option<(std::ops::Range<usize>, String, Vec<String>)>,
    palette: Option<CommandPalette>,
    presentation: Option<preview::Presentation>,
    focus: bool,
    show_pdf: bool,
    show_outline: bool,
    /// The list of files should scroll to the open one.
    show_row: bool,
    show_thumbs: bool,
    tools: tools::Tools,
    git: sync::GitPanel,
    share: Option<share::Share>,
    packages: tools::Packages,
    /// The picture shown instead of the text, relative to the project.
    picture: Option<String>,
    pictures: visual::Images,
    small_pictures: visual::Images,
    /// Shared with the thread that compiles.
    build: Arc<std::sync::Mutex<compile::BuildFolder>>,
    /// Previews in the template gallery.
    template_images: HashMap<Template, egui::TextureHandle>,
    sync: Option<SyncTex>,
    /// The folder in the project that names in `sync` start from, and the one of the running compilation.
    sync_folder: String,
    compiling_in: String,
    /// Compile as soon as possible, without disturbing the user about errors.
    recompile: bool,
    quiet: bool,
    /// When the welcome page appeared, for its entrance animation.
    welcome_since: Instant,
    /// The user was told that the text cannot be saved, so closing again closes the window.
    warned: bool,
}

impl App {
    fn new(ctx: &egui::Context, cfg: Config, open: Option<PathBuf>) -> Self {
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
            compile_msg: "Ready".into(),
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
            build: Arc::new(std::sync::Mutex::new(if cfg!(test) { None } else { kept::start() }.map_or_else(compile::BuildFolder::new, compile::BuildFolder::lasting))),
            template_images: HashMap::new(),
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
    fn open_path(&mut self, path: &Path, ctx: &egui::Context) -> bool {
        if path.is_dir() {
            return self.open_project(path.to_path_buf(), ctx, true);
        }
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return false;
        };
        let name = name.to_string_lossy().into_owned();
        if let Err(e) = path.metadata() {
            self.toast(format!("Could not open {name}: {}.", store::reason(&e)), true);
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
                        self.toast(format!("Another program also changed {rel}. Its version is in {}", kept.display()), true);
                    }
                }
                Err(e) => {
                    // Try again after a while. Looking whether the file is free takes a moment.
                    p.last_edit = Some(Instant::now() + Duration::from_secs(4));
                    let copy = store::rescue(&p.root, &rel, &std::process::id().to_string(), p.buffer.as_bytes());
                    let copy = copy.map_or(String::new(), |c| format!(" Your text is kept in {}", c.display()));
                    let msg = format!("Could not save {rel}: {}.{copy}", store::reason(&e));
                    self.toast(msg, true);
                    return false;
                }
            }
        }
        true
    }

    fn open_project(&mut self, dir: PathBuf, ctx: &egui::Context, auto_compile: bool) -> bool {
        if let Err(e) = fs::read_dir(&dir) {
            self.toast(format!("Could not open the folder {}: {}.", project::short_path(&dir), store::reason(&e)), true);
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
                    self.toast(format!("“{part}” belongs to a document in “{}”, so that folder was opened", p.name()), false);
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
                    self.toast(format!("Could not open {rel}: {}.", store::reason(&e)), true);
                }
            }
        }
        // In a long list, the folders are closed at first.
        if p.items.len() > view::LONG_LIST {
            let shown = p.active.clone().unwrap_or_default();
            p.collapsed = p.items.iter().filter(|i| i.is_dir && !shown.starts_with(&format!("{}/", i.rel))).map(|i| i.rel.clone()).collect();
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
    fn reset_document(&mut self) {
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
        match if existing.is_dir() { Ok(existing) } else { ensure_welcome(&ws) } {
            Ok(dir) => drop(self.open_project(dir, ctx, true)),
            Err(e) => self.toast(e, true),
        }
    }

    /// Does something in the background, and then `after` with the result. The user sees `text` if
    /// it takes a while.
    fn work<T: Send + 'static>(
        &mut self, ctx: &egui::Context, text: String, work: impl FnOnce() -> T + Send + 'static, after: impl FnOnce(&mut App, &egui::Context, T) + Send + 'static,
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

    fn update_busy(&mut self, ctx: &egui::Context) {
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
                self.toast("That did not work. Try again.", true);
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

    fn import(&mut self, zip: &Path, ctx: &egui::Context) {
        let text = format!("Importing {}…", zip.file_name().unwrap_or_default().to_string_lossy());
        let zip = zip.to_owned();
        let workspace = if cfg!(test) { zip.with_extension("imported") } else { project::default_workspace() };
        self.work(ctx, text, move || archive::import(&zip, &workspace), |app, ctx, result| match result {
            Ok((dir, renamed)) => {
                if app.open_project(dir, ctx, true) {
                    let note = match renamed {
                        0 => "Project imported from ZIP".to_owned(),
                        1 => "Project imported. One file has a new name, because Windows does not allow the old one".into(),
                        n => format!("Project imported. {n} files have new names, because Windows does not allow the old ones"),
                    };
                    app.toast(note, false);
                }
            }
            Err(e) => app.toast(e, true),
        });
    }

    fn export_zip(&mut self, root: PathBuf, zip: PathBuf, ctx: &egui::Context) {
        // Otherwise the ZIP file would have an older text. The message says why it cannot be saved.
        if !self.save_active() {
            return;
        }
        let text = format!("Exporting {}…", zip.file_name().unwrap_or_default().to_string_lossy());
        let to = zip.clone();
        self.work(ctx, text, move || archive::export(&root, &to), move |app, _, result| match result {
            Ok(left_out) if left_out.is_empty() => app.toast(format!("Project exported to {}", zip.display()), false),
            Ok(left_out) => app.toast(format!("Exported, but without {}", left_out.join("; ")), true),
            Err(e) => app.toast(e, true),
        });
    }

    /// Shows `rel` in the editor. Returns whether it is now the active file.
    fn select_file(&mut self, rel: &str) -> bool {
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
                self.toast(format!("Could not open {rel}: {}.", store::reason(&e)), true);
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

    fn start_compile(&mut self, ctx: &egui::Context) {
        self.write_shared();
        if !self.save_active() {
            return;
        }
        // The user asked for it now, so show the result of the running compilation if it is one
        // of the current text.
        if self.compile_rx.is_some() && !self.outdated && !self.recompile {
            self.quiet = false;
            return;
        }
        self.compile(ctx, false);
    }

    /// Whether to give up the running compilation, because the text changed since it began. Only
    /// one that has just begun, and never two in a row, so there is a new PDF from time to time
    /// even if the user never stops typing.
    fn should_stop(&self) -> bool {
        if self.drafted.is_some() {
            return self.completed.elapsed() < COMPLETE_EVERY;
        }
        let elapsed = self.compile_started.map_or(Duration::ZERO, |t| t.elapsed());
        self.quiet && !self.stopped && elapsed < self.compile_took / 2
    }

    /// Compiles the saved files, in place of a compilation that is still running.
    fn compile(&mut self, ctx: &egui::Context, quiet: bool) {
        self.quiet = quiet;
        self.recompile = false;
        self.write_shared();
        if !self.save_active() {
            return;
        }
        let Some(project) = self.project.as_mut() else {
            return;
        };
        if project.stale {
            project.update_index();
        }
        let mut document = project.document();
        // Another program may have removed or added files.
        if !document.as_ref().is_some_and(|d| project.root.join(d).is_file()) {
            project.refresh();
            document = project.document();
        }
        let part = |name: &String| latex::documents(&project.index).is_empty() && project.index.contains_key(name);
        let problem = match &document {
            None => Some("No .tex file found in this project. Create main.tex first.".into()),
            Some(name) if part(name) => {
                let text = if project.active.as_ref() == Some(name) { project.buffer.clone() } else { read_text(&project.root.join(name)).unwrap_or_default() };
                Some(help::only_a_part(name, &text))
            }
            Some(_) => None,
        };
        project.last.clone_from(&document);
        let (Some(document), None) = (document, &problem) else {
            self.log = problem.as_ref().map_or(String::new(), |p| format!("{}\n{}", p.title, p.advice));
            self.errors = problem.into_iter().collect();
            self.show_log = true;
            self.bottom_tab = BottomTab::Problems;
            self.compile_msg = "Nothing to compile".into();
            return;
        };
        // TeX works in the folder of the document, because the names in it start there.
        let root_file = project.root.join(&document);
        let folder_name = latex::folder_of(&document).to_owned();
        let project_root = project.root.join(&folder_name);
        // TeX may have been installed since the app started.
        if self.texbin.is_none() {
            self.texbin = find_texbin();
            self.tex_version = ask_tex_version(self.texbin.clone());
        }
        let Some(texbin) = self.texbin.clone() else {
            let msg = format!("No TeX engine found. {NO_TEX_HELP}");
            self.errors = vec![msg.clone().into()];
            self.log = msg;
            self.show_log = true;
            self.bottom_tab = BottomTab::Problems;
            self.compile_msg = "No TeX engine".into();
            return;
        };

        // Keep the old problems while compiling in the background, so nothing flickers.
        if !self.quiet {
            self.errors.clear();
            self.compile_msg = "Compiling…".into();
        }
        self.stopped = self.compile_rx.is_some() && self.drafted.is_none();
        self.drafted = None;
        self.outdated = false;
        self.compile_stop.request();
        self.compile_stop = Default::default();
        let stop = self.compile_stop.clone();
        self.compiling_in.clone_from(&folder_name);
        let folder = self.build.clone();
        let shared = self.share.is_some();
        // While writing, the last good PDF is better than one with a mistake.
        let partial = !self.quiet || self.pdf.is_none();
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let began = Instant::now();
            let mut folder = folder.lock().unwrap_or_else(|e| e.into_inner());
            if stop.requested() {
                return;
            }
            folder.shared = shared;
            folder.partial = partial;
            let (news, ctx3) = (tx.clone(), ctx2.clone());
            let show = move |document, sync, took| {
                let _ = news.send(News::Pages(document, sync, took));
                ctx3.request_repaint();
            };
            if let Some((document, sync)) = folder.open(&project_root, &root_file) {
                show(document, Some(sync), None);
            }
            let files = chapters::files(&project_root);
            // The chapter that changed appears first. All pages are made at the same time.
            let chapter = show.clone();
            folder.begin_draft(&project_root, &root_file, &files, &texbin, &stop, move |document, sync| {
                chapter(document, Some(sync), Some(began.elapsed()));
            });
            folder.early = Some(Box::new(move |pdf, sync| {
                if let Ok(document) = Document::open(pdf) {
                    show(document, sync, None);
                }
            }));
            let mut result = compile_in(&mut folder, &project_root, &root_file, &texbin, &stop);
            let ok = result.ok;
            let main = root_file.strip_prefix(&project_root).unwrap_or(&root_file).to_string_lossy().replace('\\', "/");
            let found = help::problems(&result.log, &project_root, &main).into_iter().map(|p| p.placed_in(&folder_name)).collect();
            let document = result.pdf.take().map(Document::open);
            if let (true, Some(Ok(document))) = (ok, &document) {
                folder.remember(document.clone(), result.sync.as_ref(), files, result.elapsed_ms);
            }
            // What people wait for, from the start.
            result.elapsed_ms = began.elapsed().as_millis();
            let _ = tx.send(News::Done(Box::new((result, found, document))));
            ctx2.request_repaint();
            if ok {
                folder.prepare(&project_root, &root_file, &texbin, &stop);
            }
        });
        self.compile_rx = Some(rx);
        self.compile_started = Some(Instant::now());
    }

    fn poll_compile(&mut self, ctx: &egui::Context) {
        let (res, found, document) = match self.compile_rx.as_ref().map(Receiver::try_recv) {
            Some(Ok(News::Done(result))) => *result,
            Some(Ok(News::Pages(document, sync, took))) => {
                self.show_pdf(document, sync, ctx);
                self.drafted = took;
                if let Some(took) = took {
                    self.compile_msg = format!("Compiled in {:.1} s", took.as_secs_f32());
                }
                ctx.request_repaint();
                return;
            }
            // The thread failed. Without an answer, the button would stay disabled for good.
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                let log = "rustyteX could not finish the compilation. Try again.".to_owned();
                (CompileResult { ok: false, status: -1, passes: 0, log: log.clone(), pdf: None, sync: None, elapsed_ms: 0 }, vec![log.into()], None)
            }
            _ => return,
        };
        self.compile_rx = None;
        let drafted = self.drafted.take();
        self.compile_took = self.compile_started.take().map_or(Duration::ZERO, |t| t.elapsed());
        self.log = res.log.clone();
        self.packages.look(&self.log);
        if res.ok {
            let had_errors = self.errors.iter().any(|p| !p.warning);
            self.errors = found;
            if self.errors.iter().any(|p| !p.warning) {
                // The pages are there, but something is missing on them, such as a damaged picture.
                if !self.quiet {
                    self.show_log = true;
                    self.bottom_tab = BottomTab::Problems;
                }
            } else if had_errors && self.bottom_tab == BottomTab::Problems && self.packages.missing.is_none() {
                self.show_log = false;
            }
            let seconds = res.elapsed_ms as f32 / 1000.0;
            // Says which one, if there are several documents.
            let several = self.project.as_ref().filter(|p| latex::documents(&p.index).len() > 1).and_then(|p| p.last.as_ref());
            let name = several.map_or(String::new(), |name| format!(" {name}"));
            self.compile_msg = match drafted {
                Some(chapter) => format!("Compiled{name} in {:.1} s (all pages: {seconds:.1} s)", chapter.as_secs_f32()),
                None => format!("Compiled{name} in {seconds:.1} s"),
            };
            self.completed = Instant::now();
            let shown = document.unwrap_or(Err("LaTeX finished, but there is no PDF.".to_owned())).map(|pdf| self.show_pdf(pdf, res.sync, ctx));
            if let Err(e) = shown {
                self.errors = vec![help::Problem { advice: format!("{e} Recompile to make a new one."), ..help::Problem::from("rustyteX cannot show the PDF") }];
                self.show_log = true;
                self.bottom_tab = BottomTab::Problems;
                self.compile_msg = "PDF preview failed".into();
            }
        } else {
            let mut errs = found;
            if errs.iter().all(|p| p.warning) {
                self.log.push_str(&format!("\nLaTeX ended with exit status {}.\n", res.status));
                let advice = "Undo your last change, or look at the end of the log.".to_owned();
                errs.push(help::Problem { advice, ..help::Problem::from("LaTeX stopped without saying why") });
            }
            self.errors = errs;
            if !self.quiet || self.packages.missing.is_some() {
                self.show_log = true;
                self.bottom_tab = BottomTab::Problems;
            }
            self.compile_msg = "Compilation failed".into();
            // The pages that worked. If they cannot be shown, the mistakes still are.
            if let Some(Ok(document)) = document {
                self.show_pdf(document, res.sync, ctx);
            }
        }
    }

    fn show_pdf(&mut self, document: Document, sync: Option<SyncTex>, ctx: &egui::Context) {
        self.pdf = Some(PdfState::new(document, self.pdf.as_ref(), ctx));
        self.sync = sync;
        self.sync_folder.clone_from(&self.compiling_in);
    }

    fn handle_action(&mut self, action: TopAction, ctx: &egui::Context) {
        match action {
            TopAction::NewProject => {
                let ws = project::default_workspace();
                self.dialog = Dialog::NewProject {
                    name: String::new(),
                    location: ws.display().to_string(),
                    template: Template::Article,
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
                    self.export_zip(root, path, ctx);
                }
            }
            TopAction::Save => {
                if self.project.is_some() && self.save_active() {
                    self.toast("File saved", false);
                }
            }
            TopAction::ExportPdf => self.export_pdf(),
            TopAction::About => self.show_about = true,
            TopAction::Report => self.open_report(),
            TopAction::Compile => {
                self.start_compile(ctx);
            }
            TopAction::Palette => self.palette = Some(CommandPalette::new()),
            TopAction::Find => self.open_find(false, false),
            TopAction::Replace => self.open_find(true, false),
            TopAction::FindInProject => self.open_find(self.find.replacing, true),
            TopAction::ShowInPdf => self.show_in_pdf(true),
            TopAction::Present => self.start_presentation(ctx),
            TopAction::Focus => {
                self.focus = !self.focus;
                if self.focus {
                    self.toast("Press F11 or Esc to leave focus mode", false);
                }
            }
            TopAction::ToggleFiles => self.show_files = !self.show_files,
            TopAction::ToggleOutline => self.show_outline = !self.show_outline,
            TopAction::TogglePdf => self.show_pdf = !self.show_pdf,
            TopAction::ToggleThumbs => self.show_thumbs = !self.show_thumbs,
            TopAction::ToggleLog => self.toggle_log(),
            TopAction::ToggleLive => {
                self.cfg.live_preview = !self.cfg.live_preview;
                save_config(&self.cfg);
            }
            TopAction::ToggleVisual => {
                self.cfg.visual = !self.cfg.visual;
                save_config(&self.cfg);
            }
            TopAction::SwitchTheme => self.switch_theme(),
            TopAction::FontSize(delta) => self.change_font_size(delta),
            TopAction::Spelling(language) => {
                self.cfg.spelling = language;
                save_config(&self.cfg);
            }
            TopAction::OpenFile(rel) => {
                self.select_file(&rel);
            }
            TopAction::GoTo(rel, line) => {
                if self.select_file(&rel) {
                    self.goto = Some(editor::Goto::Line(line));
                }
            }
            TopAction::CloseTab => match self.project.as_ref().and_then(|p| p.active.clone()) {
                Some(rel) => self.close_tab(&rel),
                None => self.close_project(),
            },
            TopAction::Tool(tool) => self.run_tool(tool, ctx),
            TopAction::Share => self.dialog = Dialog::Share(share::ShareForm::new(&self.cfg)),
            TopAction::Git => self.open_git(ctx),
            TopAction::Clone => self.dialog = Dialog::Clone(sync::CloneForm::new()),
            TopAction::Quit => {
                save_config(&self.cfg);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn export_pdf(&mut self) {
        if self.drafted.is_some() {
            self.toast("The rest of the document is still being compiled. Try again in a moment.", true);
            return;
        }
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
            match store::write(&path, pdf.bytes.as_slice()) {
                Ok(()) => self.toast(format!("PDF saved to {}", path.display()), false),
                Err(e) => self.toast(format!("Could not save {}: {}.", path.file_name().unwrap_or_default().to_string_lossy(), store::reason(&e)), true),
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if !matches!(self.dialog, Dialog::None) {
            return;
        }
        if self.palette.is_some() || self.presentation.is_some() {
            return;
        }
        use egui::{Key, Modifiers};
        let pressed = |modifiers, key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        let (ctrl, shift, none) = (Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT, Modifiers::NONE);
        if pressed(shift, Key::P) {
            self.handle_action(TopAction::Palette, ctx);
        }
        if pressed(ctrl, Key::O) {
            self.handle_action(TopAction::OpenFolder, ctx);
        }
        if pressed(ctrl, Key::N) {
            self.handle_action(TopAction::NewFile, ctx);
        }
        // The rest needs an open project.
        if self.project.is_none() {
            return;
        }
        // Keys with Shift come first, because Ctrl+F would also accept Ctrl+Shift+F.
        for (modifiers, key, action) in [
            (shift, Key::F, TopAction::FindInProject),
            (ctrl, Key::F, TopAction::Find),
            (ctrl, Key::H, TopAction::Replace),
            (ctrl, Key::J, TopAction::ShowInPdf),
            (ctrl, Key::S, TopAction::Save),
            (ctrl, Key::W, TopAction::CloseTab),
            (shift, Key::E, TopAction::ToggleFiles),
            (ctrl, Key::E, TopAction::ExportPdf),
            (ctrl, Key::B, TopAction::Tool(Tool::Style("textbf"))),
            (ctrl, Key::I, TopAction::Tool(Tool::Style("emph"))),
            (shift, Key::M, TopAction::Tool(Tool::Formula { display: true })),
            (ctrl, Key::M, TopAction::Tool(Tool::Formula { display: false })),
            (ctrl, Key::L, TopAction::ToggleLog),
            (ctrl, Key::Enter, TopAction::Compile),
            (none, Key::F5, TopAction::Present),
            (none, Key::F11, TopAction::Focus),
        ] {
            if pressed(modifiers, key) {
                self.handle_action(action, ctx);
            }
        }
        if let Some(name) = self.project.as_ref().and_then(|p| p.active.clone()).filter(|_| self.share.is_some()) {
            if ctx.memory(|m| m.has_focus(editor::editor_id(&name))) {
                if pressed(shift, Key::Z) || pressed(ctrl, Key::Y) {
                    self.undo_shared(ctx, true);
                }
                if pressed(ctrl, Key::Z) {
                    self.undo_shared(ctx, false);
                }
            }
        }
        if pressed(shift, Key::Tab) {
            self.next_tab(-1);
        }
        if pressed(ctrl, Key::Tab) {
            self.next_tab(1);
        }
        if self.focus && !self.find.open && self.completion.is_none() && pressed(none, Key::Escape) {
            self.focus = false;
        }
        // Pick up files added or removed by other programs.
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)))) {
            self.reload_from_disk();
            self.git.refresh = true;
        }
    }

    /// Loads the dictionary for the language of the document.
    fn update_spelling(&mut self, ctx: &egui::Context) {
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

    fn autosave(&mut self, ctx: &egui::Context) {
        let due = self
            .project
            .as_ref()
            .is_some_and(|p| p.dirty() && p.last_edit.is_some_and(|t| t.elapsed() >= AUTOSAVE_DELAY));
        if due {
            if self.save_active() && self.cfg.live_preview {
                self.recompile = true;
            }
        } else if self.project.as_ref().is_some_and(ProjectState::dirty) {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let mut dlg = std::mem::replace(&mut self.dialog, Dialog::None);
        match &mut dlg {
            Dialog::None => {}
            Dialog::Table(editor) => {
                if self.table_dialog(ctx, editor) {
                    self.dialog = dlg;
                }
            }
            Dialog::Git => {
                if self.git_dialog(ctx) {
                    self.dialog = Dialog::Git;
                }
            }
            Dialog::Share(form) => {
                if self.share_dialog(ctx, form) {
                    self.dialog = dlg;
                }
            }
            Dialog::Clone(form) => {
                if self.clone_dialog(ctx, form) {
                    self.dialog = dlg;
                }
            }
            Dialog::Report(text) => {
                if self.report_dialog(ctx, text) {
                    self.dialog = Dialog::Report(std::mem::take(text));
                }
            }
            Dialog::ReplaceAll => {
                let files = self.find.hits.iter().map(|h| &h.file).collect::<HashSet<_>>().len();
                let mut replace = false;
                let mut keep = true;
                let response = theme::dialog(ctx, "Replace").show(ctx, |ui| {
                    theme::dialog_title(ui, "Replace in all files?", 400.0);
                    let (query, with) = (&self.find.query, &self.find.with);
                    ui.label(format!("\"{query}\" becomes \"{with}\" in {files} files. This cannot be undone."));
                    ui.add_space(14.0);
                    theme::dialog_buttons(ui, |ui| {
                        replace = theme::primary_button(ui, true, "Replace all").clicked();
                        keep = !ui.button("Cancel").clicked();
                    });
                });
                if replace {
                    self.replace_in_project();
                } else if keep && !response.should_close() {
                    self.dialog = Dialog::ReplaceAll;
                }
            }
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
                        let screen = ctx.content_rect().size();
                        theme::dialog_title(ui, "New project", (screen.x - 80.0).min(700.0));
                        view::template_gallery(ui, &mut self.template_images, template, (screen.y - 380.0).clamp(150.0, 380.0));
                        ui.add_space(10.0);
                        let label = ui.label(RichText::new("Project name").weak()).id;
                        let resp = ui.add(egui::TextEdit::singleline(name).hint_text("My thesis").desired_width(f32::INFINITY)).labelled_by(label);
                        if *first {
                            resp.request_focus();
                            *first = false;
                        }
                        ui.add_space(8.0);
                        let label = ui.label(RichText::new("Location").weak()).id;
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(location).desired_width(ui.available_width() - 90.0)).labelled_by(label);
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
                    } else if let Some(problem) = rel.split('/').find_map(project::wrong_name) {
                        *error = Some(problem);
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
                                Err(e) => *error = Some(format!("Could not create the file: {}.", store::reason(&e))),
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
                    ui.label(self.tex_version.get().map_or("Looking for the version…", String::as_str));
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

impl App {
    fn rescue_after_failure(&mut self) {
        self.write_shared();
        let saved = self.save_active();
        let place = self.toast.take().filter(|_| !saved).map_or("Your text is saved.".into(), |(message, ..)| message);
        if !cfg!(test) {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("rustyteX")
                .set_description(format!("rustyteX has to close because of a mistake in the program. {place}"))
                .show();
        }
    }

    /// Keeps the window open once if the text cannot be saved.
    fn check_closing(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.warned && !self.save_active() {
            self.warned = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if let Some((message, ..)) = &mut self.toast {
                message.push_str(". Close the window again to leave anyway.");
            }
        }
    }

    fn update(&mut self, ui: &mut egui::Ui) {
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
            format!("rustyteX cannot open its window. Update the driver of your graphics card, restart the computer, then try again.\n\n({short})")
        }
        None => "rustyteX cannot start because of a mistake in the program. Install the newest version.".into(),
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
    let open = std::env::args_os().nth(1).and_then(|a| std::path::absolute(a).ok());
    // Opening a file starts the app in the file's folder, where Windows would also look for programs
    // and libraries.
    #[cfg(windows)]
    if let Some(folder) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
        let _ = std::env::set_current_dir(folder);
    }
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
    let started = std::sync::atomic::AtomicBool::new(false);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let start = |cc: &eframe::CreationContext| -> Result<Box<dyn eframe::App>, _> {
            let app = App::new(&cc.egui_ctx, load_config(), open);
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

    /// Waits until the background threads have drawn everything.
    fn finish(pdf: &mut PdfState, ctx: &egui::Context, done: impl Fn(&PdfState) -> bool) {
        let start = Instant::now();
        while !done(pdf) && start.elapsed() < Duration::from_secs(20) {
            pdf.poll(ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(done(pdf), "timed out");
    }

    #[test]
    fn compiling_again_draws_only_changed_pages() {
        let ctx = egui::Context::default();
        let open = |texts: &[&str]| Document::open(pdf::tests::sample(texts, "ABCDEF")).unwrap();
        let mut old = PdfState::new(open(&["one", "two", "three"]), None, &ctx);
        old.ask((0..3).map(|page| (page, 320)).collect());
        finish(&mut old, &ctx, |p| p.textures.len() == 3 && p.thumbs_done.len() == 3);
        let mut new = PdfState::new(open(&["one", "2"]), Some(&old), &ctx);
        assert!(new.is_current((0, 320)) && new.is_current((0, pdf::THUMB_PX)));
        assert!(!new.is_current((1, 320)) && !new.is_current((1, pdf::THUMB_PX)));
        assert!(new.textures.len() == 2 && new.thumbs.len() == 2, "old pictures stay until the new ones are ready");
        new.ask(vec![(1, 320)]);
        finish(&mut new, &ctx, |p| p.is_current((1, 320)) && p.thumbs_done.len() == 2);
        assert!(new.previous.contains_key(&1), "the change should fade in");
    }

    #[test]
    fn pictures_of_distant_pages_are_forgotten_when_there_are_many() {
        let ctx = egui::Context::default();
        let texts: Vec<String> = (0..12).map(|i| i.to_string()).collect();
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let mut pdf = PdfState::new(Document::open(pdf::tests::sample(&texts, "ABCDEF")).unwrap(), None, &ctx);
        // They arrive although no page was looked at.
        pdf.ask((0..12).map(|page| (page, 1200)).collect());
        finish(&mut pdf, &ctx, |p| p.textures.len() == 12);
        // About 13 MB each.
        for page in 0..12 {
            let size = [1600, 2000];
            pdf.textures.insert(page, (1200, ctx.load_texture("page", egui::ColorImage::filled(size, egui::Color32::WHITE), Default::default())));
        }
        pdf.forget_pictures(5..=6);
        let bytes: usize = pdf.textures.values().map(|(_, t)| t.byte_size()).sum();
        assert!(pdf.textures.contains_key(&5) && pdf.textures.contains_key(&6));
        assert!(bytes <= PICTURE_MEMORY + 2 * 1600 * 2000 * 4, "{bytes}");
        assert!(pdf.textures.len() > 4, "some are kept for going back");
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
