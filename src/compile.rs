// Native XeTeX compilation for a project folder on disk.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::synctex::SyncTex;

pub const MAX_PASSES: u32 = 4;
const TIMEOUT: Duration = Duration::from_secs(120);

pub struct CompileResult {
    pub ok: bool,
    pub status: i32,
    #[cfg_attr(not(test), allow(dead_code))]
    pub passes: u32,
    pub log: String,
    pub pdf: Option<Vec<u8>>,
    /// Links between the PDF and the source files.
    pub sync: Option<SyncTex>,
    pub elapsed_ms: u128,
}

pub fn xelatex_name() -> &'static str {
    if cfg!(windows) {
        "xelatex.exe"
    } else {
        "xelatex"
    }
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

/// Prepares a command that does not flash a console window on Windows.
pub fn quiet_command(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    // Otherwise Windows looks for programs in the project folder first, where a document from
    // someone else could bring its own `rungs.bat`.
    cmd.env("NoDefaultCurrentDirectoryInExePath", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Finds a directory containing the xelatex executable.
/// Order: TEXBIN, resources next to the app, TinyTeX, PATH, common install folders.
pub fn find_texbin() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(dir) = std::env::var("TEXBIN") {
        candidates.push(PathBuf::from(dir));
    }
    const REL: [&str; 4] = [
        "resources/TeX/bin/windows",
        "resources/TeX/bin/x86_64-linux",
        "resources/TinyTeX/bin/windows",
        "resources/TinyTeX/bin/x86_64-linux",
    ];
    if let Some(exe) = exe_dir() {
        for r in REL {
            candidates.push(exe.join(r));
        }
    }
    for (var, sub) in [
        ("HOME", ".TinyTeX/bin/x86_64-linux"),
        ("HOME", ".TinyTeX/bin/aarch64-linux"),
        ("APPDATA", "TinyTeX/bin/windows"),
        ("LOCALAPPDATA", "TinyTeX/bin/windows"),
    ] {
        if let Ok(base) = std::env::var(var) {
            candidates.push(PathBuf::from(base).join(sub));
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).filter(|p| p.is_absolute()));
    }
    // Installers often change PATH only for new sessions, so look in the usual places too.
    if cfg!(windows) {
        for (var, sub) in [
            ("LOCALAPPDATA", "Programs/MiKTeX/miktex/bin/x64"),
            ("ProgramFiles", "MiKTeX/miktex/bin/x64"),
        ] {
            if let Some(base) = std::env::var_os(var) {
                candidates.push(PathBuf::from(base).join(sub));
            }
        }
        candidates.extend(texlive_bins(Path::new("C:/texlive"), "windows"));
    } else {
        candidates.push(PathBuf::from("/usr/bin"));
        let platform = format!("{}-linux", std::env::consts::ARCH);
        candidates.extend(texlive_bins(Path::new("/usr/local/texlive"), &platform));
    }
    candidates.into_iter().find(|c| c.join(xelatex_name()).exists())
}

/// `<base>/<year>/bin/<platform>` for every installed TeX Live year, newest first.
fn texlive_bins(base: &Path, platform: &str) -> Vec<PathBuf> {
    let mut years: Vec<PathBuf> = fs::read_dir(base)
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    years.sort();
    years.into_iter().rev().map(|y| y.join("bin").join(platform)).collect()
}

pub fn tex_version(bin: &Path) -> String {
    quiet_command(&bin.join(xelatex_name()))
        .arg("--version")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string())
        .unwrap_or_default()
}

fn needs_rerun(log: &str) -> bool {
    let l = log.to_lowercase();
    if l.contains("no file ") && (l.contains(".toc") || l.contains(".out") || l.contains(".bbl")) {
        return true;
    }
    const NEEDLES: [&str; 6] = [
        "rerun to get",
        "label(s) may have changed",
        "there were undefined references",
        "undefined references",
        "undefined citations",
        "rerunfilecheck warning",
    ];
    NEEDLES.iter().any(|n| l.contains(n))
}

fn first_tex(dir: &Path, depth: usize) -> Option<PathBuf> {
    if depth > 4 {
        return None;
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for p in &entries {
        if p.is_file() && p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("tex")) {
            return Some(p.clone());
        }
    }
    for p in entries {
        if p.is_dir() {
            if let Some(found) = first_tex(&p, depth + 1) {
                return Some(found);
            }
        }
    }
    None
}

