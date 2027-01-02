// Project files and folders on the disk, and the settings.

use crate::latex::{self, FileInfo};
use crate::spell::Language;
use crate::templates;
#[cfg(test)]
use crate::templates::Template;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

pub fn latex_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\textbackslash{}"),
            '&' | '%' | '$' | '#' | '_' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            '~' => out.push_str("\\textasciitilde{}"),
            '^' => out.push_str("\\textasciicircum{}"),
            _ => out.push(c),
        }
    }
    out
}

// ---------- Configuration ----------

pub const DEFAULT_FILES_RATIO: f32 = 0.138;
pub const DEFAULT_PDF_RATIO: f32 = 0.44;

#[derive(Clone)]
pub struct Config {
    pub last_project: Option<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub dark: bool,
    pub font_size: f32,
    pub check_updates: bool,
    /// Compile by itself shortly after typing.
    pub live_preview: bool,
    /// Show the visual editor instead of the source code.
    pub visual: bool,
    /// Shown to others in shared projects.
    pub name: String,
    /// Address of a relay for sharing over the internet.
    pub relay: String,
    pub spelling: Language,
    /// Of the app. Empty for the one of the computer.
    pub language: String,
    /// Remembered default parent folder for new, cloned, imported, and shared projects.
    pub workspace: Option<PathBuf>,
    /// Recently used parent folders for quick selection in placement dialogs.
    pub recent_workspaces: Vec<PathBuf>,
    /// Last unmaximized inner window size in logical points, or `None` before the first monitor fit.
    pub window_size: Option<(f32, f32)>,
    /// Whether the window was maximized when last used.
    pub maximized: bool,
    /// Share of the window width given to the left files panel.
    pub files_ratio: f32,
    /// Share of the remaining workspace width given to the PDF preview.
    pub pdf_ratio: f32,
    /// How many pages the report of a project should have.
    pub goals: Vec<(PathBuf, usize)>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            last_project: None,
            recent: Vec::new(),
            dark: system_dark_mode(),
            font_size: 14.0,
            check_updates: true,
            live_preview: true,
            visual: false,
            name: String::new(),
            relay: String::new(),
            spelling: Language::Auto,
            language: String::new(),
            workspace: None,
            recent_workspaces: Vec::new(),
            window_size: None,
            maximized: false,
            files_ratio: DEFAULT_FILES_RATIO,
            pdf_ratio: DEFAULT_PDF_RATIO,
            goals: Vec::new(),
        }
    }
}

fn system_dark_mode() -> bool {
    if cfg!(target_os = "macos") {
        crate::compile::quiet_command(Path::new("defaults"))
            .args(["read", "-g", "AppleInterfaceStyle"])
            .output()
            .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim().eq_ignore_ascii_case("Dark"))
    } else {
        true
    }
}

/// Line in the settings file that turns the update check off.
const NO_UPDATES: &str = "no-update-check";
const NO_LIVE_PREVIEW: &str = "no-live-preview";
const VISUAL: &str = "visual-editor";
const NAME: &str = "name=";
const RELAY: &str = "relay=";
const SPELLING: &str = "spelling=";
const LANGUAGE: &str = "language=";
const WORKSPACE: &str = "workspace=";
const RECENT_WORKSPACES: &str = "recent-workspaces=";
const WINDOW_SIZE: &str = "window=";
const WINDOW_MAXIMIZED: &str = "window-maximized";
const FILES_RATIO: &str = "files-ratio=";
const PDF_RATIO: &str = "pdf-ratio=";
const GOAL: &str = "goal=";

fn parse_window_size(value: &str) -> Option<(f32, f32)> {
    let (w, h) = value.trim().split_once('x')?;
    let (w, h) = (w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?);
    (w.is_finite() && h.is_finite() && w >= 600.0 && h >= 400.0).then(|| (w.clamp(960.0, 16000.0), h.clamp(560.0, 16000.0)))
}

pub fn config_path() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("rustyteX").join("config.txt"))
    } else if cfg!(target_os = "macos") {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        let xdg = home.join(".config/rustytex/config.txt");
        if xdg.is_file() {
            Some(xdg)
        } else {
            Some(home.join("Library/Application Support/rustyteX/config.txt"))
        }
    } else {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("rustytex").join("config.txt"))
    }
}

