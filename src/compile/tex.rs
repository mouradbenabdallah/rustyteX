// Finds TeX on this computer, starts its programs, and says why one of them did not work.

use super::*;

pub const TIMEOUT: Duration = Duration::from_secs(120);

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

pub fn xelatex_name() -> &'static str {
    if cfg!(windows) {
        "xelatex.exe"
    } else {
        "xelatex"
    }
}

pub fn exe_dir() -> Option<PathBuf> {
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
    const REL: [&str; 6] = [
        "resources/TeX/bin/windows",
        "resources/TeX/bin/x86_64-linux",
        "resources/TeX/bin/universal-darwin",
        "resources/TinyTeX/bin/windows",
        "resources/TinyTeX/bin/x86_64-linux",
        "resources/TinyTeX/bin/universal-darwin",
    ];
    if let Some(exe) = exe_dir() {
        for r in REL {
            candidates.push(exe.join(r));
        }
    }
    for (var, sub) in [
        ("HOME", ".TinyTeX/bin/x86_64-linux"),
        ("HOME", ".TinyTeX/bin/aarch64-linux"),
        ("HOME", ".TinyTeX/bin/universal-darwin"),
        ("HOME", "bin"),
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
    } else if cfg!(target_os = "macos") {
        for dir in ["/Library/TeX/texbin", "/opt/homebrew/bin", "/usr/local/bin", "/run/current-system/sw/bin", "/usr/bin"] {
            candidates.push(PathBuf::from(dir));
        }
        for platform in ["universal-darwin", "x86_64-darwin", "arm64-darwin"] {
            candidates.extend(texlive_bins(Path::new("/usr/local/texlive"), platform));
        }
    } else {
        candidates.push(PathBuf::from("/usr/bin"));
        let platform = format!("{}-linux", std::env::consts::ARCH);
        candidates.extend(texlive_bins(Path::new("/usr/local/texlive"), &platform));
    }
    candidates.into_iter().find(|c| c.join(xelatex_name()).exists())
}

