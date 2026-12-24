// Project files, templates, configuration and ZIP import/export on the local disk.

use crate::latex::{self, FileInfo};
use crate::spell::Language;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Template {
    Blank,
    Article,
    Report,
    Thesis,
    Paper,
    Slides,
    LabReport,
    Homework,
    Exam,
    Cv,
    Resume,
    Letter,
    CheatSheet,
    Book,
}

impl Template {
    pub const ALL: [Template; 14] = [
        Template::Blank,
        Template::Article,
        Template::Report,
        Template::Thesis,
        Template::Paper,
        Template::Slides,
        Template::LabReport,
        Template::Homework,
        Template::Exam,
        Template::Cv,
        Template::Resume,
        Template::Letter,
        Template::CheatSheet,
        Template::Book,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Template::Blank => "Blank",
            Template::Article => "Article",
            Template::Report => "Report",
            Template::Thesis => "Thesis",
            Template::Paper => "Two-column paper",
            Template::Slides => "Slides",
            Template::LabReport => "Lab report",
            Template::Homework => "Homework",
            Template::Exam => "Exam",
            Template::Cv => "Modern CV",
            Template::Resume => "Simple resume",
            Template::Letter => "Letter",
            Template::CheatSheet => "Cheat sheet",
            Template::Book => "Book",
        }
    }

    /// A small PNG picture of the first page.
    pub fn preview(self) -> &'static [u8] {
        macro_rules! preview {
            ($name:literal) => {
                include_bytes!(concat!("../assets/templates/previews/", $name, ".png"))
            };
        }
        match self {
            Template::Blank => preview!("Blank"),
            Template::Article => preview!("Article"),
            Template::Report => preview!("Report"),
            Template::Thesis => preview!("Thesis"),
            Template::Paper => preview!("Paper"),
            Template::Slides => preview!("Slides"),
            Template::LabReport => preview!("LabReport"),
            Template::Homework => preview!("Homework"),
            Template::Exam => preview!("Exam"),
            Template::Cv => preview!("Cv"),
            Template::Resume => preview!("Resume"),
            Template::Letter => preview!("Letter"),
            Template::CheatSheet => preview!("CheatSheet"),
            Template::Book => preview!("Book"),
        }
    }

    pub fn files(self, title: &str) -> Vec<(String, String)> {
        let title = latex_escape(title);
        let one = |text: &str| vec![("main.tex".to_owned(), text.replace("@TITLE@", &title))];
        match self {
            Template::Thesis => [
                ("main.tex", include_str!("../assets/templates/thesis/main.tex")),
                ("chapters/introduction.tex", include_str!("../assets/templates/thesis/chapters/introduction.tex")),
                ("chapters/background.tex", include_str!("../assets/templates/thesis/chapters/background.tex")),
                ("chapters/results.tex", include_str!("../assets/templates/thesis/chapters/results.tex")),
                ("chapters/conclusion.tex", include_str!("../assets/templates/thesis/chapters/conclusion.tex")),
                ("references.bib", include_str!("../assets/templates/thesis/references.bib")),
            ]
            .map(|(name, text)| (name.to_owned(), text.replace("@TITLE@", &title)))
            .into(),
            Template::Paper => one(include_str!("../assets/templates/paper.tex")),
            Template::Slides => one(include_str!("../assets/templates/slides.tex")),
            Template::LabReport => one(include_str!("../assets/templates/lab.tex")),
            Template::Exam => one(include_str!("../assets/templates/exam.tex")),
            Template::CheatSheet => one(include_str!("../assets/templates/cheatsheet.tex")),
            Template::Cv => one(include_str!("../assets/templates/cv.tex")),
            Template::Book => one(include_str!("../assets/templates/book.tex")),
            Template::Report => vec![("main.tex".into(), report_template(&title))],
            Template::Article => vec![("main.tex".into(), article_template(&title))],
            Template::Homework => vec![("main.tex".into(), homework_template(&title))],
            Template::Letter => vec![("main.tex".into(), letter_template(&title))],
            Template::Resume => vec![("main.tex".into(), resume_template(&title))],
            Template::Blank => vec![(
                "main.tex".into(),
                format!(
                    "\\documentclass[11pt,a4paper]{{article}}\n\\usepackage[T1]{{fontenc}}\n\\title{{{title}}}\n\\author{{}}\n\\date{{}}\n\n\\begin{{document}}\n\\maketitle\n\nHello, world!\n\n\\end{{document}}\n"
                ),
            )],
        }
    }
}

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