pub fn parse_config(text: &str) -> Config {
    let mut cfg = Config::default();
    let mut lines = text.lines();
    if let Some(v) = lines.next() {
        cfg.dark = v.trim() != "0";
    }
    if let Some(v) = lines.next() {
        if let Some(size) = v.trim().parse::<f32>().ok().filter(|s| s.is_finite()) {
            cfg.font_size = size.clamp(10.0, 28.0);
        }
    }
    cfg.check_updates = !text.lines().any(|l| l.trim() == NO_UPDATES);
    cfg.live_preview = !text.lines().any(|l| l.trim() == NO_LIVE_PREVIEW);
    cfg.visual = text.lines().any(|l| l.trim() == VISUAL);
    cfg.maximized = text.lines().any(|l| l.trim() == WINDOW_MAXIMIZED);
    let setting = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)).unwrap_or("").trim().to_owned();
    cfg.name = setting(NAME);
    cfg.relay = setting(RELAY);
    cfg.language = setting(LANGUAGE);
    let workspace = setting(WORKSPACE);
    cfg.workspace = (!workspace.is_empty()).then(|| PathBuf::from(workspace));
    cfg.recent_workspaces = setting(RECENT_WORKSPACES).split('|').map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).collect();
    cfg.window_size = text.lines().find_map(|l| parse_window_size(l.trim().strip_prefix(WINDOW_SIZE)?));
    if let Some(r) = text.lines().find_map(|l| l.trim().strip_prefix(FILES_RATIO)?.parse::<f32>().ok()).filter(|r| r.is_finite()) {
        cfg.files_ratio = r.clamp(0.08, 0.38);
    }
    if let Some(r) = text.lines().find_map(|l| l.trim().strip_prefix(PDF_RATIO)?.parse::<f32>().ok()).filter(|r| r.is_finite()) {
        cfg.pdf_ratio = r.clamp(0.20, 0.78);
    }
    cfg.goals = text
        .lines()
        .filter_map(|l| l.strip_prefix(GOAL)?.split_once('|'))
        .filter_map(|(pages, path)| Some((PathBuf::from(path), pages.parse().ok()?)))
        .collect();
    let language = text.lines().find_map(|l| Language::from_code(l.trim().strip_prefix(SPELLING)?));
    cfg.spelling = language.unwrap_or(cfg.spelling);
    let mut projs: Vec<PathBuf> = lines
        .map(str::trim)
        .filter(|l| {
            !l.is_empty()
                && *l != "-"
                && *l != NO_UPDATES
                && *l != NO_LIVE_PREVIEW
                && *l != VISUAL
                && *l != WINDOW_MAXIMIZED
                && !l.starts_with(NAME)
                && !l.starts_with(RELAY)
                && !l.starts_with(SPELLING)
                && !l.starts_with(LANGUAGE)
                && !l.starts_with(WORKSPACE)
                && !l.starts_with(RECENT_WORKSPACES)
                && !l.starts_with(WINDOW_SIZE)
                && !l.starts_with(FILES_RATIO)
                && !l.starts_with(PDF_RATIO)
                && !l.starts_with(GOAL)
        })
        .map(PathBuf::from)
        .collect();
    cfg.last_project = projs.first().cloned();
    projs.retain(|p| p.is_dir());
    cfg.recent = projs;
    cfg
}

pub fn load_config() -> Config {
    let Some(path) = config_path() else {
        return Config::default();
    };
    let Ok(text) = fs::read_to_string(path) else {
        return Config::default();
    };
    parse_config(&text)
}