/// Root document: main.tex at the project root if present, else the active .tex file, else the first .tex file.
pub fn pick_root(project: &Path, active: Option<&Path>) -> Option<PathBuf> {
    let main = project.join("main.tex");
    if main.is_file() {
        return Some(main);
    }
    if let Some(a) = active {
        if a.is_file() && a.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("tex")) {
            return Some(a.to_path_buf());
        }
    }
    first_tex(project, 0)
}

/// The PATH for TeX tools, with the engine's own folder first.
fn tex_path(texbin: &Path) -> std::ffi::OsString {
    let old = std::env::var_os("PATH").unwrap_or_default();
    std::env::join_paths(std::iter::once(texbin.to_path_buf()).chain(std::env::split_paths(&old)))
        .unwrap_or_else(|_| texbin.as_os_str().to_owned())
}

/// Packages that were installed from the app when the TeX folder is read-only.
pub fn personal_tree() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?
    };
    Some(base.join("rustyteX").join("texmf"))
}

/// Where TeX keeps its list of fonts when the TeX folder is read-only.
pub fn personal_fonts() -> Option<PathBuf> {
    Some(personal_tree()?.with_file_name("texmf-var"))
}

/// A program of the TeX installation, set up to find the others and all packages.
pub fn tex_command(program: &Path, texbin: &Path) -> Command {
    let mut command = quiet_command(program);
    command.env("PATH", tex_path(texbin));
    if let Some(tree) = personal_tree().filter(|t| t.is_dir()) {
        // The comma separates it from the standard folders that follow.
        command.env("TEXMFAUXTREES", format!("{},", tree.display()).replace('\\', "/"));
    }
    if let Some(fonts) = personal_fonts().filter(|f| f.join("fonts/map/pdftex/updmap/pdftex.map").is_file()) {
        command.env("TEXMFVAR", fonts.display().to_string().replace('\\', "/"));
    }
    command
}

/// A program or library directly in `folder`. The TeX tools for Windows look for their helpers, such
/// as `cmd` and `rungs`, in the current folder before anywhere else, and that is the project's folder.
/// So a program in a downloaded project would be started by compiling any document in it.
pub fn program_in(folder: &Path) -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    // Many templates come with one of these. No tool of TeX starts anything with such a name.
    const SCRIPTS: [&str; 8] = ["build", "clean", "cleanup", "compile", "compiler", "compilation", "generate", "make"];
    const KINDS: [&str; 5] = ["exe", "com", "bat", "cmd", "dll"];
    let names = fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned());
    names.into_iter().find(|name| {
        let (stem, kind) = name.trim_end_matches(['.', ' ']).rsplit_once('.').unwrap_or((name, ""));
        let script = ["bat", "cmd"].iter().any(|k| kind.eq_ignore_ascii_case(k));
        let common = script && SCRIPTS.iter().any(|s| stem.eq_ignore_ascii_case(s));
        !common && KINDS.iter().any(|k| kind.eq_ignore_ascii_case(k))
    })
}

/// Turns the pages of the last run into the PDF, which takes longer than a run of XeTeX if there
/// are pictures. Returns what went wrong.
fn write_pdf(texbin: &Path, project: &Path, folder: &mut BuildFolder, job: &str) -> Result<(), String> {
    let out_dir = folder.path.clone();
    let pages = out_dir.join(format!("{job}.xdv"));
    let report = out_dir.join("__pdf.log");
    let run = |options: &[&str], pages: &Path| -> Result<(bool, String), String> {
        let start = || {
            let out = File::create(&report)?;
            let err = out.try_clone()?;
            let program = texbin.join(format!("xdvipdfmx{}", std::env::consts::EXE_SUFFIX));
            let mut command = tex_command(&program, texbin);
            command.args(options).arg("-o").arg(out_dir.join(format!("{job}.pdf"))).arg(pages);
            command.current_dir(project).stdin(Stdio::null()).stdout(out).stderr(err).spawn()
        };
        let mut child = start().map_err(|e| format!("Could not start xdvipdfmx: {e}"))?;
        let (code, timed_out) = wait_with_timeout(&mut child);
        let mut text = read_lossy(&report);
        if timed_out {
            text.push_str("\nWriting the PDF timed out.\n");
        }
        Ok((code == Some(0) && !timed_out, text))
    };
    // The options that XeTeX uses, but with less effort for compressing text, which saves little.
    let options = ["-q", "-E", "-z", "3"];
    if !folder.plain_pictures {
        let ready = fs::read(&pages).ok().and_then(|p| folder.pictures.replace(&p, project));
        let target = out_dir.join("__ready.xdv");
        // If this fails, something is wrong with the document or with our pictures: do it the usual way.
        if ready.is_some_and(|ready| fs::write(&target, ready).is_ok()) && run(&options, &target)?.0 {
            return Ok(());
        }
    }
    let (success, mut text) = run(&options, &pages)?;
    if success {
        return Ok(());
    }
    if text.contains("Cannot proceed without .vf or \"physical\" font") {
        // It names the font only when asked for details.
        for font in fonts_in(&run(&["-vv", "-E"], &pages)?.1) {
            text.push_str(&format!("\n! Font file `{font}.pfb' not found.\n"));
        }
    }
    Err(text)
}