fn report_template(title: &str) -> String {
    format!(
        r#"\documentclass[12pt,a4paper]{{report}}
\usepackage[T1]{{fontenc}}
\usepackage[utf8]{{inputenc}}
\usepackage[margin=2.4cm]{{geometry}}
\usepackage{{times}}
\usepackage{{microtype}}
\usepackage{{amsmath,amssymb}}
\usepackage{{booktabs}}
\usepackage{{graphicx}}
\usepackage{{xcolor}}
\usepackage{{hyperref}}
\hypersetup{{colorlinks=true,linkcolor=blue,urlcolor=blue}}

\title{{{title}}}
\author{{Your Name}}
\date{{\today}}

\begin{{document}}
\maketitle

\begin{{abstract}}
This document was created with rustyteX. Edit the source on the left, then press
\textbf{{Compile}} (or Ctrl+Enter) to rebuild the PDF preview on the right.
\end{{abstract}}

\tableofcontents
\listoftables

\chapter{{Introduction}}
\section{{Overview}}
Write your text here. Use \verb|\section{{...}}| and \verb|\subsection{{...}}| to structure the document.
The document is typeset by the XeTeX engine installed on your computer.

\begin{{itemize}}
  \item Edit any \texttt{{.tex}} file in the project tree on the left.
  \item Press \textbf{{Compile}} to update the preview.
  \item Export the PDF or save a project archive from the \textbf{{File}} menu.
\end{{itemize}}

\section{{Mathematics}}
Inline math such as $e^{{i\pi}} + 1 = 0$ works, and so do displayed equations:
\begin{{equation}}
  \int_{{-\infty}}^{{\infty}} e^{{-x^2}}\,\mathrm{{d}}x = \sqrt{{\pi}}.
\end{{equation}}

\chapter{{Results}}
\section{{A table}}
\begin{{table}}[h]
  \centering
  \begin{{tabular}}{{lrr}}
    \toprule
    Item & Quantity & Value \\
    \midrule
    Alpha & 12 & 3.4 \\
    Beta  & 7  & 8.1 \\
    Gamma & 21 & 1.9 \\
    \bottomrule
  \end{{tabular}}
  \caption{{A sample table built with booktabs.}}
  \label{{tab:sample}}
\end{{table}}

Table~\ref{{tab:sample}} shows how cross-references are resolved automatically by rerunning XeTeX.

\chapter{{Conclusion}}
The project lives as plain files in a folder on your computer. Nothing is uploaded anywhere.

\end{{document}}
"#
    )
}

fn article_template(title: &str) -> String {
    format!(
        r#"\documentclass[11pt,a4paper]{{article}}
\usepackage[T1]{{fontenc}}
\usepackage[utf8]{{inputenc}}
\usepackage[margin=2.5cm]{{geometry}}
\usepackage{{amsmath,amssymb,amsthm}}
\usepackage{{graphicx}}
\usepackage{{booktabs}}
\usepackage{{hyperref}}
\hypersetup{{colorlinks=true,linkcolor=blue,urlcolor=blue}}

\newtheorem{{theorem}}{{Theorem}}

\title{{{title}}}
\author{{Your Name}}
\date{{\today}}

\begin{{document}}
\maketitle

\begin{{abstract}}
A short abstract for your article. Replace this text with a summary of your work.
\end{{abstract}}

\section{{Introduction}}
Start writing here.

\section{{Main result}}
\begin{{theorem}}
For every $n \ge 1$, the sum $1 + 2 + \dots + n$ equals $\frac{{n(n+1)}}{{2}}$.
\end{{theorem}}

\section{{Conclusion}}
Summarize the contributions of the paper.

\bibliographystyle{{plain}}
% \bibliography{{references}}

\end{{document}}
"#
    )
}