pub fn format_config(cfg: &Config) -> String {
    let mut out = String::new();
    out.push_str(if cfg.dark { "1" } else { "0" });
    out.push('\n');
    out.push_str(&format!("{:.1}\n", cfg.font_size));
    if !cfg.check_updates {
        out.push_str(NO_UPDATES);
        out.push('\n');
    }
    if !cfg.live_preview {
        out.push_str(NO_LIVE_PREVIEW);
        out.push('\n');
    }
    if cfg.visual {
        out.push_str(VISUAL);
        out.push('\n');
    }
    for (name, value) in [(NAME, &cfg.name), (RELAY, &cfg.relay)] {
        if !value.is_empty() {
            out.push_str(&format!("{name}{}\n", value.replace(['\r', '\n'], " ")));
        }
    }
    out.push_str(&format!("{SPELLING}{}\n", cfg.spelling.code()));
    let mut paths: Vec<String> = Vec::new();
    if let Some(last) = &cfg.last_project {
        paths.push(last.to_string_lossy().into_owned());
    }
    for p in &cfg.recent {
        let s = p.to_string_lossy().into_owned();
        if !paths.contains(&s) {
            paths.push(s);
        }
    }
    if paths.is_empty() {
        paths.push("-".into());
    }
    for p in paths.into_iter().take(9) {
        out.push_str(&p);
        out.push('\n');
    }
    // At the end, where version 3.0.1 and older take it for a project that is gone.
    if !cfg.language.is_empty() {
        out.push_str(&format!("{LANGUAGE}{}\n", cfg.language));
    }
    if let Some(ws) = &cfg.workspace {
        let text = ws.to_string_lossy().replace(['\r', '\n'], "");
        if !text.is_empty() {
            out.push_str(&format!("{WORKSPACE}{text}\n"));
        }
    }
    if !cfg.recent_workspaces.is_empty() {
        let list: Vec<String> = cfg
            .recent_workspaces
            .iter()
            .map(|p| p.to_string_lossy().replace(['\r', '\n', '|'], ""))
            .filter(|s| !s.is_empty())
            .take(6)
            .collect();
        if !list.is_empty() {
            out.push_str(&format!("{RECENT_WORKSPACES}{}\n", list.join("|")));
        }
    }
    if let Some((w, h)) = cfg.window_size {
        out.push_str(&format!("{WINDOW_SIZE}{:.0}x{:.0}\n", w, h));
    }
    if cfg.maximized {
        out.push_str(WINDOW_MAXIMIZED);
        out.push('\n');
    }
    if (cfg.files_ratio - DEFAULT_FILES_RATIO).abs() > 0.001 {
        out.push_str(&format!("{FILES_RATIO}{:.4}\n", cfg.files_ratio.clamp(0.08, 0.38)));
    }
    if (cfg.pdf_ratio - DEFAULT_PDF_RATIO).abs() > 0.001 {
        out.push_str(&format!("{PDF_RATIO}{:.4}\n", cfg.pdf_ratio.clamp(0.20, 0.78)));
    }
    for (path, pages) in &cfg.goals {
        let path = path.to_string_lossy().replace(['\r', '\n'], "");
        out.push_str(&format!("{GOAL}{pages}|{path}\n"));
    }
    out
}

pub fn save_config(cfg: &Config) {
    // Tests must not change the settings of the person running them.
    if cfg!(test) {
        return;
    }
    let Some(path) = config_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let out = format_config(cfg);
    let _ = crate::store::write(&path, out.as_bytes());
}

/// Where new projects go: the folder for documents, wherever the system has it.
pub fn default_workspace() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let usual = home.as_ref().map(|home| home.join("Documents"));
    let folder = documents_folder(home.as_deref()).into_iter().chain(usual).find(|folder| folder.is_dir());
    folder.or(home).unwrap_or_else(std::env::temp_dir).join("rustyteX")
}

/// The active workspace: the user's remembered parent folder, or `default_workspace()`.
pub fn active_workspace(cfg: &Config) -> PathBuf {
    cfg.workspace.as_ref().filter(|p| !p.as_os_str().is_empty()).cloned().unwrap_or_else(default_workspace)
}

/// Records `dir` as the active default parent folder and places it at the top of `recent_workspaces`.
pub fn remember_workspace(cfg: &mut Config, dir: &Path) {
    if dir.as_os_str().is_empty() {
        return;
    }
    cfg.workspace = Some(dir.to_path_buf());
    cfg.recent_workspaces.retain(|p| p != dir);
    cfg.recent_workspaces.insert(0, dir.to_path_buf());
    cfg.recent_workspaces.truncate(6);
    save_config(cfg);
}

/// The user's Downloads folder, falling back to `default_workspace()`.
pub fn downloads_folder() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    if let Some(h) = &home {
        for name in ["Downloads", "Téléchargements"] {
            let p = h.join(name);
            if p.is_dir() {
                return p;
            }
        }
    }
    home.unwrap_or_else(default_workspace)
}

/// Whether `path` exists as a directory and contains no entries.
pub fn folder_is_empty(path: &Path) -> bool {
    path.is_dir() && fs::read_dir(path).is_ok_and(|mut d| d.next().is_none())
}