fn fonts_in(report: &str) -> Vec<String> {
    let mut fonts: Vec<String> = Vec::new();
    for line in report.lines() {
        let name = line.split_once("Could not locate a virtual/physical font for TFM \"").and_then(|(_, rest)| rest.split('"').next());
        if let Some(name) = name.filter(|n| !fonts.iter().any(|f| f == n)) {
            fonts.push(name.to_owned());
        }
    }
    fonts
}

/// Runs BibTeX or Biber when the first pass shows that the document needs it.
/// Returns the tool's output, or None if the document has no bibliography.
fn run_bibliography(texbin: &Path, project: &Path, out_dir: &Path, job: &str) -> Option<String> {
    let tool = if out_dir.join(format!("{job}.bcf")).is_file() {
        "biber"
    } else {
        let aux = fs::read(out_dir.join(format!("{job}.aux"))).ok()?;
        if !String::from_utf8_lossy(&aux).contains("\\bibdata{") {
            return None;
        }
        "bibtex"
    };
    // The tools run in the output folder, so point them back at the project. A trailing
    // separator keeps the default search path.
    let sep = if cfg!(windows) { ";" } else { ":" };
    let mut search = project.as_os_str().to_owned();
    search.push(sep);
    let program = texbin.join(format!("{tool}{}", std::env::consts::EXE_SUFFIX));
    // Biber starts kpsewhich, and the document chooses the names of the files it writes here.
    if let Some(name) = program_in(out_dir) {
        return Some(format!("\nCould not run {tool}, because the document wrote the program {name}.\n"));
    }
    let log_path = out_dir.join("__bib.log");
    let outcome = File::create(&log_path).and_then(|out| {
        let err = out.try_clone()?;
        let mut child = tex_command(&program, texbin)
            .arg(job)
            .current_dir(out_dir)
            .env("BIBINPUTS", &search)
            .env("BSTINPUTS", &search)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .spawn()?;
        Ok(wait_with_timeout(&mut child))
    });
    let mut log = format!("\n--- {tool} ---\n");
    log.push_str(&read_lossy(&log_path));
    match outcome {
        Ok((_, true)) => log.push_str(&format!("\n{tool} timed out.\n")),
        Ok(_) => {}
        Err(e) => log.push_str(&format!("Could not run {tool}: {e}\n")),
    }
    Some(log)
}