fn homework_template(title: &str) -> String {
    format!(
        r#"\documentclass[11pt,a4paper]{{article}}
\usepackage[T1]{{fontenc}}
\usepackage[utf8]{{inputenc}}
\usepackage[margin=2.2cm]{{geometry}}
\usepackage{{amsmath,amssymb}}
\usepackage{{enumitem}}
\usepackage{{fancyhdr}}
\pagestyle{{fancy}}
\fancyhf{{}}
\fancyhead[L]{{{title}}}
\fancyhead[R]{{\today}}
\fancyfoot[C]{{\thepage}}

\title{{{title}}}
\author{{Your Name}}
\date{{}}

\begin{{document}}
\maketitle
\thispagestyle{{fancy}}

\section*{{Exercise 1}}
Compute the derivative of $f(x) = x^2 \sin x$.

\section*{{Solution}}
By the product rule,
\[
  f'(x) = 2x \sin x + x^2 \cos x.
\]

\section*{{Exercise 2}}
Prove that $\sqrt{{2}}$ is irrational.

\section*{{Solution}}
Suppose $\sqrt{{2}} = p/q$ with $\gcd(p,q)=1$. Then $p^2 = 2q^2$, so $p$ is even\dots

\end{{document}}
"#
    )
}

fn letter_template(title: &str) -> String {
    format!(
        r#"\documentclass[11pt,a4paper]{{article}}
\usepackage[T1]{{fontenc}}
\usepackage[utf8]{{inputenc}}
\usepackage[margin=2.5cm]{{geometry}}
\pagestyle{{empty}}
\setlength{{\parindent}}{{0pt}}
\setlength{{\parskip}}{{1em}}

\begin{{document}}
\begin{{flushright}}
Your Name\\
Your Street\\
City, Country\\
\today
\end{{flushright}}

\vspace{{1cm}}
Dear Sir or Madam,

\vspace{{0.5cm}}
I am writing to you regarding {title}.

Please do not hesitate to contact me if you need any further information.

\vspace{{1cm}}
Yours faithfully,\\[2em]
Your Name
\end{{document}}
"#
    )
}

fn resume_template(title: &str) -> String {
    format!(
        r#"\documentclass[11pt,a4paper]{{article}}
\usepackage[T1]{{fontenc}}
\usepackage[utf8]{{inputenc}}
\usepackage[margin=1.8cm]{{geometry}}
\usepackage{{enumitem}}
\usepackage{{titlesec}}
\usepackage{{hyperref}}
\hypersetup{{hidelinks}}
\pagestyle{{empty}}
\setlength{{\parindent}}{{0pt}}
\titleformat{{\section}}{{\large\bfseries}}{{}}{{0em}}{{}}[\titlerule]
\titlespacing*{{\section}}{{0pt}}{{10pt}}{{4pt}}

\begin{{document}}
\begin{{center}}
{{\LARGE\bfseries Your Name}}\\[4pt]
email@example.com \textbullet{{}} +00 000 000 000 \textbullet{{}} City, Country
\end{{center}}

\section*{{{title}}}
A short profile describing your experience, interests and goals.

\section*{{Experience}}
\begin{{itemize}}[leftmargin=1.2em]
  \item \textbf{{Job title}}, Company \hfill 2024--Present\\
        Short description of your responsibilities and achievements.
  \item \textbf{{Job title}}, Company \hfill 2021--2024\\
        Short description of your responsibilities and achievements.
\end{{itemize}}

\section*{{Education}}
\begin{{itemize}}[leftmargin=1.2em]
  \item \textbf{{Degree}}, University \hfill 2018--2021
\end{{itemize}}

\section*{{Skills}}
LaTeX, Rust, technical writing, data analysis.
\end{{document}}
"#
    )
}