/// Finds the first `<name>-2`, `<name>-3`, ... that does not exist or is an empty folder.
pub fn suggested_unique_name(parent: &Path, name: &str) -> String {
    let base = name.trim();
    for n in 2.. {
        let candidate = format!("{base}-{n}");
        let path = parent.join(&candidate);
        if !path.exists() || folder_is_empty(&path) {
            return candidate;
        }
    }
    format!("{base}-2")
}

/// The folder for documents may be on another disk or, very often, inside OneDrive.
#[cfg(windows)]
fn documents_folder(_: Option<&Path>) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath};
    let mut text = std::ptr::null_mut();
    // SAFETY: the system stores a text that ends with 0, or null, and the text is freed once.
    unsafe {
        let result = SHGetKnownFolderPath(&FOLDERID_Documents, 0, std::ptr::null_mut(), &mut text);
        let length = if text.is_null() { 0 } else { (0..).take_while(|i| *text.add(*i) != 0).count() };
        let path = (result == 0 && length > 0).then(|| std::ffi::OsString::from_wide(std::slice::from_raw_parts(text, length)));
        CoTaskMemFree(text.cast());
        path.map(PathBuf::from)
    }
}

/// Its name depends on the language of the desktop.
#[cfg(not(windows))]
fn documents_folder(home: Option<&Path>) -> Option<PathBuf> {
    let settings = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| Some(home?.join(".config")))?;
    named_documents(&fs::read_to_string(settings.join("user-dirs.dirs")).ok()?, home?)
}

#[cfg(any(not(windows), test))]
fn named_documents(settings: &str, home: &Path) -> Option<PathBuf> {
    let line = settings.lines().find_map(|line| line.trim().strip_prefix("XDG_DOCUMENTS_DIR="))?.trim_matches('"');
    let folder = line.strip_prefix("$HOME").map_or_else(|| PathBuf::from(line), |rest| home.join(rest.trim_start_matches('/')));
    // Without a folder for documents, the setting names the home folder.
    (folder != home && folder.is_absolute()).then_some(folder)
}

/// A path for display, with the home folder written as `~`.
pub fn short_path(path: &Path) -> String {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    match home.and_then(|h| path.strip_prefix(h).ok().map(|rest| Path::new("~").join(rest))) {
        Some(short) => short.display().to_string(),
        None => path.display().to_string(),
    }
}

/// Creates the example project and returns its folder.
pub fn ensure_welcome(workspace: &Path) -> Result<PathBuf, String> {
    let dir = unique_dir(workspace, "Welcome");
    templates::find("report").ok_or(t!("The welcome document is missing."))?.create(&dir, "Welcome to rustyteX")?;
    Ok(dir)
}

pub fn unique_dir(parent: &Path, name: &str) -> PathBuf {
    let mut candidate = parent.join(name);
    let mut n = 2;
    while candidate.exists() {
        candidate = parent.join(format!("{name}-{n}"));
        n += 1;
    }
    candidate
}

pub fn sanitize_project_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(t!("Enter a project name.").into());
    }
    if let Some(problem) = wrong_name(name) {
        return Err(problem);
    }
    if name.chars().count() > 80 {
        return Err(t!("The project name is too long.").into());
    }
    Ok(name.to_string())
}

/// Why a file or folder cannot have this name.
pub fn wrong_name(name: &str) -> Option<String> {
    const BAD: &str = "/\\:*?\"<>|";
    if let Some(bad) = name.chars().find(|c| c.is_control() || BAD.contains(*c)) {
        return Some(if bad.is_control() {
            t!("The name contains a character that cannot be seen.").into()
        } else {
            t!("The name cannot contain {character}", character = bad)
        });
    }
    if name.trim_end_matches(['.', ' ']).is_empty() {
        return Some(t!("Enter a name.").into());
    }
    is_device(name).then(|| t!("Windows keeps the name {name} for itself. Choose another one.", name))
}

/// Names that Windows keeps for devices, such as `aux` and `con.tex`.
pub fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_lowercase();
    let numbered =
        stem.strip_prefix("com").or(stem.strip_prefix("lpt")).is_some_and(|n| n.len() == 1 && n.starts_with(|c: char| c.is_ascii_digit()));
    numbered || ["con", "prn", "aux", "nul"].contains(&stem.as_str())
}

