// Native XeTeX compilation for a project folder on disk.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::chapters::{self, Base};
use crate::kept::{self, Place, Row};
use crate::pdf::Document;
use crate::pictures::Pictures;
use crate::preamble::Preamble;
use crate::store::{patiently, reason};
use crate::synctex::SyncTex;

pub const MAX_PASSES: u32 = 4;
const TIMEOUT: Duration = Duration::from_secs(120);

/// Tells a compilation in another thread that nobody needs its result anymore.
#[derive(Clone, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn request(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn requested(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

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
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()))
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
        for (var, sub) in [("LOCALAPPDATA", "Programs/MiKTeX/miktex/bin/x64"), ("ProgramFiles", "MiKTeX/miktex/bin/x64")] {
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
    let mut years: Vec<PathBuf> = fs::read_dir(base).map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).collect()).unwrap_or_default();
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
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?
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
/// are pictures. Leaves out the first `from` pages. Returns what is wrong with the pictures, or with
/// everything, as lines for the log.
fn write_pdf(
    texbin: &Path,
    project: &Path,
    out_dir: &Path,
    job: &str,
    pictures: Option<&mut Pictures>,
    from: usize,
) -> Result<String, String> {
    let pages = out_dir.join(format!("{job}.xdv"));
    let report = out_dir.join("__pdf.log");
    // Whether it worked, what it wrote, and whether it crashed.
    let run = |options: &[&str], pages: &Path| -> Result<(bool, String, bool), String> {
        let start = || {
            let out = File::create(&report)?;
            let err = out.try_clone()?;
            let program = texbin.join(format!("xdvipdfmx{}", std::env::consts::EXE_SUFFIX));
            let mut command = tex_command(&program, texbin);
            command.args(options).arg("-o").arg(out_dir.join(format!("{job}.pdf"))).arg(pages);
            command.current_dir(project).stdin(Stdio::null()).stdout(out).stderr(err).spawn()
        };
        let mut child = start().map_err(|e| not_started("LaTeX", &e))?;
        let (code, timed_out) = wait_with_timeout(&mut child);
        let mut text = read_lossy(&report);
        if timed_out {
            text.push_str("\nWriting the PDF timed out.\n");
        }
        Ok((code == Some(0) && !timed_out, text, crashed(code) && !timed_out))
    };
    // The options that XeTeX uses, but with less effort for compressing text, which saves little.
    let range = format!("{}-", from + 1);
    let mut options = vec!["-q", "-E", "-z", "3"];
    if from > 0 {
        options.extend(["-s", &range]);
    }
    let mut flaws = String::new();
    if let Some(pictures) = pictures {
        let bytes = fs::read(&pages).unwrap_or_default();
        let target = out_dir.join("__ready.xdv");
        // One damaged picture stops everything, so the second time a gray box is in its place.
        for _ in 0..2 {
            let ready = pictures.replace(&bytes, project).filter(|ready| fs::write(&target, ready).is_ok());
            let worked = run(&options, if ready.is_some() { &target } else { &pages })?.0;
            flaws = pictures.flaws(&bytes, project);
            if worked {
                return Ok(flaws);
            }
            if !pictures.leave_out(&bytes, project) {
                break;
            }
        }
    }
    // Something is wrong with the document, or with our pictures: do it the usual way.
    let (success, mut text, crash) = run(&options, &pages)?;
    if success {
        return Ok(flaws);
    }
    if text.contains("Cannot proceed without .vf or \"physical\" font") {
        // It names the font only when asked for details.
        for font in fonts_in(&run(&["-vv", "-E"], &pages)?.1) {
            text.push_str(&format!("\n! Font file `{font}.pfb' not found.\n"));
        }
    }
    // It does not say which picture is damaged, and on Linux it crashes then.
    text.push_str(&flaws);
    if no_memory(&text) {
        text.push_str(NO_MEMORY);
    }
    if !text.contains("\n! ") {
        let last = text.lines().map(str::trim).rfind(|line| !line.is_empty()).unwrap_or("nothing");
        text = if crash { text + CRASH } else { format!("{text}\n! The PDF could not be made: {last}\n") };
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

/// BibTeX and Biber cannot open every file: accents are a problem on Windows, and characters such as
/// `$` everywhere. This makes a folder in which everything they need has a simple name, and the
/// document is called `b`. Returns the folder, and the real names of the .bib files.
fn plain_names(project: &Path, out_dir: &Path, job: &str, biber: bool) -> Option<(PathBuf, Vec<String>)> {
    let folder = out_dir.with_extension("bibliography");
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).ok()?;
    let mut names: Vec<String> = Vec::new();
    // Files that are not in the project come with TeX, or are missing, which the tools will say.
    let mut simple = |name: &str| {
        let known = names.iter().position(|n| n == name);
        let number = known.unwrap_or(names.len());
        if known.is_none() {
            patiently(|| fs::copy(project.join(name), folder.join(format!("b{number}.bib")))).ok()?;
            names.push(name.to_owned());
        }
        Some(format!("b{number}"))
    };
    if biber {
        let bytes = fs::read(out_dir.join(format!("{job}.bcf"))).ok()?;
        let control = String::from_utf8_lossy(&bytes);
        let (mut text, mut rest) = (String::new(), &*control);
        while let Some(at) = rest.find("<bcf:datasource") {
            let start = at + rest[at..].find('>')? + 1;
            let end = start + rest[start..].find('<')?;
            let name = &rest[start..end];
            text += &rest[..start];
            match simple(name).or_else(|| simple(&name.replace("&amp;", "&"))) {
                Some(simple) => text += &format!("{simple}.bib"),
                None => text += name,
            }
            rest = &rest[end..];
        }
        fs::write(folder.join("b.bcf"), text + rest).ok()?;
        return Some((folder, names));
    }
    let mut lines = Vec::new();
    bibtex_lines(out_dir, &format!("{job}.aux"), 0, &mut lines);
    let mut text = "\\relax\n".to_owned();
    for line in &lines {
        let Some(list) = line.strip_prefix("\\bibdata{").and_then(|l| l.strip_suffix('}')) else {
            text += &format!("{line}\n");
            continue;
        };
        let files = list.split(',').map(|name| {
            let name = name.trim().trim_matches('"');
            let file = if name.ends_with(".bib") { name.to_owned() } else { format!("{name}.bib") };
            simple(&file).unwrap_or_else(|| name.to_owned())
        });
        text += &format!("\\bibdata{{{}}}\n", files.collect::<Vec<_>>().join(","));
    }
    for item in crate::project::list_tree(project).iter().filter(|i| i.rel.ends_with(".bst")) {
        let name = Path::new(&item.rel).file_name()?;
        let _ = fs::copy(project.join(&item.rel), folder.join(name));
    }
    fs::write(folder.join("b.aux"), text).ok()?;
    Some((folder, names))
}

/// Everything BibTeX reads from the notes of the document, also from those of its chapters.
fn bibtex_lines(out_dir: &Path, name: &str, depth: usize, lines: &mut Vec<String>) {
    let aux = fs::read(out_dir.join(name)).unwrap_or_default();
    for line in String::from_utf8_lossy(&aux).lines() {
        match line.strip_prefix("\\@input{").and_then(|l| l.strip_suffix('}')) {
            Some(inner) if depth < 5 => bibtex_lines(out_dir, inner.trim_matches('"'), depth + 1, lines),
            _ if ["\\citation{", "\\bibstyle{", "\\bibdata{"].iter().any(|c| line.starts_with(c)) => lines.push(line.to_owned()),
            _ => {}
        }
    }
}

/// Runs BibTeX or Biber when the first pass shows that the document needs it.
/// Returns the tool's output, or None if the document has no bibliography.
fn run_bibliography(texbin: &Path, project: &Path, out_dir: &Path, job: &str, stop: &Stop) -> Option<String> {
    let tool = if out_dir.join(format!("{job}.bcf")).is_file() {
        "biber"
    } else {
        let aux = fs::read(out_dir.join(format!("{job}.aux"))).ok()?;
        if !String::from_utf8_lossy(&aux).contains("\\bibdata{") {
            return None;
        }
        "bibtex"
    };
    // For files with only a part of their path. A trailing separator keeps the default search path.
    let sep = if cfg!(windows) { ";" } else { ":" };
    let mut search = project.as_os_str().to_owned();
    search.push(sep);
    let program = texbin.join(format!("{tool}{}", std::env::consts::EXE_SUFFIX));
    let log_path = out_dir.join("__bib.log");
    // Not in the output folder, also because Biber starts kpsewhich, and the document chooses the
    // names of the files that it writes there.
    let Some((folder, names)) = plain_names(project, out_dir, job, tool == "biber") else {
        return Some(format!("\nCould not run {tool}, because its files could not be written.\n"));
    };
    let outcome = File::create(&log_path).and_then(|out| {
        let err = out.try_clone()?;
        let mut child = tex_command(&program, texbin)
            .arg("b")
            .current_dir(&folder)
            .env("BIBINPUTS", &search)
            .env("BSTINPUTS", &search)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .spawn()?;
        Ok(wait_or_stop(&mut child, None, stop))
    });
    let mut log = format!("\n--- {tool} ---\n");
    log.push_str(&read_lossy(&log_path));
    for kind in ["bbl", "blg"] {
        let _ = fs::copy(folder.join(format!("b.{kind}")), out_dir.join(format!("{job}.{kind}")));
    }
    let _ = fs::remove_dir_all(folder);
    for (i, name) in names.iter().enumerate().rev() {
        log = log.replace(&format!("b{i}.bib"), name);
    }
    // BibTeX stops there without a clear word.
    for item in crate::project::list_tree(project).iter().filter(|i| tool == "bibtex" && i.rel.ends_with(".bib")) {
        if log.contains(&item.rel) && File::open(project.join(&item.rel)).is_err() {
            log.push_str(&format!("\nI couldn't open database file {}\n", item.rel));
        }
    }
    match outcome {
        Ok((_, true)) => log.push_str(&format!("\n{tool} timed out.\n")),
        Ok(_) => {}
        Err(e) => log.push_str(&not_started(if tool == "biber" { "Biber" } else { "BibTeX" }, &e)),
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
    wait_or_stop(child, None, &Stop::default())
}

/// The same, but also stops the child when asked to, or if it writes too much into the folder.
fn wait_or_stop(child: &mut Child, folder: Option<&Path>, stop: &Stop) -> (Option<i32>, bool) {
    let start = Instant::now();
    let mut looked = start;
    loop {
        let full = looked.elapsed() > Duration::from_millis(500) && {
            looked = Instant::now();
            folder.is_some_and(too_much)
        };
        match child.try_wait() {
            Ok(Some(status)) => return (status.code(), false),
            Ok(None) if full || start.elapsed() > TIMEOUT || stop.requested() => {
                let _ = child.kill();
                let _ = child.wait();
                return (None, !stop.requested());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => return (None, false),
        }
    }
}

/// Starts a line of the log about this computer, not about the document.
pub const OWN: &str = "! rustyteX: ";

const CRASH: &str = "\n! rustyteX: LaTeX crashed. Try again, or undo your last change.\n";

/// Whether the system ended the program. Windows has large negative codes for that, others have none.
fn crashed(code: Option<i32>) -> bool {
    code.is_none_or(|code| code < -1)
}

/// Whether a program of TeX ended because the computer had no memory for it.
pub fn no_memory(log: &str) -> bool {
    log.contains("fatal: memory exhausted (") || log.contains("Out of memory - asked for ")
}

const NO_MEMORY: &str = "\n! rustyteX: LaTeX could not run, because there is not enough memory. Close other programs, then try again.\n";

fn not_started(program: &str, e: &io::Error) -> String {
    // Not a program, for another system, or without its libraries.
    const DAMAGED: &[i32] = if cfg!(windows) { &[126, 127, 193, 216, 14001] } else { &[8] };
    let why = match e.kind() {
        ErrorKind::NotFound => "a part of it is missing. Install rustyteX again".to_owned(),
        ErrorKind::PermissionDenied => "the system blocks it. Allow it in your virus scanner, then try again".to_owned(),
        _ if e.raw_os_error().is_some_and(|code| DAMAGED.contains(&code)) => "it is damaged. Install rustyteX again".to_owned(),
        _ => reason(e),
    };
    format!("\n{OWN}{program} could not be started, because {why}.\n")
}

/// Why nothing can be saved in the folder, which TeX does not always say.
fn no_room(folder: &Path) -> Option<String> {
    let file = folder.join("__room");
    let result = fs::write(&file, vec![0; 1 << 20]);
    let _ = fs::remove_file(file);
    result.err().map(|e| format!("{OWN}LaTeX could not save its files, because {}.\n", reason(&e)))
}

/// Runs a TeX program to its end. Returns its exit code, its output and whether it timed out.
pub fn run_tex(mut command: Command, log_path: &Path, stop: &Stop) -> (Option<i32>, String, bool) {
    let start = || {
        let out = File::create(log_path)?;
        let err = out.try_clone()?;
        // Otherwise TeX breaks messages in the middle of file names.
        command.env("max_print_line", "10000").stdin(Stdio::null()).stdout(out).stderr(err).spawn()
    };
    let mut child = match { start }() {
        Ok(c) => c,
        Err(e) => return (None, not_started("LaTeX", &e), false),
    };
    let (code, timed_out) = wait_or_stop(&mut child, log_path.parent(), stop);
    let mut log = read_lossy(log_path);
    if timed_out {
        log.push_str("\n! Compilation was stopped, because it took too long or wrote too much. Look for a loop that never ends.\n");
    } else if !stop.requested() && no_memory(&log) {
        log.push_str(NO_MEMORY);
    } else if !stop.requested() && crashed(code) {
        log.push_str(CRASH);
    }
    (code, log, timed_out)
}

#[derive(Default)]
pub struct How<'a> {
    /// The folder of a saved preamble.
    pub format: Option<&'a Path>,
    /// Others can change the document, so it must not start programs.
    pub shared: bool,
    /// Go on after mistakes, to show as much of the document as possible.
    pub partial: bool,
}

pub fn run_xelatex(
    texbin: &Path,
    project: &Path,
    out_dir: &Path,
    root_rel: &Path,
    log_path: &Path,
    how: &How,
    stop: &Stop,
) -> (Option<i32>, String, bool) {
    let mut command = tex_command(&texbin.join(xelatex_name()), texbin);
    command.args([
        // The PDF is written once, after the last run.
        "-no-pdf",
        "-interaction=nonstopmode",
        "-file-line-error",
        // A negative value writes the data uncompressed.
        "-synctex=-1",
        &format!("-output-directory={}", out_dir.display()),
    ]);
    command.args((!how.partial).then_some("-halt-on-error")).args(how.shared.then_some("-no-shell-escape"));
    if let Some(folder) = how.format {
        command.arg(format!("-fmt={}", crate::preamble::FORMAT)).env("TEXFORMATS", folder.display().to_string().replace('\\', "/"));
    }
    command.arg(root_rel).current_dir(project);
    run_tex(command, log_path, stop)
}

pub fn mirror_dirs(project: &Path, out_dir: &Path, rel: &Path, depth: usize) {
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
    /// The document that the folder is for.
    document: Option<(PathBuf, PathBuf)>,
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
    /// After a mistake, make a PDF of the rest of the document.
    pub partial: bool,
    /// Lets XeTeX start after the preamble.
    preamble: Option<Preamble>,
    /// The last complete document, for compiling only a chapter of it.
    base: Option<Arc<Base>>,
    /// The chapter that is compiled while the complete document is, too.
    drafting: Option<JoinHandle<Drafted>>,
    /// Drafts did not work for this document.
    no_drafts: bool,
    /// How often a draft failed that the complete document did not agree with.
    failed_drafts: (bool, u32),
    /// Where the folders of all documents are, if they are kept.
    home: Option<PathBuf>,
    place: Option<Place>,
    /// Gets the pages of the first of several runs, which do not have all numbers yet.
    pub early: Option<Early>,
}

pub type Early = Box<dyn FnOnce(Vec<u8>, Option<SyncTex>) + Send>;

/// What comes back from the thread that compiled a chapter. The pictures were lent to it.
struct Drafted {
    pictures: Pictures,
    end: DraftEnd,
}

enum DraftEnd {
    Shown,
    Stopped,
    Failed,
    /// Something in the other chapters changes how this one looks.
    Unusable,
}

/// Next to the folder of the last compilation: what the last successful one made.
const LAST: [&str; 3] = ["last.pdf", "last.synctex", "last.parts"];

impl BuildFolder {
    pub fn new() -> Self {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let name = format!("rustytex-build-{}-{count}-{stamp}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let pictures = crate::pictures::Pictures::new(path.with_extension("pictures"));
        Self {
            path,
            document: None,
            made_for: None,
            bibliography: None,
            pictures,
            plain_pictures: false,
            shared: false,
            partial: false,
            preamble: None,
            base: None,
            drafting: None,
            no_drafts: false,
            failed_drafts: (false, 0),
            home: None,
            place: None,
            early: None,
        }
    }

    /// Keeps the results for the next start of the program.
    pub fn lasting(home: PathBuf) -> Self {
        let mut new = Self::new();
        new.home = Some(home);
        new
    }

    /// Goes to the folder of a document. Returns its pages from the last time.
    pub fn open(&mut self, project: &Path, root: &Path) -> Option<(Document, SyncTex)> {
        let document = Some((project.to_owned(), root.to_owned()));
        if self.document == document {
            return None;
        }
        let Some(home) = self.home.clone() else {
            self.clear();
            self.document = document;
            return None;
        };
        // Everything about the document before is forgotten, but its files stay.
        let mut new = Self::lasting(home);
        (new.shared, new.partial, new.plain_pictures) = (self.shared, self.partial, self.plain_pictures);
        new.early = self.early.take();
        new.document = document;
        // Before the new place is taken, which can be the same.
        *self = new;
        self.place = Place::of(self.home.as_ref()?, project, root);
        let place = self.place.as_ref()?;
        self.path = place.folder.join("out");
        self.pictures = Pictures::new(self.path.with_extension("pictures"));
        self.pictures.keep = true;
        let rows = place.load(project, root);
        if rows.as_ref().and_then(|rows| self.restore(rows, project)).is_none() {
            // Nothing there, or something from another version.
            self.clear();
            let _ = fs::remove_dir_all(self.path.with_extension("pictures"));
            return None;
        }
        self.made_for = self.document.clone();
        self.base.as_ref().map(|b| (b.document.clone(), SyncTex::clone(&b.sync)))
    }

    fn save(&self) {
        let (Some(place), Some((project, root))) = (&self.place, &self.made_for) else {
            return;
        };
        let mut rows = self.pictures.rows();
        if let Some(base) = &self.base {
            rows.push(vec!["took".to_owned(), base.took.to_string()]);
            for (file, stamp) in &base.files {
                let [len, time] = kept::stamp(Some(*stamp));
                rows.push(vec!["file".to_owned(), file.clone(), len, time]);
            }
        }
        rows.extend(self.preamble.iter().flat_map(Preamble::rows));
        place.save(project, root, rows);
    }

    fn restore(&mut self, rows: &[Row], project: &Path) -> Option<()> {
        let mut files = chapters::Files::new();
        let mut took = 0;
        for row in rows {
            match row.iter().map(String::as_str).collect::<Vec<_>>()[..] {
                ["took", ms] => took = ms.parse().ok()?,
                ["file", name, len, time] => {
                    files.insert(name.to_owned(), kept::read_stamp(len, time)?);
                }
                ref row => self.pictures.restore(row),
            }
        }
        self.preamble = Preamble::restore(rows, &self.preamble_folder());
        let [pdf, sync, record] = LAST.map(|name| self.path.with_file_name(name));
        let document = Document::open(fs::read(pdf).ok()?).ok()?;
        let sync = SyncTex::parse(&String::from_utf8_lossy(&fs::read(sync).ok()?), project);
        self.base = Some(Arc::new(Base { document, sync: Arc::new(sync), files, record: fs::read_to_string(record).ok(), took }));
        self.bibliography = fs::read(self.path.with_file_name("last.bib")).ok();
        Some(())
    }

    pub fn clear(&mut self) {
        if let Some(place) = &self.place {
            place.forget();
        }
        let _ = fs::remove_dir_all(&self.path);
        let _ = fs::remove_dir_all(self.preamble_folder());
        let _ = fs::remove_dir_all(chapters::folder(&self.path));
        self.base = None;
        self.no_drafts = false;
        self.made_for = None;
        self.bibliography = None;
        self.preamble = None;
    }

    fn preamble_folder(&self) -> PathBuf {
        self.path.with_extension("preamble")
    }

    /// Makes the next compilations of the same document faster. Takes about as long as compiling.
    pub fn prepare(&mut self, project: &Path, root: &Path, texbin: &Path, stop: &Stop) {
        if self.made_for.as_ref().is_some_and(|(p, r)| p == project && r == root) {
            self.preamble = Preamble::prepare(self.preamble.take(), &self.preamble_folder(), &self.path, project, root, texbin, stop);
            let usable = self.preamble.as_ref().is_some_and(|p| p.format(project, root, texbin).is_some());
            if let Some(base) = self.base.as_mut().and_then(Arc::get_mut).filter(|b| usable && b.record.is_none()) {
                // The run that checked the saved preamble gave the same pages.
                base.record = fs::read_to_string(self.path.with_extension("preamble").join(chapters::RECORD)).ok();
                self.keep_record();
            }
            self.save();
        }
    }

    /// Keeps the pages of a complete compilation. `files` are from before it began.
    pub fn remember(&mut self, document: Document, sync: Option<&SyncTex>, files: chapters::Files, took: u128) {
        let record = fs::read_to_string(self.path.join(chapters::RECORD)).ok();
        if self.failed_drafts.0 {
            // The draft failed although there is no mistake. Twice is not by chance.
            self.failed_drafts = (false, self.failed_drafts.1 + 1);
            self.no_drafts |= self.failed_drafts.1 > 1;
        }
        self.base = sync.map(|sync| Arc::new(Base { document, sync: Arc::new(sync.clone()), files, record, took }));
        let (Some(place), Some(_), Some((_, root))) = (&self.place, &self.base, &self.made_for) else {
            return;
        };
        place.forget();
        let job = root.file_stem().unwrap_or_default().to_string_lossy();
        // They were just made, and moving them takes no time, however long the document is.
        let take = |kind: &str, name: &str| {
            let (from, to) = (self.path.join(format!("{job}.{kind}")), self.path.with_file_name(name));
            fs::rename(&from, &to).or_else(|_| fs::copy(&from, &to).map(|_| ()))
        };
        let bibliography = self.bibliography.as_deref().unwrap_or_default();
        let written = take("pdf", LAST[0])
            .and_then(|()| take("synctex", LAST[1]))
            .and_then(|()| fs::write(self.path.with_file_name("last.bib"), bibliography));
        self.keep_record();
        if written.is_ok() {
            self.save();
        }
    }

    fn keep_record(&self) {
        let record = self.base.as_ref().and_then(|b| b.record.as_ref()).filter(|_| self.place.is_some());
        let path = self.path.with_file_name(LAST[2]);
        let _ = match record {
            Some(record) => fs::write(path, record),
            None => fs::remove_file(path),
        };
    }

    /// Compiles only the chapter that changed, in the background, and shows the document with it.
    /// None if that is not possible, or not worth it. The complete document can be compiled at the
    /// same time. `files` are those of the project as they are now.
    pub fn begin_draft(
        &mut self,
        project: &Path,
        root: &Path,
        files: &chapters::Files,
        texbin: &Path,
        stop: &Stop,
        show: impl FnOnce(Document, SyncTex) + Send + 'static,
    ) -> Option<()> {
        const FAST: u128 = 500;
        if self.no_drafts || self.made_for.as_ref() != Some(&(project.to_owned(), root.to_owned())) || program_in(project).is_some() {
            return None;
        }
        let base = self.base.clone().filter(|b| b.took > FAST)?;
        let plan = base.plan(files)?;
        let format = self.preamble.as_ref()?.format(project, root, texbin)?;
        let folder = chapters::folder(&self.path);
        fs::create_dir_all(&folder).ok()?;
        mirror_dirs(project, &folder, Path::new(""), 0);
        crate::preamble::copy_notes(&folder, &self.path)?;
        fs::write(folder.join(chapters::DRAFT), &plan.code).ok()?;
        let job = root.file_stem()?.to_string_lossy().into_owned();
        let relative = PathBuf::from(root.strip_prefix(project).ok()?.to_string_lossy().replace('\\', "/"));
        let (project, texbin, stop) = (project.to_owned(), texbin.to_owned(), stop.clone());
        let (shared, plain) = (self.shared, self.plain_pictures);
        let mut pictures = std::mem::take(&mut self.pictures);
        let work = move |pictures: &mut Pictures| {
            let how = How { format: Some(&format), shared, partial: false };
            let (code, _, _) = run_xelatex(&texbin, &project, &folder, &relative, &folder.join("__run.log"), &how, &stop);
            if stop.requested() {
                return Err(DraftEnd::Stopped);
            }
            if code != Some(0) {
                return Err(DraftEnd::Failed);
            }
            let record = fs::read_to_string(folder.join(chapters::RECORD)).map_err(|_| DraftEnd::Stopped)?;
            let skipped = plan.skipped(&record).ok_or(DraftEnd::Unusable)?;
            let made = write_pdf(&texbin, &project, &folder, &job, (!plain).then_some(pictures), skipped).ok();
            let pages =
                made.and_then(|_| result_files(&folder, &job, &project)).and_then(|(pdf, sync)| Some((Document::open(pdf).ok()?, sync)));
            let (pages, sync) = pages.ok_or(DraftEnd::Stopped)?;
            Ok(base.with(&plan, pages, sync, skipped))
        };
        self.drafting = Some(std::thread::spawn(move || {
            let end = match work(&mut pictures) {
                Ok((document, sync)) => {
                    show(document, sync);
                    DraftEnd::Shown
                }
                Err(end) => end,
            };
            Drafted { pictures, end }
        }));
        Some(())
    }

    /// Waits for the chapter, which takes less time than the document, and takes the pictures back.
    fn finish_draft(&mut self) {
        let Some(drafting) = self.drafting.take() else {
            return;
        };
        match drafting.join() {
            Ok(Drafted { pictures, end }) => {
                self.pictures = pictures;
                self.failed_drafts.0 = matches!(end, DraftEnd::Failed);
                self.no_drafts |= matches!(end, DraftEnd::Unusable);
            }
            Err(_) => {
                self.pictures = Pictures::new(self.path.with_extension("pictures"));
                self.pictures.keep = self.place.is_some();
                self.no_drafts = true;
            }
        }
    }

    /// The document with only the changed chapter compiled again.
    #[cfg(test)]
    fn draft(&mut self, project: &Path, root: &Path, texbin: &Path, stop: &Stop) -> Option<(Document, SyncTex)> {
        let (to, from) = std::sync::mpsc::channel();
        self.begin_draft(project, root, &chapters::files(project), texbin, stop, move |document, sync| {
            let _ = to.send((document, sync));
        })?;
        self.finish_draft();
        from.try_recv().ok()
    }
}

impl Drop for BuildFolder {
    fn drop(&mut self) {
        if self.place.is_none() {
            self.clear();
        }
    }
}

/// The files that LaTeX writes in one run and reads in the next.
type Notes = std::collections::BTreeMap<PathBuf, Vec<u8>>;

pub fn notes(folder: &Path) -> Notes {
    // Everything else is output that no later run reads.
    const OUTPUT: [&str; 8] = ["fmt", "pdf", "log", "synctex", "xdv", "blg", "gz", "fls"];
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
    compile_in(&mut BuildFolder::new(), project, root, texbin, &Stop::default())
}

/// Compiles the project in `project` with `root` as the main file. Output goes to `folder`
/// so the user's project folder stays clean.
pub fn compile_in(folder: &mut BuildFolder, project: &Path, root: &Path, texbin: &Path, stop: &Stop) -> CompileResult {
    let started = Instant::now();
    let document = Some((project.to_owned(), root.to_owned()));
    folder.open(project, root);
    if let Some(place) = &folder.place {
        // The notes change now. If the program ends before it is done, they are of no use.
        place.forget();
    }
    let known = folder.made_for.is_some();
    let format = folder.preamble.as_ref().and_then(|p| p.format(project, root, texbin));
    let mut result = compile_once(folder, known, project, root, texbin, format.as_deref(), stop);
    if format.is_some() && !result.ok && !stop.requested() {
        // Only a normal run can say what is wrong with the document.
        result = compile_once(folder, known, project, root, texbin, None, stop);
        if let Some(preamble) = folder.preamble.as_mut().filter(|_| result.ok) {
            preamble.refuse();
        }
    }
    if known && !result.ok && !stop.requested() && blames_notes(&result.log) {
        folder.clear();
        result = compile_once(folder, false, project, root, texbin, None, stop);
    }
    let moment = |log: &str| no_memory(log) || log.lines().any(|line| crate::help::refused(line).is_some());
    if !result.ok && !stop.requested() && moment(&result.log) {
        // Another program had a file open, such as a virus scanner, or needed all memory. Mostly that is
        // only for a moment, and the chapter is not compiled at the same time any more.
        std::thread::sleep(Duration::from_millis(400));
        if !known {
            folder.clear();
        }
        result = compile_once(folder, known, project, root, texbin, None, stop);
    }
    if !result.ok && !stop.requested() && result.passes > 0 {
        result.log.insert_str(0, &no_room(&folder.path).unwrap_or_default());
    }
    folder.finish_draft();
    if result.ok {
        folder.made_for = document;
    } else if folder.made_for.is_none() {
        folder.clear();
    }
    if !result.ok && folder.made_for.is_some() {
        // The notes are the old ones again.
        folder.save();
    }
    result.elapsed_ms = started.elapsed().as_millis();
    result
}

/// `known` means that the folder has the notes of a successful compilation.
fn compile_once(
    folder: &mut BuildFolder,
    known: bool,
    project: &Path,
    root: &Path,
    texbin: &Path,
    format: Option<&Path>,
    stop: &Stop,
) -> CompileResult {
    let out_dir = folder.path.clone();
    let out_dir = out_dir.as_path();
    let fail =
        |status: i32, log: String, passes: u32| CompileResult { ok: false, status, passes, log, pdf: None, sync: None, elapsed_ms: 0 };
    let Ok(root_rel) = root.strip_prefix(project) else {
        return fail(-2, "Root file is not inside the project folder.".into(), 0);
    };
    if !project.is_dir() {
        let log = format!("{OWN}The project folder is not there any more. It was moved or renamed, or its drive is not connected.\n");
        return fail(-2, log, 0);
    }
    if let Some(name) = program_in(project) {
        let log = format!(
            "! The project folder contains the program {name}, which LaTeX could start by mistake.\n\
             If you do not know where it comes from, delete it. Otherwise move it into a subfolder, then recompile.\n"
        );
        return fail(-2, log, 0);
    }
    let root_rel = PathBuf::from(root_rel.to_string_lossy().replace('\\', "/"));
    if let Err(e) = fs::create_dir_all(out_dir) {
        return fail(-1, format!("{OWN}LaTeX could not save its files, because {}.\n", reason(&e)), 0);
    }
    // Mirror the project folder structure in the output directory so \include and
    // \includegraphics subfolders can write their auxiliary files.
    mirror_dirs(project, out_dir, Path::new(""), 0);
    // Outside the folder's notes, because it changes in every run.
    let log_path = out_dir.join("__run.log");
    let _ = fs::remove_file(out_dir.join(chapters::RECORD));
    let job = root_rel.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let bib_record = out_dir.join("__bib.log");
    let first = if known { notes(out_dir) } else { Notes::new() };
    let mut before = first.clone();
    let mut bib_input = folder.bibliography.clone();
    let mut passes = 0;
    let mut last_log = String::new();
    let mut last_status = -1;
    let mut early: Option<JoinHandle<Pictures>> = None;
    let mut success = false;
    let mut bib_log = known.then(|| read_lossy(&bib_record)).filter(|l| !l.is_empty()).map(|l| format!("\n--- bibliography ---\n{l}"));
    for pass in 1..=MAX_PASSES {
        passes = pass;
        let how = How { format, shared: folder.shared, partial: folder.partial && format.is_none() };
        let (code, log, timed_out) = run_xelatex(texbin, project, out_dir, &root_rel, &log_path, &how, stop);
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
            if let Some(log) = run_bibliography(texbin, project, out_dir, &job, stop) {
                if log.contains(OWN) {
                    // It did not run, so it has to next time.
                    bib_input = None;
                }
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
        if let Some(show) = folder.early.take().filter(|_| !known && !stop.requested()) {
            early = show_early(folder, texbin, project, &job, show);
        }
    }
    folder.early = None;
    folder.finish_draft();
    if let Some(early) = early {
        folder.pictures = early.join().unwrap_or_else(|_| Pictures::new(folder.path.with_extension("pictures")));
        folder.pictures.keep = folder.place.is_some();
    }
    if stop.requested() {
        last_log.push_str("\nCompilation stopped.\n");
        success = false;
    }
    if success {
        let _ = fs::remove_file(out_dir.join(format!("{job}.pdf")));
        let pictures = (!folder.plain_pictures).then_some(&mut folder.pictures);
        let made = write_pdf(texbin, project, out_dir, &job, pictures, 0);
        if made.is_err() {
            last_status = -1;
            success = false;
        }
        last_log.push_str(&made.unwrap_or_else(|reason| reason));
    }
    // Pages that exist although something is wrong. They do not have the final references.
    let partial = !success && folder.partial && !stop.requested() && last_log.contains("Output written on");
    let pages = (partial && write_pdf(texbin, project, out_dir, &job, (!folder.plain_pictures).then_some(&mut folder.pictures), 0).is_ok())
        .then(|| result_files(out_dir, &job, project))
        .flatten();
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
        let (pdf, sync) = pages.map_or((None, None), |(pdf, sync)| (Some(pdf), sync));
        return CompileResult { pdf, sync, ..fail(last_status, last_log, passes) };
    }
    folder.bibliography = bib_input;
    match result_files(out_dir, &job, project) {
        Some((pdf, sync)) => CompileResult { ok: true, status: 0, passes, log: last_log, pdf: Some(pdf), sync, elapsed_ms: 0 },
        None => fail(-1, format!("{last_log}\n{OWN}The PDF is not complete. Try again.\n"), passes),
    }
}

/// Makes a PDF of the pages so far, while LaTeX goes on with the next run.
fn show_early(folder: &mut BuildFolder, texbin: &Path, project: &Path, job: &str, show: Early) -> Option<JoinHandle<Pictures>> {
    let own = folder.path.with_extension("early");
    fs::create_dir_all(&own).ok()?;
    for kind in ["xdv", "synctex"] {
        fs::copy(folder.path.join(format!("{job}.{kind}")), own.join(format!("{job}.{kind}"))).ok()?;
    }
    let (texbin, project, job, plain) = (texbin.to_owned(), project.to_owned(), job.to_owned(), folder.plain_pictures);
    let mut pictures = std::mem::take(&mut folder.pictures);
    Some(std::thread::spawn(move || {
        if write_pdf(&texbin, &project, &own, &job, (!plain).then_some(&mut pictures), 0).is_ok() {
            if let Some((pdf, sync)) = result_files(&own, &job, &project) {
                show(pdf, sync);
            }
        }
        let _ = fs::remove_dir_all(&own);
        pictures
    }))
}

/// The PDF, and what connects it to the source.
fn result_files(out_dir: &Path, job: &str, project: &Path) -> Option<(Vec<u8>, Option<SyncTex>)> {
    // XeTeX writes <job>.pdf to the top of the output folder even if the root is in a subfolder.
    let pdf = patiently(|| fs::read(out_dir.join(format!("{job}.pdf")))).ok()?;
    // Without room on the disk, the end is missing, and xdvipdfmx does not notice.
    pdf.trim_ascii_end().ends_with(b"%%EOF").then_some(())?;
    let data = fs::read(out_dir.join(format!("{job}.synctex"))).ok();
    Some((pdf, data.map(|data| SyncTex::parse(&String::from_utf8_lossy(&data), project))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn four_at_a_time<T: Sync>(items: &[T], work: impl Fn(&T) + Sync) {
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    while let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) {
                        work(item);
                    }
                });
            }
        });
    }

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
    fn says_why_latex_cannot_run() {
        let base = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-cannot");
        let (project, tex) = (base.join("project"), base.join("tex"));
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&tex).unwrap();
        fs::write(project.join("main.tex"), "\\documentclass{article}\\begin{document}x\\end{document}").unwrap();
        let problem = || {
            let result = compile_project(&project, &project.join("main.tex"), &tex);
            assert!(!result.ok);
            let found = crate::help::problems(&result.log, &project, "main.tex");
            assert_eq!(found.len(), 1, "{}", result.log);
            (found[0].title.clone(), found[0].advice.clone())
        };
        assert_eq!(problem(), ("LaTeX could not be started, because a part of it is missing".into(), "Install rustyteX again.".into()));
        let program = tex.join(format!("xelatex{}", std::env::consts::EXE_SUFFIX));
        fs::write(&program, "\0not a program").unwrap();
        // Without the permission to run it, Linux does not look at what it is.
        let expected = if cfg!(windows) { "it is damaged" } else { "the system blocks it" };
        assert_eq!(problem().0, format!("LaTeX could not be started, because {expected}"));
        let damaged = io::Error::from_raw_os_error(if cfg!(windows) { 193 } else { 8 });
        assert!(not_started("Biber", &damaged).contains("Biber could not be started, because it is damaged. Install"));
        // A folder that is not there any more has no room either.
        assert!(no_room(&base).is_none() && !base.join("__room").exists());
        assert!(no_room(&base.join("gone")).unwrap().contains("LaTeX could not save its files"));
        #[cfg(target_os = "linux")]
        {
            std::os::unix::fs::symlink("/dev/full", base.join("__room")).unwrap();
            assert!(no_room(&base).unwrap().contains("the disk is full. Make some room"));
        }
        // The end of a PDF is missing if the disk was full.
        fs::write(base.join("a.pdf"), "%PDF-1.5\nhalf of it").unwrap();
        assert!(result_files(&base, "a", &project).is_none());
        fs::write(base.join("a.pdf"), "%PDF-1.5\nall of it\n%%EOF\n").unwrap();
        assert!(result_files(&base, "a", &project).is_some());
        assert!(crashed(None) && crashed(Some(-1_073_741_819)) && !crashed(Some(1)) && !crashed(Some(0)));
        // The project was renamed while it is open.
        fs::rename(&project, base.join("new name")).unwrap();
        assert_eq!(problem().0, "The project folder is not there any more");
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    #[cfg(windows)]
    fn a_file_in_use_for_a_moment_is_no_problem() {
        use std::os::windows::fs::OpenOptionsExt;
        let Some(texbin) = find_texbin() else {
            return;
        };
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-moment");
        fs::create_dir_all(&dir).unwrap();
        let (main, part) = (dir.join("main.tex"), dir.join("part.tex"));
        fs::write(&main, "\\documentclass{article}\\begin{document}\\input{part}\\end{document}").unwrap();
        fs::write(&part, "Hello").unwrap();
        let mut folder = BuildFolder::new();
        let log = folder.path.join("__run.log");
        let user = fs::OpenOptions::new().read(true).share_mode(0).open(&part).unwrap();
        // Ends when LaTeX has met the closed file once.
        let scanner = std::thread::spawn(move || {
            let started = Instant::now();
            while !read_lossy(&log).contains("Permission denied") && started.elapsed() < TIMEOUT {
                std::thread::sleep(Duration::from_millis(5));
            }
            drop(user);
        });
        let result = compile_in(&mut folder, &dir, &main, &texbin, &Stop::default());
        scanner.join().unwrap();
        assert!(result.ok, "{}", result.log);
        let _ = fs::remove_dir_all(dir);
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
        let bib = |title: &str| {
            fs::write(dir.join("refs.bib"), format!("@book{{k, title={{{title}}}, author={{A B}}, year=2000, publisher={{P}}}}")).unwrap()
        };
        let mut folder = BuildFolder::new();
        let mut compile = || compile_in(&mut folder, &dir, &main, &texbin, &Stop::default());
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
        fs::write(dir.join("chapitre/part.tex"), r"\chapter{Part}\section*{Section}Hello \label{x} Part \ref{x}.").unwrap();
        let root = dir.join("main.tex");
        let res = compile_project(&dir, &root, &texbin);
        let _ = fs::remove_dir_all(&dir);
        assert!(res.ok, "compile failed (status {}):\n{}", res.status, res.log);
        assert!(res.pdf.as_ref().is_some_and(|p| p.starts_with(b"%PDF")));
        assert!(res.passes >= 2, "expected rerun for toc/refs, got {} passes", res.passes);
    }

    /// Students keep their work in all kinds of folders.
    #[test]
    fn works_in_folders_with_unusual_names() {
        let Some(texbin) = find_texbin() else {
            return;
        };
        let base = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-names");
        let failed = Mutex::new(Vec::new());
        let names = ["Mémoire été", "تقرير", "a & b", "l'étude (1)", "50% #1", "a~b_c", "x, y; z=1", "$x^{2}", "日本", "-dash", "a.b.c"];
        four_at_a_time(&names, |name| {
            let dir = base.join(name);
            fs::create_dir_all(dir.join("Chapitres été")).unwrap();
            fs::create_dir_all(dir.join("mes images")).unwrap();
            image::RgbaImage::from_pixel(30, 20, image::Rgba([200, 30, 30, 120])).save(dir.join("mes images/schéma 1.png")).unwrap();
            fs::write(dir.join("Chapitres été/début.tex"), "\\section{One}\\cite{k}\n").unwrap();
            fs::write(dir.join("réfs.bib"), "@book{k, title={T}, author={A B}, year=2000, publisher={P}}").unwrap();
            let text = "\\documentclass{article}\n\\usepackage{graphicx}\n\\begin{document}\n\\tableofcontents\n\\include{Chapitres été/début}\n\\includegraphics{mes images/schéma 1.png}\n\\bibliographystyle{plain}\\bibliography{réfs}\n\\end{document}\n";
            let main = dir.join("Rapport final é.tex");
            fs::write(&main, text).unwrap();
            let mut folder = BuildFolder::new();
            let result = compile_in(&mut folder, &dir, &main, &texbin, &Stop::default());
            let found = crate::help::problems(&result.log, &dir, "Rapport final é.tex");
            if !result.ok || !found.is_empty() || folder.pictures.ready() != 1 {
                let log: Vec<&str> =
                    result.log.lines().filter(|l| l.contains("rror") || l.contains("arning") || l.starts_with('!')).take(4).collect();
                failed.lock().unwrap().push(format!("{name}: ok {}, {} pictures, {found:?}\n{log:#?}", result.ok, folder.pictures.ready()));
            }
        });
        let mut failed = failed.into_inner().unwrap();
        // Biber has other weak points than BibTeX. It does not come with every TeX.
        let program = format!("biber{}", std::env::consts::EXE_SUFFIX);
        for name in ["Mémoire été", "تقرير", "$x^{2}"].iter().filter(|_| texbin.join(&program).is_file()) {
            let dir = base.join(name);
            fs::write(dir.join("a & b.bib"), "@book{m, title={T}, author={C D}, year=2001, publisher={P}}").unwrap();
            let text = "\\documentclass{article}\n\\usepackage{biblatex}\n\\addbibresource{réfs.bib}\n\\addbibresource{a & b.bib}\n\\begin{document}\n\\cite{k,m}\n\\printbibliography\n\\end{document}\n";
            let main = dir.join("Thèse.tex");
            fs::write(&main, text).unwrap();
            let result = compile_in(&mut BuildFolder::new(), &dir, &main, &texbin, &Stop::default());
            let found = crate::help::problems(&result.log, &dir, "Thèse.tex");
            if !(result.log.contains("biblatex.sty' not found") || result.ok && found.is_empty() && result.log.contains("--- biber ---")) {
                failed.push(format!(
                    "{name} with Biber: ok {}, {found:?}\n{}",
                    result.ok,
                    result.log.split("--- bib").last().unwrap_or_default()
                ));
            }
        }
        let _ = fs::remove_dir_all(base);
        assert!(failed.is_empty(), "{}", failed.join("\n"));
    }

    #[test]
    fn shows_the_pages_around_a_mistake() {
        let Some(texbin) = find_texbin() else {
            return;
        };
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-partial");
        fs::create_dir_all(&dir).unwrap();
        let main = dir.join("main.tex");
        let text = |line: &str| {
            format!("\\documentclass{{article}}\n\\begin{{document}}\n\\section{{One}}\\label{{a}}\n{line}\nSee \\ref{{a}}.\n\\end{{document}}\n")
        };
        let mut folder = BuildFolder::new();
        fs::write(&main, text("Good")).unwrap();
        assert!(compile_in(&mut folder, &dir, &main, &texbin, &Stop::default()).ok);
        fs::write(&main, text("\\oops and R&D")).unwrap();
        let strict = compile_in(&mut folder, &dir, &main, &texbin, &Stop::default());
        assert!(!strict.ok && strict.pdf.is_none() && !strict.log.contains("Misplaced"));
        folder.partial = true;
        let partial = compile_in(&mut folder, &dir, &main, &texbin, &Stop::default());
        assert!(!partial.ok && partial.pdf.is_some() && partial.log.contains("Misplaced"), "{}", partial.log);
        fs::write(&main, text("Good again")).unwrap();
        let good = compile_in(&mut folder, &dir, &main, &texbin, &Stop::default());
        assert!(good.ok && good.passes == 1, "{}", good.passes);
        let _ = fs::remove_dir_all(dir);
    }

    /// Compiles normally, with a saved preamble, and with an error, for each kind of document.
    #[test]
    fn saved_preambles_give_the_same_result() {
        let Some(texbin) = find_texbin() else {
            eprintln!("skipping: no xelatex found");
            return;
        };
        let report = "\\documentclass[12pt]{report}\n\\usepackage[T1]{fontenc}\n\\usepackage{times,graphicx,hyperref}\n\\input{own}\n\\begin{document}\n\\chapter{One}\n\\own\n\\end{document}\n";
        let own = "\\newcommand\\own{First}\n";
        let color = "\\documentclass{article}\n\\usepackage{xcolor}\n\\color{red}\r\n\\begin{document}\r\nText\n\\end{document}\n";
        let writes = "\\documentclass{article}\n\\newwrite\\o\\immediate\\openout\\o=\\jobname.own\n\\begin{document}\nHi\\immediate\\write\\o{x}\n\\end{document}\n";
        let native = "\\documentclass{article}\n\\usepackage{fontspec}\\setmainfont{lmroman10-regular.otf}\n\\sbox0{x}\n\\begin{document}\nHi\n\\end{document}\n";
        type Document = (String, Vec<(String, String)>, Option<bool>);
        let mut documents: Vec<Document> =
            crate::project::Template::ALL.into_iter().map(|t| (t.label().to_owned(), t.files("Title"), None)).collect();
        for (name, text, used) in
            [("rapport é", report, true), ("color", color, true), ("writes", writes, false), ("native", native, false)]
        {
            documents.push((
                name.to_owned(),
                vec![("main.tex".to_owned(), text.to_owned()), ("own.tex".to_owned(), own.to_owned())],
                Some(used),
            ));
        }
        four_at_a_time(&documents, |(name, files, expected)| {
            let dir = std::env::temp_dir().join(format!("rustytex preamble {name} {}", std::process::id()));
            for (rel, text) in files {
                fs::create_dir_all(dir.join(rel).parent().unwrap()).unwrap();
                fs::write(dir.join(rel), text).unwrap();
            }
            // Files that are still changing are not trusted.
            std::thread::sleep(Duration::from_millis(50));
            let main = dir.join("main.tex");
            let stop = Stop::default();
            let mut folder = BuildFolder::new();
            let normal = compile_in(&mut folder, &dir, &main, &texbin, &stop);
            assert!(normal.ok, "{name}: {}", normal.log);
            let start = Instant::now();
            folder.prepare(&dir, &main, &texbin, &stop);
            let prepared = start.elapsed().as_millis();
            let used = |f: &BuildFolder| f.preamble.as_ref().is_some_and(|p| p.format(&dir, &main, &texbin).is_some());
            let saved = used(&folder);
            let reason = folder.preamble.as_ref().map_or(String::new(), |p| p.reason.clone());
            let reason = &reason[reason.floor_char_boundary(reason.len().saturating_sub(900))..];
            assert!(expected.is_none_or(|e| e == saved), "{name}: {saved} {reason}");
            let again = compile_in(&mut folder, &dir, &main, &texbin, &stop);
            println!(
                "{name}: saved {saved}, first {} ms, preparing {prepared} ms, again {} ms {reason}",
                normal.elapsed_ms, again.elapsed_ms
            );
            assert!(again.ok && again.passes == 1 && used(&folder) == saved, "{name}: {}", again.log);
            // Mistakes are reported in the right line, and what the preamble reads is noticed.
            if name.starts_with("rapport") {
                fs::write(&main, report.replace("\\own\n", "\\own\n\\nonsense\n")).unwrap();
                let broken = compile_in(&mut folder, &dir, &main, &texbin, &stop);
                assert!(!broken.ok && broken.log.contains("main.tex:8: Undefined control sequence"), "{}", broken.log);
                fs::write(&main, report).unwrap();
                assert!(compile_in(&mut folder, &dir, &main, &texbin, &stop).ok && used(&folder));
                // A new picture changes nothing for the preamble. But a package looks for the other file.
                fs::write(dir.join("photo.png"), "").unwrap();
                assert!(used(&folder));
                fs::write(dir.join("hyperref.cfg"), "").unwrap();
                assert!(!used(&folder));
                fs::remove_file(dir.join("hyperref.cfg")).unwrap();
                fs::write(dir.join("own.tex"), "\\newcommand\\own{Second one}\n").unwrap();
                assert!(!used(&folder));
                assert!(compile_in(&mut folder, &dir, &main, &texbin, &stop).ok);
                // A stopped compilation ends soon and keeps the notes.
                stop.request();
                assert!(!compile_in(&mut folder, &dir, &main, &texbin, &stop).ok);
                let after = compile_in(&mut folder, &dir, &main, &texbin, &Stop::default());
                assert!(after.ok && after.passes == 1);
            }
            let _ = fs::remove_dir_all(&dir);
        });
    }

    /// Set RUSTYTEX_DOCUMENT to a project folder to see how long its compilation takes.
    #[test]
    #[ignore]
    fn times_a_document() {
        let (Some(dir), Some(texbin)) = (std::env::var_os("RUSTYTEX_DOCUMENT").map(PathBuf::from), find_texbin()) else {
            return;
        };
        let (main, stop, mut folder) = (dir.join("main.tex"), Stop::default(), BuildFolder::new());
        for step in ["first", "again", "saved preamble", "saved preamble", "saved preamble"] {
            let result = compile_in(&mut folder, &dir, &main, &texbin, &stop);
            println!("{step}: {} ms, {} runs, ok {}", result.elapsed_ms, result.passes, result.ok);
            if step == "again" {
                let start = Instant::now();
                folder.prepare(&dir, &main, &texbin, &stop);
                let format = folder.preamble.as_ref().and_then(|p| p.format(&dir, &main, &texbin));
                println!("preparing: {:?}, usable {}", start.elapsed(), format.is_some());
            }
        }
    }

    /// Pages of a document as they look, for comparing.
    fn drawn(document: &Document) -> Vec<Vec<u8>> {
        (0..document.pages.len()).map(|page| document.image(page, 300).unwrap()).collect()
    }

    fn long_report() -> Vec<(String, String)> {
        let words = "Some words that fill the lines of a page in this report. ".repeat(12);
        let mut main = "\\documentclass{report}\n\\usepackage{fancyhdr,graphicx,amsmath}\n\\usepackage[colorlinks]{hyperref}\n\\pagestyle{fancy}\n\\begin{document}\n\
            \\pagenumbering{roman}\n\\input{front}\n\\tableofcontents\n\\clearpage\n\\pagenumbering{arabic}\n\\input{words}\n".to_owned();
        let mut files = vec![
            ("front.tex".to_owned(), "\\chapter*{Thanks}\nTo all.\n\\clearpage\n".to_owned()),
            ("words.tex".to_owned(), "\\newcommand{\\app}{The App}\n".to_owned()),
            ("part 3/deep.tex".to_owned(), "\\section{Deep}\nA nested file.\n".to_owned()),
        ];
        for i in 1..=7 {
            let mut text = format!("\\chapter{{Number {i}}}\\label{{c{i}}}\n");
            for k in 0..(i % 3 + 2) {
                text += &format!("\\section{{Part {k}}}\n\\app{{}} says: {words}\\footnote{{A note.}}\n\n{words}\nSee chapter~\\ref{{c{}}}.\n\\begin{{equation}}a^{k}=b\\end{{equation}}\n{words}\n\n{words}{words}\n\\begin{{figure}}[t]\\rule{{3cm}}{{2cm}}\\caption{{Black}}\\end{{figure}}\n", 8 - i);
            }
            if i == 3 {
                text += "\\input{part 3/deep}\n";
            }
            files.push((format!("c{i}.tex"), text));
            main += &if i == 5 { format!("\\include{{c{i}}}\n") } else { format!("\\input{{c{i}}}\n") };
        }
        // This one continues on the last page of chapter 7.
        files.push(("end.tex".to_owned(), "\\section{The end}\nLast words.\n\nReally.\n".to_owned()));
        main += "\\input{end}\n\\end{document}\n";
        files.push(("main.tex".to_owned(), main));
        files
    }

    /// Compiles, and keeps what is needed for drafts.
    fn complete(folder: &mut BuildFolder, dir: &Path, texbin: &Path) -> Document {
        let files = chapters::files(dir);
        let result = compile_in(folder, dir, &dir.join("main.tex"), texbin, &Stop::default());
        assert!(result.ok, "{}", result.log);
        let document = Document::open(result.pdf.unwrap()).unwrap();
        folder.remember(document.clone(), result.sync.as_ref(), files, 9999);
        document
    }

    #[test]
    fn a_chapter_alone_looks_like_in_the_document() {
        let Some(texbin) = find_texbin() else {
            return;
        };
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-chapters");
        fs::create_dir_all(dir.join("part 3")).unwrap();
        for (name, text) in long_report() {
            fs::write(dir.join(name), text).unwrap();
        }
        let (main, stop, mut folder) = (dir.join("main.tex"), Stop::default(), BuildFolder::new());
        let edit = |name: &str, old: &str, new: &str| {
            let text = fs::read_to_string(dir.join(name)).unwrap();
            assert!(text.contains(old));
            fs::write(dir.join(name), text.replacen(old, new, 1)).unwrap();
        };
        let before = complete(&mut folder, &dir, &texbin).pages.len();
        // Nothing to start from yet.
        edit("c1.tex", "Some words", "Other words");
        assert!(folder.draft(&dir, &main, &texbin, &stop).is_none());
        complete(&mut folder, &dir, &texbin);
        folder.prepare(&dir, &main, &texbin, &stop);
        assert!(folder.draft(&dir, &main, &texbin, &stop).is_none(), "nothing changed");
        for name in ["front.tex", "c1.tex", "c3.tex", "part 3/deep.tex", "c5.tex", "c6.tex", "end.tex"] {
            let old = if name.starts_with('c') {
                "Some words"
            } else if name == "end.tex" {
                "Last"
            } else if name == "front.tex" {
                "all"
            } else {
                "nested"
            };
            edit(name, old, "Changed");
            let (draft, sync) = folder.draft(&dir, &main, &texbin, &stop).unwrap_or_else(|| panic!("no draft of {name}"));
            let document = complete(&mut folder, &dir, &texbin);
            let (a, b) = (drawn(&draft), drawn(&document));
            assert_eq!(a.len(), b.len(), "{name}");
            let different: Vec<usize> = (0..a.len()).filter(|i| a[*i] != b[*i]).collect();
            assert!(different.is_empty(), "{name}: pages {different:?} of {}", a.len());
            // Clicking leads to the same places.
            let real = &folder.base.as_ref().unwrap().sync;
            for line in [2, 3, 4] {
                assert_eq!(sync.place_of(name, line), real.place_of(name, line), "{name}");
            }
            let page = sync.place_of("c7.tex", 3).unwrap();
            assert_eq!(Some(page), real.place_of("c7.tex", 3));
        }
        // One page more. The pages after it move, and get their numbers with the complete document.
        edit("c2.tex", "Some", "\\clearpage Some");
        let (draft, _) = folder.draft(&dir, &main, &texbin, &stop).unwrap();
        assert_eq!((draft.pages.len(), complete(&mut folder, &dir, &texbin).pages.len()), (before + 1, before + 1));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn chapters_that_need_each_other_are_compiled_together() {
        let Some(texbin) = find_texbin() else {
            return;
        };
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-together");
        fs::create_dir_all(dir.join("part 3")).unwrap();
        for (name, text) in long_report() {
            // The second chapter changes how all later ones look.
            let text = if name == "c2.tex" { format!("{text}\\appendix\n\\newcommand{{\\late}}{{Later}}\n") } else { text };
            let text = if name == "c4.tex" { format!("{text}\\late\n") } else { text };
            fs::write(dir.join(name), text).unwrap();
        }
        let (main, stop, mut folder) = (dir.join("main.tex"), Stop::default(), BuildFolder::new());
        complete(&mut folder, &dir, &texbin);
        folder.prepare(&dir, &main, &texbin, &stop);
        let change = |name: &str, more: &str| {
            let text = fs::read_to_string(dir.join(name)).unwrap();
            fs::write(dir.join(name), text + more).unwrap();
        };
        change("c1.tex", "More.\n");
        assert!(folder.draft(&dir, &main, &texbin, &stop).is_some());
        // A mistake is explained by the complete run.
        change("c1.tex", "\\unknown\n");
        assert!(folder.draft(&dir, &main, &texbin, &stop).is_none());
        let text = fs::read_to_string(dir.join("c1.tex")).unwrap();
        fs::write(dir.join("c1.tex"), text.replace("\\unknown", "")).unwrap();
        assert!(folder.draft(&dir, &main, &texbin, &stop).is_some());
        complete(&mut folder, &dir, &texbin);
        // The definition is missing here, and the numbers would be wrong.
        for _ in 0..2 {
            change("c4.tex", "More.\n");
            assert!(folder.draft(&dir, &main, &texbin, &stop).is_none());
            complete(&mut folder, &dir, &texbin);
        }
        assert!(folder.no_drafts);
        let _ = fs::remove_dir_all(dir);
    }

    /// What is marked for a line in the source is exactly where that line is printed.
    #[test]
    fn marks_are_where_the_text_is() {
        let Some(texbin) = find_texbin() else {
            return;
        };
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-marks");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.tex"), "\\documentclass{article}\n\\pagestyle{empty}\n\\begin{document}\n\\vspace*{9cm}\n\n\\noindent Help for all people who write\n\\end{document}\n").unwrap();
        let result = compile_project(&dir, &dir.join("main.tex"), &texbin);
        let _ = fs::remove_dir_all(dir);
        assert!(result.ok, "{}", result.log);
        let sync = result.sync.unwrap();
        let (page, area) = sync.place_of("main.tex", 6).unwrap();
        let document = crate::pdf::Document::open(result.pdf.unwrap()).unwrap();
        let points = document.pages[page].width;
        let drawn = crate::pdf::render_page(document.bytes.clone(), page, points as u32 * 2).unwrap();
        let [width, height] = drawn.size;
        let scale = width as f32 / points;
        let ink = |i: &usize| drawn.rgba[*i * 4] < 128;
        let dark: Vec<(f32, f32)> =
            (0..width * height).filter(ink).map(|i| ((i % width) as f32 / scale, (i / width) as f32 / scale)).collect();
        let left = dark.iter().map(|p| p.0).fold(f32::MAX, f32::min);
        let (top, bottom) = (dark.iter().map(|p| p.1).fold(f32::MAX, f32::min), dark.iter().map(|p| p.1).fold(0.0, f32::max));
        assert!(
            (left - area.left).abs() < 2.0 && (top - area.top).abs() < 2.0 && (bottom - area.bottom).abs() < 2.0,
            "{left} {top} {bottom} {area:?}"
        );
        assert_eq!(sync.source_at(page, left + 40.0, (top + bottom) / 2.0), Some(("main.tex", 6)));
    }

    #[test]
    fn a_document_opens_with_its_pages() {
        let Some(texbin) = find_texbin() else {
            return;
        };
        let base = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-lasting");
        let (dir, home) = (base.join("Mémoire"), base.join("builds"));
        fs::create_dir_all(dir.join("part 3")).unwrap();
        for (name, text) in long_report() {
            fs::write(dir.join(name), text).unwrap();
        }
        image::RgbaImage::from_pixel(30, 20, image::Rgba([200, 30, 30, 120])).save(dir.join("a.png")).unwrap();
        let first = fs::read_to_string(dir.join("c1.tex")).unwrap() + "\\includegraphics{a.png}\n";
        fs::write(dir.join("c1.tex"), &first).unwrap();
        let (main, stop) = (dir.join("main.tex"), Stop::default());
        let start = || {
            let mut folder = BuildFolder::lasting(home.clone());
            let pages = folder.open(&dir, &main);
            (folder, pages)
        };
        let (mut folder, pages) = start();
        assert!(pages.is_none());
        // The first pages come before all runs are done.
        let (send, early) = std::sync::mpsc::channel();
        folder.early = Some(Box::new(move |pdf, _| send.send(pdf).unwrap()));
        let document = complete(&mut folder, &dir, &texbin);
        assert!(Document::open(early.try_recv().unwrap()).unwrap().pages.len() + 1 >= document.pages.len());
        folder.prepare(&dir, &main, &texbin, &stop);
        assert_eq!(folder.pictures.ready(), 1);
        drop(folder);

        // The program starts again.
        let (mut folder, pages) = start();
        assert_eq!(drawn(&pages.unwrap().0), drawn(&document));
        assert_eq!(folder.pictures.ready(), 1);
        fs::write(dir.join("c1.tex"), first.replacen("Some", "New", 1)).unwrap();
        assert!(folder.draft(&dir, &main, &texbin, &stop).is_some());
        let result = compile_in(&mut folder, &dir, &main, &texbin, &stop);
        assert!(result.ok && result.passes == 1, "{} runs", result.passes);
        // Another window, or a document that was compiled with a mistake last.
        assert!(start().1.is_none());
        fs::write(dir.join("c1.tex"), "\\unknown").unwrap();
        folder.partial = true;
        assert!(!compile_in(&mut folder, &dir, &main, &texbin, &stop).ok);
        drop(folder);
        assert_eq!(drawn(&start().1.unwrap().0), drawn(&document));

        // The program ended in the middle of a run.
        let (folder, _) = start();
        folder.place.as_ref().unwrap().forget();
        drop(folder);
        let (mut folder, pages) = start();
        assert!(pages.is_none());
        fs::write(dir.join("c1.tex"), &first).unwrap();
        assert!(compile_in(&mut folder, &dir, &main, &texbin, &stop).passes > 1);
        // Another document in the same window.
        fs::write(dir.join("other.tex"), "\\documentclass{article}\n\\begin{document}x\\end{document}").unwrap();
        assert!(compile_in(&mut folder, &dir, &dir.join("other.tex"), &texbin, &stop).ok);
        assert_eq!(fs::read_dir(&home).unwrap().count(), 2);
        drop(folder);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    #[ignore]
    fn times_a_chapter() {
        let (Some(dir), Some(texbin)) = (std::env::var_os("RUSTYTEX_DOCUMENT").map(PathBuf::from), find_texbin()) else {
            return;
        };
        let files: Vec<String> = std::env::var("RUSTYTEX_FILES").unwrap().split(',').map(str::to_owned).collect();
        // With RUSTYTEX_KEEP, the second run of this test starts like the second start of the program.
        let home = std::env::var_os("RUSTYTEX_KEEP").map(PathBuf::from);
        let (main, stop, mut folder) = (dir.join("main.tex"), Stop::default(), home.map_or_else(BuildFolder::new, BuildFolder::lasting));
        let start = Instant::now();
        println!("opened with pages: {}, {:?}", folder.open(&dir, &main).is_some(), start.elapsed());
        let start = Instant::now();
        folder.early = Some(Box::new(move |_, _| println!("first pages: {:?}", start.elapsed())));
        let full = |folder: &mut BuildFolder| {
            let before = chapters::files(&dir);
            let result = compile_in(folder, &dir, &main, &texbin, &stop);
            let start = Instant::now();
            let document = Document::open(result.pdf.unwrap()).unwrap();
            println!("complete: {} ms, {} runs, reading {:?}", result.elapsed_ms, result.passes, start.elapsed());
            folder.remember(document.clone(), result.sync.as_ref(), before, result.elapsed_ms);
            document
        };
        full(&mut folder);
        folder.prepare(&dir, &main, &texbin, &stop);
        println!("prepared: {:?}", folder.preamble.as_ref().map(|p| p.reason.lines().take(5).collect::<String>()));
        for file in files {
            let path = dir.join(&file);
            let text = fs::read_to_string(&path).unwrap();
            let changed = text.replacen(". ", " again. ", 1);
            assert_ne!(changed, text);
            fs::write(&path, changed).unwrap();
            let start = Instant::now();
            let plan = folder.base.as_ref().unwrap().plan(&chapters::files(&dir)).map(|p| p.pages);
            let draft = folder.draft(&dir, &main, &texbin, &stop);
            println!("{file}: {:?}, pages {plan:?}", start.elapsed());
            let complete = full(&mut folder);
            fs::write(&path, text).unwrap();
            match draft {
                Some((draft, _)) => {
                    let pages = plan.clone().unwrap().start.saturating_sub(1)..plan.unwrap().end + 1;
                    let image = |d: &Document, page| (page < d.pages.len()).then(|| d.image(page, 200).unwrap());
                    let different: Vec<usize> = pages.filter(|i| image(&draft, *i) != image(&complete, *i)).collect();
                    println!("  {} and {} pages, different: {different:?}", draft.pages.len(), complete.pages.len());
                }
                None => println!("  no draft {}", folder.no_drafts),
            }
            full(&mut folder);
        }
    }

    /// A report like those that students write: every second page has a picture, and there are tables,
    /// formulas, a table of contents and sources. `blocks` is its length.
    fn write_report(dir: &Path, blocks: usize) -> usize {
        const WORDS: &str = "analysis approach between build chapter choice compare complete computer data design detail develop different \
            document each engine example explain feature figure follow general given implementation important improve information interface into \
            language learning level list main method model module need number object order part plan platform present problem process program \
            project quality question reason report require result school section server service simple solution stage student study support \
            system table teacher test text their theory time together tool university update user value version week which while work write";
        let words: Vec<&str> = WORDS.split_whitespace().collect();
        let mut state = 7u32;
        let mut dice = move |below: usize| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as usize % below
        };
        fs::create_dir_all(dir.join("images")).unwrap();
        fs::create_dir_all(dir.join("chapters")).unwrap();
        let (mut chapters, mut pictures) = (Vec::<String>::new(), 0);
        for block in 0..blocks {
            if block % 18 == 0 {
                let n = chapters.len() + 1;
                chapters.push(format!("\\chapter{{Part number {n}}}\\label{{chapter{n}}}\n"));
            }
            let mut sentence = |length: usize| {
                let text = (0..length + dice(9)).map(|_| words[dice(words.len())]).collect::<Vec<_>>().join(" ");
                format!("{}{}. ", text[..1].to_uppercase(), &text[1..])
            };
            let mut text = String::new();
            if block % 6 == 0 {
                text += &format!("\\section{{Step {block}}}\\label{{step{block}}}\n");
            }
            text += &(0..6).map(|_| sentence(9)).collect::<String>();
            text += &format!("See chapter~\\ref{{chapter1}} and \\cite{{source{}}}.\n\n", block % 20);
            text += &(0..4).map(|_| sentence(9)).collect::<String>();
            text += "\n\n";
            match block % 4 {
                0 | 2 => {
                    pictures += 1;
                    let name = draw_picture(dir, pictures);
                    text += &format!("\\begin{{figure}}[htbp]\\centering\\includegraphics[width=.7\\textwidth]{{images/{name}}}\\caption{{{}}}\\end{{figure}}\n", sentence(4));
                }
                1 => text += "\\begin{equation}\\int_0^\\infty e^{-x^2}\\,dx=\\frac{\\sqrt\\pi}{2}\\end{equation}\n",
                _ => {
                    let rows: String = (0..5)
                        .map(|row| format!("Row {row} & {} & {}\\\\\n", row * 3 + block, words[(row * 7 + block) % words.len()]))
                        .collect();
                    text += &format!("\\begin{{table}}[htbp]\\centering\\begin{{tabular}}{{lrl}}\\toprule Name & Number & Word\\\\\\midrule {rows}\\bottomrule\\end{{tabular}}\\caption{{{}}}\\end{{table}}\n", sentence(4));
                }
            }
            *chapters.last_mut().unwrap() += &text;
        }
        let parts: String = (0..chapters.len()).map(|i| format!("\\include{{chapters/{:02}}}\n", i + 1)).collect();
        for (i, text) in chapters.iter().enumerate() {
            fs::write(dir.join(format!("chapters/{:02}.tex", i + 1)), text).unwrap();
        }
        let sources: String = (0..20)
            .map(|i| {
                format!("@book{{source{i}, author={{Name, First{i}}}, title={{Book {i}}}, publisher={{House}}, year={{{}}}}}\n", 2000 + i)
            })
            .collect();
        fs::write(dir.join("sources.bib"), sources).unwrap();
        let main = format!(
            "\\documentclass[12pt,a4paper]{{report}}\n\\usepackage[margin=2.5cm]{{geometry}}\n\\usepackage{{graphicx,amsmath,booktabs,xcolor,fancyhdr,caption}}\n\
             \\usepackage[colorlinks]{{hyperref}}\n\\pagestyle{{fancy}}\n\\title{{A long report}}\\author{{A student}}\n\\begin{{document}}\n\\maketitle\n\\tableofcontents\n\\listoffigures\n\
             {parts}\\bibliographystyle{{plain}}\n\\bibliography{{sources}}\n\\end{{document}}\n"
        );
        fs::write(dir.join("main.tex"), main).unwrap();
        pictures
    }

    /// Two of three look like a picture of a screen, and one like a photo.
    fn draw_picture(dir: &Path, number: usize) -> String {
        let seed = number as u32 * 2_654_435;
        let noise = |x: u32, y: u32| (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263) ^ seed).wrapping_mul(1_274_126_177) >> 24;
        let name = if number.is_multiple_of(3) { format!("photo{number:03}.jpg") } else { format!("screen{number:03}.png") };
        let picture = if number.is_multiple_of(3) {
            image::RgbImage::from_fn(1600, 1000, |x, y| {
                let wave = |k: u32| {
                    ((f64::from(x * k + seed % 700) / 210.0).sin() * 50.0 + (f64::from(y * k) / 160.0).cos() * 50.0 + 110.0) as u32
                };
                image::Rgb([1, 2, 3].map(|k| (wave(k) + noise(x, y) / 9).min(255) as u8))
            })
        } else {
            image::RgbImage::from_fn(1366, 768, |x, y| {
                let (column, row) = (x / 171, y / 24);
                let letters =
                    y % 24 > 8 && y % 24 < 19 && x % 171 > 12 && x % 171 < 40 + noise(column, row) / 2 && noise(x / 2, y / 2) > 110;
                let shade = noise(column / 2, row / 8) / 12;
                if letters {
                    image::Rgb([40, 44, 52])
                } else if y < 40 {
                    image::Rgb([200, 90, 30])
                } else {
                    image::Rgb([(250 - shade) as u8, (248 - shade / 2) as u8, 246])
                }
            })
        };
        picture.save(dir.join("images").join(&name)).unwrap();
        name
    }

    /// The times in the README: `cargo test --release times_reports -- --ignored --nocapture`.
    /// RUSTYTEX_BLOCKS sets other lengths.
    #[test]
    #[ignore]
    fn times_reports() {
        let Some(texbin) = find_texbin() else {
            return;
        };
        let base = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-times");
        let lengths = std::env::var("RUSTYTEX_BLOCKS").unwrap_or_else(|_| "80,166,342".into());
        for blocks in lengths.split(',').map(|b| b.parse::<usize>().unwrap()) {
            let dir = base.join(blocks.to_string());
            fs::create_dir_all(&dir).unwrap();
            let pictures = write_report(&dir, blocks);
            let (main, stop) = (dir.join("main.tex"), Stop::default());
            // Files that are still changing are not trusted.
            std::thread::sleep(Duration::from_millis(50));
            // One compilation as in the program: the time until the first pages, and until all of them.
            let compile = |folder: &mut BuildFolder| {
                let began = Instant::now();
                let (to, first) = std::sync::mpsc::channel();
                let files = chapters::files(&dir);
                let early = to.clone();
                folder.begin_draft(&dir, &main, &files, &texbin, &stop, move |_, _| to.send(began.elapsed()).unwrap());
                folder.early = Some(Box::new(move |pdf, _| {
                    Document::open(pdf).unwrap();
                    early.send(began.elapsed()).unwrap();
                }));
                let result = compile_in(folder, &dir, &main, &texbin, &stop);
                assert!(result.ok, "{}", result.log);
                let document = Document::open(result.pdf.unwrap()).unwrap();
                let pages = document.pages.len();
                let kept = Instant::now();
                folder.remember(document, result.sync.as_ref(), files, result.elapsed_ms);
                (first.try_recv().ok(), began.elapsed(), pages, kept.elapsed())
            };
            let mut folder = BuildFolder::lasting(base.join("home"));
            let (first, all, pages, _) = compile(&mut folder);
            println!("{pages} pages, {pictures} pictures, {blocks} blocks");
            println!("  first time: pages after {first:.2?}, all after {all:.2?}");
            folder.prepare(&dir, &main, &texbin, &stop);
            // Another word in a sentence, in chapters from the whole report.
            let count = fs::read_dir(dir.join("chapters")).unwrap().count();
            let (mut firsts, mut alls, mut keeping, mut alone) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for round in 0..8 {
                let file = dir.join(format!("chapters/{:02}.tex", 1 + (round * 3 + 1) % count));
                let text = fs::read_to_string(&file).unwrap();
                fs::write(&file, text.replacen(". ", &format!(" now{round}. "), 1)).unwrap();
                let (first, all, _, kept) = compile(&mut folder);
                folder.prepare(&dir, &main, &texbin, &stop);
                firsts.extend(first);
                alls.push(all);
                keeping.push(kept);
                // The same with XeLaTeX alone: one run, with the notes of the last one.
                if round % 3 == 0 {
                    let own = base.join("alone").join(blocks.to_string());
                    fs::create_dir_all(own.join("chapters")).unwrap();
                    crate::preamble::copy_notes(&own, &folder.path).unwrap();
                    let mut command = tex_command(&texbin.join(xelatex_name()), &texbin);
                    command
                        .args(["-interaction=nonstopmode", "-synctex=1"])
                        .arg(format!("-output-directory={}", own.display()))
                        .arg("main.tex")
                        .current_dir(&dir);
                    let began = Instant::now();
                    let (code, log, _) = run_tex(command, &own.join("run.log"), &stop);
                    assert!(code == Some(0), "{log}");
                    alone.push(began.elapsed());
                }
            }
            let median = |times: &mut Vec<Duration>| {
                times.sort();
                times.get(times.len() / 2).copied().unwrap_or_default()
            };
            println!(
                "  after a change: chapter {:.2?} ({} of 8), all {:.2?}, of it keeping {:.2?}; XeLaTeX alone {:.2?}",
                median(&mut firsts),
                firsts.len(),
                median(&mut alls),
                median(&mut keeping),
                median(&mut alone)
            );
            println!("    chapter {firsts:.2?}\n    all {alls:.2?}\n    alone {alone:.2?}");
        }
        let _ = fs::remove_dir_all(base);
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
        assert!(compile_in(&mut folder, &dir, &dir.join("main.tex"), &texbin, &Stop::default()).passes > 0);
        assert!(!dir.join("stolen.tex").exists());
        folder.shared = false;
        for name in ["rungs", "gregorio"] {
            fs::write(dir.join(format!("{name}.bat")), "@echo ran> \"%~dp0ran.txt\"\r\n").unwrap();
        }
        let _ = compile_in(&mut folder, &dir, &dir.join("main.tex"), &texbin, &Stop::default());
        assert!(!dir.join("ran.txt").exists());
        let _ = fs::remove_dir_all(base);
    }
}