// ---------- Configuration ----------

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
}

impl Default for Config {
    fn default() -> Self {
        Self {
            last_project: None,
            recent: Vec::new(),
            dark: true,
            font_size: 14.0,
            check_updates: true,
            live_preview: true,
            visual: false,
            name: String::new(),
            relay: String::new(),
            spelling: Language::Auto,
        }
    }
}

/// Line in the settings file that turns the update check off.
const NO_UPDATES: &str = "no-update-check";
const NO_LIVE_PREVIEW: &str = "no-live-preview";
const VISUAL: &str = "visual-editor";
const NAME: &str = "name=";
const RELAY: &str = "relay=";
const SPELLING: &str = "spelling=";

pub fn config_path() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("rustyteX").join("config.txt"))
    } else {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("rustytex").join("config.txt"))
    }
}

pub fn load_config() -> Config {
    let mut cfg = Config::default();
    let Some(path) = config_path() else {
        return cfg;
    };
    let Ok(text) = fs::read_to_string(path) else {
        return cfg;
    };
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
    let setting = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)).unwrap_or("").trim().to_owned();
    cfg.name = setting(NAME);
    cfg.relay = setting(RELAY);
    let language = text.lines().find_map(|l| Language::from_code(l.trim().strip_prefix(SPELLING)?));
    cfg.spelling = language.unwrap_or(cfg.spelling);
    let mut projs: Vec<PathBuf> = lines
        .map(str::trim)
        .filter(|l| !l.is_empty() && *l != "-" && *l != NO_UPDATES && *l != NO_LIVE_PREVIEW && *l != VISUAL && !l.starts_with(NAME) && !l.starts_with(RELAY) && !l.starts_with(SPELLING))
        .map(PathBuf::from)
        .collect();
    cfg.last_project = projs.first().cloned();
    projs.retain(|p| p.is_dir());
    cfg.recent = projs;
    cfg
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
    let _ = crate::store::write(&path, out.as_bytes());
}

pub fn default_workspace() -> PathBuf {
    if cfg!(windows) {
        if let Some(docs) = std::env::var_os("USERPROFILE") {
            let docs = PathBuf::from(docs).join("Documents");
            if docs.is_dir() {
                return docs.join("rustyteX");
            }
        }
    } else if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        let docs = home.join("Documents");
        if docs.is_dir() {
            return docs.join("rustyteX");
        }
        return home.join("rustyteX");
    }
    std::env::temp_dir().join("rustyteX")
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
pub fn ensure_welcome(workspace: &Path) -> PathBuf {
    let dir = unique_dir(workspace, "Welcome");
    let _ = fs::create_dir_all(&dir);
    for (rel, content) in Template::Report.files("Welcome to rustyteX") {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, content);
    }
    dir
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
        return Err("Enter a project name.".into());
    }
    if name == "." || name == ".." || name.contains(['/', '\\', ':', '\0']) {
        return Err("The project name cannot contain / \\ : or NUL.".into());
    }
    if name.chars().count() > 80 {
        return Err("The project name is too long.".into());
    }
    Ok(name.to_string())
}