#[cfg(test)]
pub fn create_project(parent: &Path, name: &str, template: &Template) -> Result<PathBuf, String> {
    let name = sanitize_project_name(name)?;
    let dir = parent.join(&name);
    if dir.exists() && fs::read_dir(&dir).map(|mut d| d.next().is_some()).unwrap_or(false) {
        return Err(t!("Folder already exists and is not empty: {folder}", folder = dir.display()));
    }
    template.create(&dir, &name)?;
    Ok(dir)
}

// ---------- File tree ----------

#[derive(Clone)]
pub struct TreeItem {
    pub rel: String,
    pub name: String,
    pub depth: usize,
    pub is_dir: bool,
}

const JUNK_DIRS: [&str; 5] = [".git", "node_modules", "target", "__pycache__", ".svn"];
const JUNK_EXTS: [&str; 11] = ["aux", "log", "out", "toc", "lof", "lot", "fls", "fdb_latexmk", "synctex", "gz", "bbl"];

pub fn is_ignored(name: &str, is_dir: bool) -> bool {
    if name.starts_with('.') {
        return true;
    }
    if is_dir {
        return JUNK_DIRS.contains(&name);
    }
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    JUNK_EXTS.contains(&ext.as_str())
}

/// Pictures that the app can show.
pub fn is_picture(name: &str) -> bool {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "pdf")
}

pub fn is_text(name: &str) -> bool {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "tex" | "typ" | "bib" | "sty" | "cls" | "def" | "cfg" | "clo" | "fd" | "ldf" | "bst" | "txt" | "md")
}

/// Files in which the app looks for headings, labels, sources and commands.
pub fn is_source(name: &str) -> bool {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "tex" | "typ" | "bib" | "sty" | "cls" | "def")
}

pub fn is_tex(name: &str) -> bool {
    Path::new(name).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("tex"))
}

pub fn is_typst(name: &str) -> bool {
    Path::new(name).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("typ"))
}

/// Larger files are not looked at.
pub const LARGEST_SOURCE: u64 = 4 << 20;

/// Folders with all kinds of things, which are not one project.
fn is_shelf(dir: &Path) -> bool {
    const SHELVES: [&str; 6] = ["Documents", "Desktop", "Downloads", "Bureau", "Téléchargements", "OneDrive"];
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    dir.parent().is_none()
        || home.is_some_and(|h| h.starts_with(dir))
        || dir.file_name().is_some_and(|name| SHELVES.iter().any(|s| name.eq_ignore_ascii_case(s)))
}

/// Whether a document in `folder` includes a file for which `is_part` holds.
fn includes(folder: &Path, document: &FileInfo, is_part: &dyn Fn(&Path) -> bool) -> bool {
    const MOST: usize = 300;
    let mut seen = HashSet::new();
    let mut open: Vec<String> = document.inputs().map(str::to_owned).collect();
    while let Some(name) = open.pop() {
        if seen.len() >= MOST || !seen.insert(name.clone()) {
            continue;
        }
        let path = [format!("{name}.tex"), name].into_iter().map(|n| folder.join(n)).find(|p| p.is_file());
        let Some(path) = path.and_then(|p| p.canonicalize().ok()) else {
            continue;
        };
        if is_part(&path) {
            return true;
        }
        open.extend(read_source(&path).iter().flat_map(|info| info.inputs()).map(str::to_owned));
    }
    false
}

fn read_source(path: &Path) -> Option<FileInfo> {
    let small = fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= LARGEST_SOURCE);
    small.then(|| Some(latex::scan(&crate::help::decode(&fs::read(path).ok()?).0, false))).flatten()
}

/// The project folder for a chapter, or for a folder that only has chapters: the one with the
/// document that includes them. None if there is no such document further up.
pub fn document_above(part: &Path) -> Option<PathBuf> {
    let part = part.canonicalize().ok()?;
    let file = part.is_file();
    let own = if file { part.parent()? } else { &part };
    if file {
        let info = read_source(&part)?;
        if info.is_document() {
            return None;
        }
        let named = info.root().map(|root| own.join(root.replace('\\', "/"))).and_then(|root| root.canonicalize().ok());
        if let Some(folder) = named.filter(|root| root.is_file()).as_deref().and_then(Path::parent).filter(|f| part.starts_with(f)) {
            return Some(plain(folder));
        }
    }
    let mut near = None;
    for (up, dir) in own.ancestors().enumerate().take(4).skip(usize::from(!file)) {
        let mut sources: Vec<PathBuf> =
            fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| is_tex(&p.to_string_lossy())).take(200).collect();
        sources.sort();
        let documents: Vec<FileInfo> =
            sources.iter().filter(|p| **p != part).filter_map(|p| read_source(p)).filter(FileInfo::is_document).collect();
        if documents.iter().any(|d| includes(dir, d, &|path| if file { path == part } else { path.starts_with(&part) })) {
            return Some(plain(dir));
        }
        // A new chapter may not be included yet.
        if !documents.is_empty() && up < 2 && near.is_none() && !is_shelf(dir) {
            near = Some(plain(dir));
        }
    }
    near
}