/// TeX logs may contain bytes that are not valid UTF-8; never drop the log because of them.
fn read_lossy(path: &Path) -> String {
    const LONGEST: u64 = 16 << 20;
    let read = || {
        let mut file = File::open(path)?;
        // The error is at the end of a log.
        let start = file.metadata()?.len().saturating_sub(LONGEST);
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        file.take(LONGEST).read_to_end(&mut bytes)?;
        std::io::Result::Ok(bytes)
    };
    read().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

/// Whether the document wrote more than any real one does. A mistake such as an endless loop could
/// otherwise fill the disk, and the memory when the files are read.
fn too_much(folder: &Path) -> bool {
    const LARGEST: u64 = 500 << 20;
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    // Asks the file itself, because Windows updates the size in the folder late.
    files.filter_map(|e| fs::metadata(e.path()).ok()).map(|m| m.len()).sum::<u64>() > LARGEST
}

/// Waits for the child, killing it after TIMEOUT. Returns the exit code and whether it was stopped.
pub fn wait_with_timeout(child: &mut Child) -> (Option<i32>, bool) {
    wait_watching(child, None)
}

/// Also stops the child if it writes too much into the folder.
fn wait_watching(child: &mut Child, folder: Option<&Path>) -> (Option<i32>, bool) {
    let start = Instant::now();
    let mut looked = start;
    loop {
        let full = looked.elapsed() > Duration::from_millis(500) && {
            looked = Instant::now();
            folder.is_some_and(too_much)
        };
        match child.try_wait() {
            Ok(Some(status)) => return (status.code(), false),
            Ok(None) if full || start.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return (None, true);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(_) => return (None, false),
        }
    }
}

fn run_xelatex(texbin: &Path, project: &Path, out_dir: &Path, root_rel: &Path, log_path: &Path, shared: bool) -> (Option<i32>, String, bool) {
    let out_file = match File::create(log_path) {
        Ok(f) => f,
        Err(e) => return (None, format!("Could not create log file: {e}"), false),
    };
    let err_file = match out_file.try_clone() {
        Ok(f) => f,
        Err(e) => return (None, format!("Could not open log file: {e}"), false),
    };
    let output_arg = format!("-output-directory={}", out_dir.display());
    let mut child = match tex_command(&texbin.join(xelatex_name()), texbin)
        .args([
            // The PDF is written once, after the last run.
            "-no-pdf",
            "-interaction=nonstopmode",
            "-halt-on-error",
            "-file-line-error",
            // A negative value writes the data uncompressed.
            "-synctex=-1",
            &output_arg,
        ])
        .args(shared.then_some("-no-shell-escape"))
        .arg(root_rel)
        .current_dir(project)
        // Otherwise TeX breaks messages in the middle of file names.
        .env("max_print_line", "10000")
        .stdin(Stdio::null())
        .stdout(Stdio::from(out_file))
        .stderr(Stdio::from(err_file))
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return (None, format!("Failed to start xelatex: {e}"), false),
    };
    let (code, timed_out) = wait_watching(&mut child, Some(out_dir));
    let mut log = read_lossy(log_path);
    if timed_out {
        log.push_str("\n! Compilation was stopped, because it took too long or wrote too much. Look for a loop that never ends.\n");
    }
    (code, log, timed_out)
}


fn mirror_dirs(project: &Path, out_dir: &Path, rel: &Path, depth: usize) {
    if depth > 12 {
        return;
    }
    let dir = if rel.as_os_str().is_empty() { project.to_path_buf() } else { project.join(rel) };
    let Ok(rd) = fs::read_dir(&dir) else {
        return;
    };
    for entry in rd.filter_map(|e| e.ok()) {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if !is_dir || name_str.starts_with('.') || matches!(name_str.as_ref(), "node_modules" | "target" | "__pycache__") {
            continue;
        }
        let child_rel = rel.join(&name);
        let _ = fs::create_dir_all(out_dir.join(&child_rel));
        mirror_dirs(project, out_dir, &child_rel, depth + 1);
    }
}

/// A folder for the output of one document. While the app is open it is used again, so LaTeX finds
/// its references and table of contents from last time and usually needs a single run.
pub struct BuildFolder {
    path: PathBuf,
    /// What the last successful compilation was made for.
    made_for: Option<(PathBuf, PathBuf)>,
    /// What the bibliography in the folder was made from.
    bibliography: Option<Vec<u8>>,
    /// Pictures of all documents, also after a failed compilation.
    pub pictures: crate::pictures::Pictures,
    /// Leaves the pictures to xdvipdfmx.
    pub plain_pictures: bool,
    /// Others can change the document from their computers. With the helper programs that TeX may
    /// start, they could copy private files into the project, which are then sent to them.
    pub shared: bool,
}

impl BuildFolder {
    pub fn new() -> Self {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let name = format!("rustytex-build-{}-{count}-{stamp}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let pictures = crate::pictures::Pictures::new(path.with_extension("pictures"));
        Self { path, made_for: None, bibliography: None, pictures, plain_pictures: false, shared: false }
    }

    pub fn clear(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
        self.made_for = None;
        self.bibliography = None;
    }
}

impl Drop for BuildFolder {
    fn drop(&mut self) {
        self.clear();
    }
}

/// The files that LaTeX writes in one run and reads in the next.
type Notes = std::collections::BTreeMap<PathBuf, Vec<u8>>;

fn notes(folder: &Path) -> Notes {
    // Everything else is output that no later run reads.
    const OUTPUT: [&str; 7] = ["pdf", "log", "synctex", "xdv", "blg", "gz", "fls"];
    let mut found = Notes::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(next) = folders.pop() {
        for entry in fs::read_dir(&next).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                folders.push(path);
            } else if !path.extension().is_some_and(|e| OUTPUT.iter().any(|o| e == *o)) {
                if let Ok(bytes) = fs::read(&path) {
                    found.insert(path, bytes);
                }
            }
        }
    }
    found
}