pub fn create_project(parent: &Path, name: &str, template: Template) -> Result<PathBuf, String> {
    let name = sanitize_project_name(name)?;
    let dir = parent.join(&name);
    if dir.exists() && fs::read_dir(&dir).map(|mut d| d.next().is_some()).unwrap_or(false) {
        return Err(format!("Folder already exists and is not empty: {}", dir.display()));
    }
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create folder: {e}"))?;
    for (rel, content) in template.files(&name) {
        let path = dir.join(&rel);
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).map_err(|e| format!("Could not create folder: {e}"))?;
        }
        fs::write(&path, content).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    }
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
const JUNK_EXTS: [&str; 11] = [
    "aux", "log", "out", "toc", "lof", "lot", "fls", "fdb_latexmk", "synctex", "gz", "bbl",
];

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
    matches!(
        ext.as_str(),
        "tex" | "bib" | "sty" | "cls" | "def" | "cfg" | "clo" | "fd" | "ldf" | "bst" | "txt" | "md"
    )
}

/// Files in which the app looks for headings, labels, sources and commands.
pub fn is_source(name: &str) -> bool {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "tex" | "bib" | "sty" | "cls" | "def")
}

pub fn is_tex(name: &str) -> bool {
    Path::new(name).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("tex"))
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
        let mut sources: Vec<PathBuf> = fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| is_tex(&p.to_string_lossy())).take(200).collect();
        sources.sort();
        let documents: Vec<FileInfo> = sources.iter().filter(|p| **p != part).filter_map(|p| read_source(p)).filter(FileInfo::is_document).collect();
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
    if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") }
}

/// The names in a folder, and whether each is a folder too.
fn read_folder(dir: &Path) -> Vec<(String, bool)> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), e.file_type().ok()?.is_dir())))
        .filter(|(name, is_dir)| !is_ignored(name, *is_dir))
        .collect()
}

// ---------- ZIP ----------

const MAX_ZIP_BYTES: u64 = 600 * 1024 * 1024;
const MAX_ZIP_FILES: usize = 5000;

pub fn import_zip(zip_path: &Path, workspace: &Path) -> Result<PathBuf, String> {
    let file = File::open(zip_path).map_err(|e| format!("Could not open ZIP: {e}"))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("Invalid ZIP archive: {e}"))?;
    let stem = zip_path.file_stem().and_then(|s| s.to_str()).unwrap_or("Imported");
    let stem = if sanitize_project_name(stem).is_ok() { stem.to_string() } else { "Imported".into() };
    fs::create_dir_all(workspace).map_err(|e| format!("Could not create workspace: {e}"))?;
    let dest = unique_dir(workspace, &stem);
    fs::create_dir_all(&dest).map_err(|e| format!("Could not create folder: {e}"))?;

    let mut total: u64 = 0;
    let mut count = 0;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("Could not read ZIP entry: {e}"))?;
        let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let first = rel.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned());
        if first.as_deref() == Some("__MACOSX") {
            continue;
        }
        // Git settings and hooks can start programs, and exported projects do not have them either.
        if rel.components().any(|c| c.as_os_str().eq_ignore_ascii_case(".git")) {
            continue;
        }
        // On Windows a colon writes to a hidden part of another file.
        if cfg!(windows) && rel.to_string_lossy().contains(':') {
            continue;
        }
        count += 1;
        if count > MAX_ZIP_FILES {
            let _ = fs::remove_dir_all(&dest);
            return Err("ZIP archive has too many files (limit 5000).".into());
        }
        total = total.saturating_add(entry.size());
        if total > MAX_ZIP_BYTES {
            let _ = fs::remove_dir_all(&dest);
            return Err("ZIP archive is too large (limit 600 MB uncompressed).".into());
        }
        let out_path = dest.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| format!("Could not create folder: {e}"))?;
        } else {
            if let Some(p) = out_path.parent() {
                fs::create_dir_all(p).map_err(|e| format!("Could not create folder: {e}"))?;
            }
            let mut out = File::create(&out_path).map_err(|e| format!("Could not write {}: {e}", out_path.display()))?;
            // Fails if there is more than the stated size.
            io::copy(&mut entry, &mut out).map_err(|e| format!("Could not extract {}: {e}", out_path.display()))?;
        }
    }

    // If everything was inside a single top-level folder, open that folder instead.
    if !dest.join("main.tex").is_file() {
        let children: Vec<PathBuf> = fs::read_dir(&dest)
            .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).collect())
            .unwrap_or_default();
        if children.len() == 1 && children[0].is_dir() {
            return Ok(children[0].clone());
        }
    }
    Ok(dest)
}