/// Windows writes complete paths as `\\?\C:\…`, which not every program understands.
fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\").filter(|rest| rest.as_bytes().get(1) == Some(&b':')) {
        Some(rest) => PathBuf::from(rest),
        None => path.to_path_buf(),
    }
}

/// Most files and folders to list. Something larger is not a project, but for example a whole
/// folder with downloads in which somebody saved a document.
pub const MOST_ITEMS: usize = 5000;

/// The files and folders of a project, in the order of the file list.
pub fn list_tree(root: &Path) -> Vec<TreeItem> {
    const DEEPEST: usize = 12;
    // Level by level, so the limit leaves out what is deepest.
    let mut folders: HashMap<String, Vec<(String, bool)>> = HashMap::new();
    let mut open = VecDeque::from([(String::new(), 0)]);
    let mut left = MOST_ITEMS;
    while let Some((rel, level)) = open.pop_front().filter(|_| left > 0) {
        let mut entries = read_folder(&root.join(&rel));
        if entries.len() > left {
            entries.sort_by_key(|(name, is_dir)| !is_dir && !is_text(name) && !is_picture(name));
            entries.truncate(left);
        }
        left -= entries.len();
        entries.sort_by_cached_key(|(name, is_dir)| (!is_dir, name.to_lowercase()));
        if level < DEEPEST {
            open.extend(entries.iter().filter(|(_, is_dir)| *is_dir).map(|(name, _)| (within(&rel, name), level + 1)));
        }
        folders.insert(rel, entries);
    }
    fn add(folders: &mut HashMap<String, Vec<(String, bool)>>, rel: &str, depth: usize, out: &mut Vec<TreeItem>) {
        for (name, is_dir) in folders.remove(rel).unwrap_or_default() {
            let child = within(rel, &name);
            out.push(TreeItem { rel: child.clone(), name, depth, is_dir });
            if is_dir {
                add(folders, &child, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    add(&mut folders, "", 0, &mut out);
    out
}

fn within(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// The names in a folder, and whether each is a folder too.
fn read_folder(dir: &Path) -> Vec<(String, bool)> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), e.file_type().ok()?.is_dir())))
        .filter(|(name, is_dir)| !is_ignored(name, *is_dir))
        .collect()
}