/// Everything a bibliography depends on: the citations and the `.bib` and `.bst` files.
fn bibliography_input(notes: &Notes, project: &Path) -> Vec<u8> {
    let mut input = Vec::new();
    for (path, bytes) in notes {
        if path.extension().is_some_and(|e| e == "bcf") {
            input.extend(bytes);
        } else if path.extension().is_some_and(|e| e == "aux") {
            let text = String::from_utf8_lossy(bytes);
            for line in text.lines().filter(|l| ["\\citation", "\\bibdata", "\\bibstyle"].iter().any(|c| l.starts_with(c))) {
                input.extend(line.as_bytes());
            }
        }
    }
    for item in crate::project::list_tree(project) {
        if !item.is_dir && (item.rel.ends_with(".bib") || item.rel.ends_with(".bst")) {
            input.extend(item.rel.as_bytes());
            input.extend(fs::read(project.join(&item.rel)).unwrap_or_default());
        }
    }
    input
}

/// Whether the error is in a file from an earlier run, and not in the document.
fn blames_notes(log: &str) -> bool {
    let kinds = [".aux:", ".toc:", ".out:", ".bbl:", ".lof:", ".lot:", ".nav:"];
    log.contains("File ended while scanning") || log.lines().any(|l| kinds.iter().any(|k| l.contains(k)))
}

/// Compiles once in a new folder.
#[cfg(test)]
pub fn compile_project(project: &Path, root: &Path, texbin: &Path) -> CompileResult {
    compile_in(&mut BuildFolder::new(), project, root, texbin)
}

/// Compiles the project in `project` with `root` as the main file. Output goes to `folder`
/// so the user's project folder stays clean.
pub fn compile_in(folder: &mut BuildFolder, project: &Path, root: &Path, texbin: &Path) -> CompileResult {
    let started = Instant::now();
    let document = Some((project.to_owned(), root.to_owned()));
    if folder.made_for != document {
        folder.clear();
    }
    let known = folder.made_for.is_some();
    let mut result = compile_once(folder, known, project, root, texbin);
    if known && !result.ok && blames_notes(&result.log) {
        folder.clear();
        result = compile_once(folder, false, project, root, texbin);
    }
    if result.ok {
        folder.made_for = document;
    } else if folder.made_for.is_none() {
        folder.clear();
    }
    result.elapsed_ms = started.elapsed().as_millis();
    result
}