pub fn export_zip(root: &Path, zip_path: &Path) -> Result<(), String> {
    let file = File::create(zip_path).map_err(|e| format!("Could not create ZIP: {e}"))?;
    let mut writer = ZipWriter::new(file);
    let options: SimpleFileOptions = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut files = Vec::new();
    collect_export_files(root, "", &mut files, 0);
    for rel in files {
        let full = root.join(&rel);
        let data = fs::read(&full).map_err(|e| format!("Could not read {}: {e}", full.display()))?;
        writer.start_file(rel.replace('\\', "/"), options).map_err(|e| format!("ZIP error: {e}"))?;
        use std::io::Write;
        writer.write_all(&data).map_err(|e| format!("ZIP error: {e}"))?;
    }
    writer.finish().map_err(|e| format!("Could not finish ZIP: {e}"))?;
    Ok(())
}

fn collect_export_files(root: &Path, rel: &str, out: &mut Vec<String>, level: usize) {
    if level > 12 {
        return;
    }
    let dir = if rel.is_empty() { root.to_path_buf() } else { root.join(rel) };
    let Ok(rd) = fs::read_dir(&dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(ft) = e.file_type() else {
            continue;
        };
        if is_ignored(&name, ft.is_dir()) {
            continue;
        }
        let child_rel = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        if ft.is_dir() {
            collect_export_files(root, &child_rel, out, level + 1);
        } else if ft.is_file() {
            out.push(child_rel);
        }
    }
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
    fn templates_are_non_empty_latex() {
        for t in Template::ALL {
            let files = t.files("My Project");
            assert_eq!(files[0].0, "main.tex");
            let src = &files[0].1;
            assert!(files.iter().all(|(_, text)| !text.contains("@TITLE@")));
            assert!(src.contains("\\documentclass"));
            assert!(src.contains("\\begin{document}"));
            assert!(src.contains("\\end{document}"));
        }
    }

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
    fn a_hostile_zip_stays_in_its_folder() {
        use std::io::Write;
        let base = unique_dir(&std::env::temp_dir(), "rustytex-hostile-zip");
        fs::create_dir_all(&base).unwrap();
        let zip = base.join("a.zip");
        let mut writer = ZipWriter::new(File::create(&zip).unwrap());
        let options = SimpleFileOptions::default();
        let names = [
            "main.tex", "../up.tex", "/abs.tex", "x/../../up2.tex", "..\\up3.tex", ".git/config", "sub/.GIT/hooks/pre-commit", "main.tex:hidden", "C:/abs2.tex",
        ];
        for name in names {
            writer.start_file(name, options).unwrap();
            writer.write_all(name.as_bytes()).unwrap();
        }
        writer.add_symlink("link.tex", "../../secret.tex", options).unwrap();
        writer.finish().unwrap();
        let space = base.join("space");
        let folder = import_zip(&zip, &space).unwrap();
        assert_eq!(fs::read_to_string(folder.join("main.tex")).unwrap(), "main.tex");
        assert!(!folder.join(".git").exists() && !folder.join("sub/.GIT").exists());
        assert!(!folder.join("link.tex").symlink_metadata().unwrap().file_type().is_symlink());
        let count = |dir: &Path| fs::read_dir(dir).unwrap().count();
        assert_eq!((count(&base), count(&space)), (2, 1));
        // The second import does not touch the first.
        assert_ne!(import_zip(&zip, &space).unwrap(), folder);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn adds_recent_once() {
        let mut recent = Vec::new();
        recent_add(&mut recent, Path::new("/tmp"));
        recent_add(&mut recent, Path::new("/tmp"));
        assert_eq!(recent.len(), 1);
    }
}