/// `<base>/<year>/bin/<platform>` for every installed TeX Live year, newest first.
pub fn texlive_bins(base: &Path, platform: &str) -> Vec<PathBuf> {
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

/// The PATH for TeX tools, with the engine's own folder first.
pub fn tex_path(texbin: &Path) -> std::ffi::OsString {
    let old = std::env::var_os("PATH").unwrap_or_default();
    std::env::join_paths(std::iter::once(texbin.to_path_buf()).chain(std::env::split_paths(&old)))
        .unwrap_or_else(|_| texbin.as_os_str().to_owned())
}

/// Packages that were installed from the app when the TeX folder is read-only.
pub fn personal_tree() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
    } else if cfg!(target_os = "macos") {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        let xdg = home.join(".local/share");
        if xdg.join("rustyteX").is_dir() {
            xdg
        } else {
            home.join("Library/Application Support")
        }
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

/// XeTeX finds a font by its name in a list of folders. The list of Linux does not have the fonts that
/// come with TeX, and the one of TinyTeX for Windows has the folders of the computer on which TinyTeX
/// was made. This writes a list that is right.
fn font_list(texbin: &Path) -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        return None;
    }
    let own = texbin.parent()?.parent()?;
    let usual = if cfg!(windows) { own.join("texmf-var/fonts/conf/fonts.conf") } else { PathBuf::from("/etc/fonts/fonts.conf") };
    if cfg!(windows) && !usual.is_file() {
        return None;
    }
    let trees = [own.join("texmf-dist"), "/usr/share/texlive/texmf-dist".into(), "/usr/share/texmf-dist".into()];
    let fonts = trees.iter().map(|tree| tree.join("fonts")).find(|fonts| fonts.is_dir())?;
    let personal = personal_tree()?;
    let name = |path: &Path| Some(path.to_str()?.replace('\\', "/").replace('&', "&amp;").replace('<', "&lt;"));
    let mut text = format!(
        "<?xml version=\"1.0\"?>\n<!DOCTYPE fontconfig SYSTEM \"fonts.dtd\">\n<fontconfig>\n<include ignore_missing=\"yes\">{}</include>\n",
        name(&usual)?
    );
    for folder in [fonts, personal.join("fonts")].iter().flat_map(|fonts| ["opentype", "truetype"].map(|kind| fonts.join(kind))) {
        text += &format!("<dir>{}</dir>\n", name(&folder)?);
    }
    text += "</fontconfig>\n";
    let list = personal.with_file_name("fonts.conf");
    if fs::read(&list).ok().as_deref() != Some(text.as_bytes()) {
        fs::create_dir_all(list.parent()?).ok()?;
        crate::store::write(&list, text.as_bytes()).ok()?;
    }
    Some(list)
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
    if let Some(list) = font_list(texbin).filter(|_| std::env::var_os("FONTCONFIG_FILE").is_none()) {
        command.env("FONTCONFIG_FILE", list);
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

/// TeX logs may contain bytes that are not valid UTF-8; never drop the log because of them.
pub fn read_lossy(path: &Path) -> String {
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
pub fn too_much(folder: &Path) -> bool {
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
pub fn wait_or_stop(child: &mut Child, folder: Option<&Path>, stop: &Stop) -> (Option<i32>, bool) {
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

const OWN: &str = "! rustyteX";

/// A line of the log about this computer, not about the document: "Title. Advice." If a program
/// could not do its work because of that, it is named in `stopped`.
pub fn own_line(stopped: &str, message: &str) -> String {
    let stopped = if stopped.is_empty() { String::new() } else { format!(" ({stopped})") };
    format!("\n{OWN}{stopped}: {message}\n")
}

/// The program that was stopped, or nothing, and the message, if the line is such a line.
pub fn own_message(line: &str) -> Option<(&str, &str)> {
    let (stopped, message) = line.strip_prefix(OWN)?.split_once(": ")?;
    Some((stopped.trim_matches([' ', '(', ')']), message))
}

pub fn crash() -> String {
    own_line("", t!("LaTeX crashed. Try again, or undo your last change."))
}

/// Whether the system ended the program. Windows has large negative codes for that, others have none.
pub fn crashed(code: Option<i32>) -> bool {
    code.is_none_or(|code| code < -1)
}

/// Whether a program of TeX ended because the computer had no memory for it.
pub fn no_memory(log: &str) -> bool {
    log.contains("fatal: memory exhausted (") || log.contains("Out of memory - asked for ")
}

pub fn needs_memory() -> String {
    own_line("LaTeX", t!("LaTeX could not run, because there is not enough memory. Close other programs, then try again."))
}

pub fn not_started(program: &str, e: &io::Error) -> String {
    // Not a program, for another system, or without its libraries.
    const DAMAGED: &[i32] = if cfg!(windows) { &[126, 127, 193, 216, 14001] } else { &[8] };
    let why = match e.kind() {
        ErrorKind::NotFound => t!("a part of it is missing. Install rustyteX again").to_owned(),
        ErrorKind::PermissionDenied => t!("the system blocks it. Allow it in your virus scanner, then try again").to_owned(),
        _ if e.raw_os_error().is_some_and(|code| DAMAGED.contains(&code)) => t!("it is damaged. Install rustyteX again").to_owned(),
        _ => reason(e),
    };
    own_line(program, &t!("{program} could not be started, because {reason}.", program, reason = why))
}

/// A program that Linux could not start, because the system does not have an old library of it.
pub fn needs_library(program: &str, log: &str) -> Option<String> {
    let library = log.split("error while loading shared libraries: ").nth(1)?.split(':').next()?;
    let package = if library.starts_with("libcrypt.") { "libxcrypt-compat" } else { library };
    let message = t!(
        "{program} could not be started, because {library} is missing. Install {package} with the software manager of your system.",
        program,
        library,
        package
    );
    Some(own_line(program, &message))
}

/// LaTeX has no place for its files.
pub fn cannot_save(e: &io::Error) -> String {
    own_line("LaTeX", &t!("LaTeX could not save its files, because {reason}.", reason = reason(e)))
}

/// Why nothing can be saved in the folder, which TeX does not always say.
pub fn no_room(folder: &Path) -> Option<String> {
    let file = folder.join("__room");
    let result = fs::write(&file, vec![0; 1 << 20]);
    let _ = fs::remove_file(file);
    result.err().map(|e| cannot_save(&e))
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
        let message = t!("Compilation was stopped, because it took too long or wrote too much. Look for a loop that never ends.");
        log.push_str(&own_line("", message));
    } else if !stop.requested() && no_memory(&log) {
        log.push_str(&needs_memory());
    } else if let Some(missing) = needs_library("LaTeX", &log) {
        log.push_str(&missing);
    } else if !stop.requested() && crashed(code) {
        log.push_str(&crash());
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