/// `known` means that the folder has the notes of a successful compilation.
fn compile_once(folder: &mut BuildFolder, known: bool, project: &Path, root: &Path, texbin: &Path) -> CompileResult {
    let out_dir = folder.path.clone();
    let out_dir = out_dir.as_path();
    let fail = |status: i32, log: String, passes: u32| CompileResult { ok: false, status, passes, log, pdf: None, sync: None, elapsed_ms: 0 };
    let Ok(root_rel) = root.strip_prefix(project) else {
        return fail(-2, "Root file is not inside the project folder.".into(), 0);
    };
    if let Some(name) = program_in(project) {
        let log = format!(
            "! The project folder contains the program {name}, which LaTeX could start by mistake.\n\
             If you do not know where it comes from, delete it. Otherwise move it into a subfolder, then recompile.\n"
        );
        return fail(-2, log, 0);
    }
    let root_rel = PathBuf::from(root_rel.to_string_lossy().replace('\\', "/"));
    if let Err(e) = fs::create_dir_all(out_dir) {
        return fail(-1, format!("Could not create temp directory: {e}"), 0);
    }
    // Mirror the project folder structure in the output directory so \include and
    // \includegraphics subfolders can write their auxiliary files.
    mirror_dirs(project, out_dir, Path::new(""), 0);
    // Outside the folder's notes, because it changes in every run.
    let log_path = out_dir.join("__run.log");
    let job = root_rel.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let bib_record = out_dir.join("__bib.log");
    let first = if known { notes(out_dir) } else { Notes::new() };
    let mut before = first.clone();
    let mut bib_input = folder.bibliography.clone();
    let mut passes = 0;
    let mut last_log = String::new();
    let mut last_status = -1;
    let mut success = false;
    let mut bib_log = known.then(|| read_lossy(&bib_record)).filter(|l| !l.is_empty()).map(|l| format!("\n--- bibliography ---\n{l}"));
    for pass in 1..=MAX_PASSES {
        passes = pass;
        let (code, log, timed_out) = run_xelatex(texbin, project, out_dir, &root_rel, &log_path, folder.shared);
        last_log = log;
        last_status = code.unwrap_or(-1);
        success = code == Some(0) && !timed_out;
        if !success {
            break;
        }
        let mut after = notes(out_dir);
        let input = bibliography_input(&after, project);
        let mut new_bibliography = false;
        if bib_input.as_ref() != Some(&input) {
            bib_input = Some(input);
            if let Some(log) = run_bibliography(texbin, project, out_dir, &job) {
                bib_log = Some(log);
                let with_bibliography = notes(out_dir);
                new_bibliography = with_bibliography != after;
                after = with_bibliography;
            }
        }
        // The first run of all has nothing to compare with, so ask the log. Later, another run is
        // needed exactly if this one would read something else than the last one did.
        let changed = if before.is_empty() { needs_rerun(&last_log) } else { after != before };
        before = after;
        if !(changed || new_bibliography) {
            break;
        }
    }
    if success {
        let _ = fs::remove_file(out_dir.join(format!("{job}.pdf")));
        if let Err(reason) = write_pdf(texbin, project, folder, &job) {
            last_log.push_str(&reason);
            last_status = -1;
            success = false;
        }
    }
    if let Some(bib) = bib_log {
        last_log.push_str(&bib);
    }
    if !success && known {
        // The run stopped in the middle of writing them.
        for path in notes(out_dir).keys().filter(|p| !first.contains_key(*p)) {
            let _ = fs::remove_file(path);
        }
        for (path, bytes) in &first {
            let _ = fs::write(path, bytes);
        }
    }
    if !success {
        return fail(last_status, last_log, passes);
    }
    folder.bibliography = bib_input;
    // XeTeX writes <job>.pdf to the top of the output folder even if the root is in a subfolder.
    match fs::read(out_dir.join(format!("{job}.pdf"))) {
        Ok(bytes) => CompileResult {
            ok: true,
            status: 0,
            passes,
            log: last_log,
            pdf: Some(bytes),
            sync: fs::read(out_dir.join(format!("{job}.synctex"))).ok().map(|data| SyncTex::parse(&String::from_utf8_lossy(&data), project)),
            elapsed_ms: 0,
        },
        Err(e) => fail(last_status, format!("{last_log}\nCould not read PDF output: {e}"), passes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_rerun_needs() {
        assert!(needs_rerun("LaTeX Warning: There were undefined references."));
        assert!(needs_rerun("Package rerunfilecheck Warning: File `main.out' has changed."));
        assert!(needs_rerun("No file main.toc."));
        assert!(needs_rerun("Label(s) may have changed. Rerun to get cross-references right."));
        assert!(!needs_rerun("Output written on main.pdf (1 page)."));
    }

    #[test]
    #[cfg(windows)]
    fn never_starts_programs_of_the_project() {
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-planted");
        fs::create_dir_all(dir.join("tools")).unwrap();
        fs::write(dir.join("main.tex"), "\\documentclass{article}\\begin{document}x\\end{document}").unwrap();
        fs::write(dir.join("tools/mine.exe"), "").unwrap();
        fs::write(dir.join("example.com.tex"), "").unwrap();
        fs::write(dir.join("Compile.bat"), "").unwrap();
        assert_eq!(program_in(&dir), None);
        for name in ["cmd.exe", "rungs.CMD", "mktexpk.bat", "gsdll64.dll"] {
            fs::write(dir.join(name), "").unwrap();
            let result = compile_project(&dir, &dir.join("main.tex"), Path::new("no-tex-here"));
            assert!(!result.ok && result.log.contains(name) && result.passes == 0, "{}", result.log);
            fs::remove_file(dir.join(name)).unwrap();
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn notices_when_the_folder_fills_up() {
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-full");
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("__run.log");
        let file = File::create(&log).unwrap();
        file.set_len(400 << 20).unwrap();
        assert!(!too_much(&dir));
        assert_eq!(read_lossy(&log).len(), 16 << 20);
        file.set_len(600 << 20).unwrap();
        assert!(too_much(&dir));
        drop(file);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_missing_fonts() {
        let report = "xdvipdfmx:warning: Could not locate a virtual/physical font for TFM \"callig15\".\n\
            xdvipdfmx:warning: >> There are no valid font mapping entry for this font.\n";
        assert_eq!(fonts_in(&report.repeat(2)), ["callig15"]);
        assert!(fonts_in("").is_empty());
    }

    #[test]
    fn compiling_again_reuses_what_latex_wrote() {
        let Some(texbin) = find_texbin() else {
            eprintln!("skipping: no xelatex found");
            return;
        };
        let dir = std::env::temp_dir().join(format!("rustytex-again-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let main = dir.join("main.tex");
        let write = |body: &str| {
            let text = format!("\\documentclass{{article}}\\begin{{document}}\\tableofcontents {body} \\bibliographystyle{{plain}}\\bibliography{{refs}}\\end{{document}}");
            fs::write(&main, text).unwrap();
        };
        let bib = |title: &str| fs::write(dir.join("refs.bib"), format!("@book{{k, title={{{title}}}, author={{A B}}, year=2000, publisher={{P}}}}")).unwrap();
        let mut folder = BuildFolder::new();
        let mut compile = || compile_in(&mut folder, &dir, &main, &texbin);
        bib("First");
        write("\\section{One}\\label{a} See \\ref{a} and \\cite{k}.");
        let first = compile();
        assert!(first.ok && first.passes >= 3, "{} {}", first.passes, first.log);
        // Changed text, but the same headings and references: one run.
        write("\\section{One}\\label{a} Now see \\ref{a} and \\cite{k}.");
        let second = compile();
        assert!(second.ok && second.passes == 1, "{} {}", second.passes, second.log);
        // An error in between must not lose the references.
        write("\\section{One}\\label{a} \\nonsense");
        let broken = compile();
        assert!(!broken.ok && broken.log.contains("Undefined control sequence"), "{}", broken.log);
        write("\\section{One}\\label{a} Again see \\ref{a} and \\cite{k}.");
        let third = compile();
        assert!(third.ok && third.passes == 1 && !third.log.contains("undefined"), "{} {}", third.passes, third.log);
        // New headings and new references need more runs, and the result is complete.
        write("\\section{Zero}\\section{One}\\label{a} See \\ref{a} and \\cite{k}.");
        let moved = compile();
        assert!(moved.ok && moved.passes == 2 && !moved.log.contains("Rerun"), "{} {}", moved.passes, moved.log);
        bib("Second");
        let cited = compile();
        assert!(cited.ok && cited.passes == 2, "{} {}", cited.passes, cited.log);
        // Another package can make the old files unreadable.
        write("\\section{One}\\label{a} See \\ref{a}.");
        assert!(compile().ok);
        let path = folder.path.clone();
        assert!(path.is_dir());
        drop(folder);
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn compiles_real_document_when_tex_is_available() {
        let Some(texbin) = find_texbin() else {
            eprintln!("skipping: no xelatex found");
            return;
        };
        let dir = std::env::temp_dir().join(format!("rustytex-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("chapitre")).unwrap();
        fs::write(
            dir.join("main.tex"),
            r"\documentclass[12pt]{report}
\usepackage[T1]{fontenc}
\usepackage{times}
\usepackage{pifont}
\begin{document}
\textsc{Test} \ding{42} \textbf{\textit{bold italic}}
\tableofcontents
\include{chapitre/part}
\end{document}
",
        )
        .unwrap();
        fs::write(
            dir.join("chapitre/part.tex"),
            r"\chapter{Part}\section*{Section}Hello \label{x} Part \ref{x}.",
        )
        .unwrap();
        let root = pick_root(&dir, None).unwrap();
        let res = compile_project(&dir, &root, &texbin);
        let _ = fs::remove_dir_all(&dir);
        assert!(res.ok, "compile failed (status {}):\n{}", res.status, res.log);
        assert!(res.pdf.as_ref().is_some_and(|p| p.starts_with(b"%PDF")));
        assert!(res.passes >= 2, "expected rerun for toc/refs, got {} passes", res.passes);
    }

    fn compile_files(tag: &str, files: &[(&str, &str)], root: &str) -> Option<CompileResult> {
        let Some(texbin) = find_texbin() else {
            eprintln!("skipping: no xelatex found");
            return None;
        };
        let dir = std::env::temp_dir().join(format!("rustytex test {tag} {}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let path = dir.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let res = compile_project(&dir, &dir.join(root), &texbin);
        let _ = fs::remove_dir_all(&dir);
        Some(res)
    }

    #[test]
    fn compiles_root_in_subfolder() {
        let tex = r"\documentclass{article}\begin{document}Hi\end{document}";
        let Some(res) = compile_files("sub", &[("paper/doc.tex", tex)], "paper/doc.tex") else { return };
        assert!(res.ok, "{}", res.log);
    }

    #[test]
    fn resolves_bibtex_citations() {
        let tex = r"\documentclass{article}\begin{document}See \cite{knuth}.
\bibliographystyle{plain}\bibliography{refs}\end{document}";
        let bib = "@book{knuth, author={Donald Knuth}, title={The TeXbook}, publisher={AW}, year={1984}}";
        let Some(res) = compile_files("bib", &[("main.tex", tex), ("refs.bib", bib)], "main.tex") else { return };
        assert!(res.ok, "{}", res.log);
        assert!(res.log.contains("--- bibtex ---"), "{}", res.log);
        assert!(!res.log.to_lowercase().contains("undefined"), "{}", res.log);
    }

    #[test]
    fn every_template_compiles() {
        let threads: Vec<_> = crate::project::Template::ALL
            .into_iter()
            .map(|t| {
                std::thread::spawn(move || {
                    // Set RUSTYTEX_PREVIEWS to a folder to draw the pictures for the template gallery.
                    let previews = std::env::var_os("RUSTYTEX_PREVIEWS").map(PathBuf::from);
                    let title = if previews.is_some() { t.label() } else { "R&D 100% test_1" };
                    let files = t.files(title);
                    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
                    let result = compile_files(t.label(), &refs, "main.tex");
                    if let (Some(folder), Some(pdf)) = (previews, result.as_ref().and_then(|r| r.pdf.clone())) {
                        let page = crate::pdf::render_page(std::sync::Arc::new(pdf), 0, 280).unwrap();
                        let [width, height] = page.size.map(|n| n as u32);
                        let colors: Vec<u8> = page.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
                        let path = folder.join(format!("{t:?}.png"));
                        image::save_buffer(path, &colors, width, height, image::ExtendedColorType::Rgb8).unwrap();
                    }
                    (t.label(), result)
                })
            })
            .collect();
        for t in threads {
            let (label, res) = t.join().unwrap();
            if let Some(res) = res {
                assert!(res.ok, "{label}:\n{}", res.log);
            }
        }
    }

    #[test]
    fn documents_from_others_cannot_start_programs_or_leak_files() {
        let Some(texbin) = find_texbin() else {
            eprintln!("skipping: no xelatex found");
            return;
        };
        let base = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-hostile");
        let dir = base.join("project");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.eps"), "%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 10 10\nshowpage\n").unwrap();
        fs::write(base.join("private.txt"), "secret").unwrap();
        let mut folder = BuildFolder::new();
        let index = folder.path.join("s.idx").display().to_string().replace('\\', "/");
        let text = r"\documentclass{article}\usepackage{graphicx}\begin{document}\includegraphics{a.eps}
\newread\r\newwrite\w\openin\r=../private.txt \read\r to\l
\immediate\openout\w=s.idx \immediate\write\w{\string\indexentry{\l}{1}}\immediate\closeout\w
\immediate\write18{makeindex -o stolen.tex INDEX}\immediate\write18{gregorio x}\end{document}";
        fs::write(dir.join("main.tex"), text.replace("INDEX", &index)).unwrap();
        folder.shared = true;
        assert!(compile_in(&mut folder, &dir, &dir.join("main.tex"), &texbin).passes > 0);
        assert!(!dir.join("stolen.tex").exists());
        folder.shared = false;
        for name in ["rungs", "gregorio"] {
            fs::write(dir.join(format!("{name}.bat")), "@echo ran> \"%~dp0ran.txt\"\r\n").unwrap();
        }
        let _ = compile_in(&mut folder, &dir, &dir.join("main.tex"), &texbin);
        assert!(!dir.join("ran.txt").exists());
        let _ = fs::remove_dir_all(base);
    }
}