pub fn recent_add(recent: &mut Vec<PathBuf>, path: &Path) {
    recent.retain(|p| p != path && p.is_dir());
    recent.insert(0, path.to_path_buf());
    recent.truncate(8);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chapter_leads_to_its_document() {
        let base = std::env::temp_dir().join(format!("rustytex-above-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let write = |name: &str, text: &str| {
            let path = base.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        };
        let whole = |body: &str| format!("\\documentclass{{report}}\n\\begin{{document}}\n{body}\n\\end{{document}}\n");
        let main = write("Mémoire/mémoire.tex", &whole("\\input{parties/tout}"));
        write("Mémoire/parties/tout.tex", "\\input{parties/un/début}");
        let deep = write("Mémoire/parties/un/début.tex", "\\chapter{Début}");
        let new = write("Mémoire/parties/nouveau.tex", "\\chapter{Nouveau}");
        let folder = main.parent().unwrap();
        let above = |part: &Path| document_above(part).map(|p| p.canonicalize().unwrap());
        let expected = Some(folder.canonicalize().unwrap());
        assert_eq!(above(&deep), expected);
        assert_eq!(above(&new), expected);
        assert_eq!(above(&folder.join("parties")), expected);
        assert_eq!(above(&folder.join("parties/un")), expected);
        assert!(!document_above(&deep).unwrap().to_string_lossy().starts_with(r"\\?\"));
        // Documents of their own, and parts without a document.
        assert_eq!(above(&main), None);
        assert_eq!(above(&write("Mémoire/figures/plan.tex", &whole("x"))), None);
        assert_eq!(above(&write("seul/un.tex", "\\chapter{x}")), None);
        // A document in a folder with all kinds of things is only used if it includes the part.
        write("Documents/lettre.tex", &whole("\\input{lettre/texte}"));
        assert_eq!(above(&write("Documents/notes/a.tex", "x")), None);
        assert!(above(&write("Documents/lettre/texte.tex", "x")).is_some());
        // A part can name its document.
        let named = write("livre/a/b/c.tex", "% !TeX root = ../../livre.tex\nx");
        write("livre/livre.tex", &whole("x"));
        assert_eq!(above(&named), Some(base.join("livre").canonicalize().unwrap()));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn rejects_bad_project_names() {
        assert!(sanitize_project_name("").is_err());
        assert!(sanitize_project_name("../evil").is_err());
        assert!(sanitize_project_name("a/b").is_err());
        assert_eq!(sanitize_project_name("  Thesis  ").unwrap(), "Thesis");
    }

    #[test]
    fn ignores_build_artifacts() {
        assert!(is_ignored(".git", true));
        assert!(is_ignored("main.aux", false));
        assert!(!is_ignored("main.tex", false));
        assert!(is_text("chapter1.tex"));
        assert!(!is_text("figure.png"));
        assert!(is_picture("images/Figure.PNG") && !is_picture("main.tex"));
    }

    #[test]
    fn projects_go_to_the_folder_for_documents() {
        assert!(!default_workspace().starts_with(std::env::temp_dir()), "Windows deletes what is there");
        #[cfg(windows)]
        assert!(documents_folder(None).is_some_and(|folder| folder.is_dir()));
        let home = Path::new(if cfg!(windows) { "C:/home" } else { "/home/a" });
        assert_eq!(
            named_documents("# a\nXDG_MUSIC_DIR=\"$HOME/M\"\nXDG_DOCUMENTS_DIR=\"$HOME/Les documents\"\n", home),
            Some(home.join("Les documents"))
        );
        assert_eq!(named_documents("XDG_DOCUMENTS_DIR=\"$HOME/\"", home), None);
        assert_eq!(named_documents("", home), None);
    }

    #[test]
    fn names_that_windows_does_not_allow_are_refused() {
        for bad in ["", "a/b", "a:b", "why?", "aux", "Con.tex", "lpt1", "..", "a\u{7}"] {
            assert!(sanitize_project_name(bad).is_err(), "{bad}");
        }
        for good in ["My thesis", "Rapport été", "تقرير", "auxiliary", "com", "a.b"] {
            assert!(sanitize_project_name(good).is_ok(), "{good}");
        }
    }

    #[test]
    fn adds_recent_once() {
        let mut recent = Vec::new();
        recent_add(&mut recent, Path::new("/tmp"));
        recent_add(&mut recent, Path::new("/tmp"));
        assert_eq!(recent.len(), 1);
    }

    #[test]
    fn config_roundtrips_window_and_panel_ratios_without_polluting_recent() {
        let mut cfg = Config {
            dark: false,
            font_size: 13.0,
            window_size: Some((1613.0, 836.0)),
            maximized: true,
            files_ratio: 0.16,
            pdf_ratio: 0.42,
            ..Default::default()
        };
        let parsed = parse_config(&format_config(&cfg));
        assert!(!parsed.dark);
        assert_eq!(parsed.font_size, 13.0);
        assert_eq!(parsed.window_size, Some((1613.0, 836.0)));
        assert!(parsed.maximized);
        assert!((parsed.files_ratio - 0.16).abs() < 0.001);
        assert!((parsed.pdf_ratio - 0.42).abs() < 0.001);
        assert!(parsed.last_project.is_none());
        assert!(parsed.recent.is_empty());

        // Defaults omit optional ratio/window lines cleanly.
        cfg.window_size = None;
        cfg.maximized = false;
        cfg.files_ratio = DEFAULT_FILES_RATIO;
        cfg.pdf_ratio = DEFAULT_PDF_RATIO;
        let minimal = parse_config(&format_config(&cfg));
        assert_eq!(minimal.window_size, None);
        assert!(!minimal.maximized);
        assert!((minimal.files_ratio - DEFAULT_FILES_RATIO).abs() < 0.001);
        assert!((minimal.pdf_ratio - DEFAULT_PDF_RATIO).abs() < 0.001);
        assert!(minimal.last_project.is_none());
    }
}
