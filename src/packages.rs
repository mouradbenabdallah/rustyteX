// Finds out which LaTeX package a document needs but does not have, and installs it with the
// package manager of the TeX installation.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use crate::compile::{personal_fonts, personal_tree, quiet_command, tex_command};

const TIMEOUT: Duration = Duration::from_secs(900);
/// Packages for older versions of TeX Live, which the normal servers stop offering every spring.
const ARCHIVE: &str = "https://ftp.math.utah.edu/pub/tex/historic/systems/texlive";
/// Tried one after the other when the usual server does not answer. The first one chooses a server
/// nearby, which can be that same one, so the others are fixed.
const MIRRORS: [&str; 3] = [
    "https://mirror.ctan.org/systems/texlive/tlnet",
    "https://ftp.fau.de/ctan/systems/texlive/tlnet",
    "https://mirrors.mit.edu/CTAN/systems/texlive/tlnet",
];

/// Stands for the program that `biblatex` needs, which is not a file that TeX reads.
const BIBER: &str = "biber";

fn between<'a>(text: &'a str, before: &str, after: &str) -> Option<&'a str> {
    let rest = &text[text.find(before)? + before.len()..];
    Some(&rest[..rest.find(after)?])
}

/// The first file in the log that a LaTeX package could provide, such as `lettrine.sty`.
pub fn missing(log: &str) -> Option<String> {
    let in_line = |line: &str| {
        let named = |name: &str, extension: &str| format!("{}{extension}", name.trim());
        if let Some(file) = between(line, "LaTeX Error: File `", "' not found") {
            // Other files ending in .tex are parts of the document.
            return Some(file.to_owned()).filter(|f| !f.ends_with(".tex") || f.ends_with(".code.tex"));
        }
        if let Some(file) = between(line, ": I can't find file `", "'") {
            // A package looks for a part of another one. Files of the project start with "./".
            return (!line.starts_with("./")).then(|| file.to_owned());
        }
        if let Some(font) = between(line, "! Font file `", "' not found") {
            return Some(font.to_owned());
        }
        if let Some(language) = between(line, "Package babel Error: Unknown option '", "'") {
            return Some(named(language, ".ldf"));
        }
        if let Some(style) = between(line, "Package biblatex Error: Style '", "' not found") {
            return Some(named(style, ".bbx"));
        }
        if let Some(library) = between(line, "I did not find the tikz library '", "'") {
            return Some(format!("tikzlibrary{library}.code.tex"));
        }
        if let Some(style) = line.strip_prefix("I couldn't open style file ") {
            return Some(style.trim().to_owned());
        }
        if line.contains("not loadable: Metric (TFM)") {
            let font = line.split_once('=')?.1.split_whitespace().next()?;
            return Some(named(font, ".tfm"));
        }
        line.starts_with("Could not run biber").then(|| BIBER.to_owned())
    };
    log.lines().filter_map(in_line).find(|file| is_package_file(file))
}

/// Files of the document itself, such as chapters and pictures, are not in any package.
/// The name is passed to other programs, so only harmless characters are allowed.
fn is_package_file(name: &str) -> bool {
    const KINDS: [&str; 13] = [".pfb", ".sty", ".cls", ".def", ".clo", ".cfg", ".ldf", ".fd", ".bst", ".bbx", ".cbx", ".tfm", ".tex"];
    let harmless = |c: char| c.is_ascii_alphanumeric() || "-_.+".contains(c);
    let kind = name == BIBER || KINDS.iter().any(|k| name.len() > k.len() && name.ends_with(k));
    kind && name.len() < 100 && name.starts_with(|c: char| c.is_ascii_alphanumeric()) && name.chars().all(harmless)
}

/// The name shown to the user.
pub fn title(file: &str) -> &str {
    [".sty", ".cls", ".code.tex", ".tex"].iter().find_map(|kind| file.strip_suffix(kind)).unwrap_or(file)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Installer {
    /// The package manager of TeX Live and TinyTeX.
    Tlmgr(PathBuf),
    /// The package manager of MiKTeX.
    Mpm(PathBuf),
    /// Fedora's package manager, which also manages Fedora's TeX Live.
    Dnf,
}

pub fn installer(texbin: &Path) -> Option<Installer> {
    let tlmgr = texbin.join(if cfg!(windows) { "tlmgr.bat" } else { "tlmgr" });
    // Fedora's own TeX cannot be changed with its tlmgr. It is in /usr/bin, to which /usr/sbin and
    // /bin may be links.
    let folder = fs::canonicalize(texbin).unwrap_or_else(|_| texbin.to_owned());
    let system = ["/usr/bin", "/usr/sbin", "/bin"].iter().any(|dir| folder == Path::new(dir));
    if !system && tlmgr.is_file() {
        return Some(Installer::Tlmgr(tlmgr));
    }
    let mpm = texbin.join(if cfg!(windows) { "mpm.exe" } else { "mpm" });
    if mpm.is_file() {
        return Some(Installer::Mpm(mpm));
    }
    if cfg!(target_os = "macos") && fs::canonicalize(texbin.join("xelatex")).is_ok_and(|p| p.to_string_lossy().contains("MiKTeX")) {
        let app_mpm = Path::new("/Applications/MiKTeX Console.app/Contents/bin/mpm");
        if app_mpm.is_file() {
            return Some(Installer::Mpm(app_mpm.to_path_buf()));
        }
    }
    has_dnf().then_some(Installer::Dnf)
}

pub fn has_dnf() -> bool {
    cfg!(target_os = "linux") && Path::new("/usr/bin/dnf").exists()
}

/// Runs a program to its end. Returns its output, and whether it succeeded.
fn run(program: &Path, args: &[&str], texbin: Option<&Path>) -> Result<(bool, String), String> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let log_path = std::env::temp_dir().join(format!("rustytex-install-{}-{stamp}.log", std::process::id()));
    let start = || {
        let out = File::create(&log_path)?;
        let err = out.try_clone()?;
        let mut command = match texbin {
            Some(texbin) => tex_command(program, texbin),
            None => quiet_command(program),
        };
        if let Some(tree) = personal_tree() {
            // Where tlmgr puts packages if the TeX folder is read-only.
            command.env("TEXMFHOME", tree.display().to_string().replace('\\', "/"));
        }
        if cfg!(windows) || Path::new("/usr/bin/curl").exists() {
            // If the server cannot prove who it is, tlmgr would try again with wget, which does not
            // ask for a proof. Packages contain programs, so that must fail.
            command.env("TEXLIVE_DOWNLOADER", "curl");
        }
        if let Some(fonts) = personal_fonts().filter(|_| args.contains(&"--usermode")) {
            let fonts = fonts.display().to_string().replace('\\', "/");
            command.env("TEXMFVAR", &fonts).env("TEXMFCONFIG", &fonts);
        }
        command.args(args).env("LC_ALL", "C").stdin(Stdio::null()).stdout(out).stderr(err).spawn()
    };
    let mut child =
        start().map_err(|e| t!("Could not start {program}: {reason}.", program = program.display(), reason = crate::store::reason(&e)))?;
    let started = Instant::now();
    let success = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if started.elapsed() < TIMEOUT => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let output = fs::read(&log_path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let _ = fs::remove_file(&log_path);
    Ok((success, output))
}

/// The package in the output of `tlmgr search --global --file` that has the file.
fn package_with(output: &str, file: &str) -> Option<String> {
    let mut package = "";
    let mut found: Vec<&str> = Vec::new();
    for line in output.lines() {
        if let Some(path) = line.strip_prefix(['\t', ' ']) {
            let path = path.trim();
            let used = !path.contains("/doc/") && !path.contains("/source/");
            if used && path.rsplit('/').next() == Some(file) {
                found.push(package);
            }
        } else if let Some(name) = line.trim().strip_suffix(':') {
            package = name;
        }
    }
    // Test versions of LaTeX have the same files.
    found.retain(|p| !p.is_empty() && !p.ends_with("-dev") && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)));
    let same = found.iter().find(|p| p.eq_ignore_ascii_case(title(file)));
    same.or(found.first()).map(|p| (*p).to_owned())
}

/// The lines of the output that explain a failure.
fn reason(output: &str) -> String {
    let lines: Vec<&str> = output.lines().map(str::trim).filter(|l| !l.is_empty() && !l.contains("pubkey missing")).collect();
    lines[lines.len().saturating_sub(6)..].join("\n")
}

struct Tlmgr<'a> {
    program: &'a Path,
    texbin: &'a Path,
    /// Options that turned out to be needed.
    options: Vec<String>,
}

impl Tlmgr<'_> {
    fn once(&self, args: &[&str]) -> Result<(bool, String), String> {
        let all: Vec<&str> = self.options.iter().map(String::as_str).chain(args.iter().copied()).collect();
        run(self.program, &all, Some(self.texbin))
    }

    /// A server that was not tried yet, if the one before did not answer.
    fn other_server(&self, success: bool, output: &str) -> Option<&'static str> {
        let unreachable = !success && output.contains("could not get texlive.tlpdb");
        let fixed = self.options.iter().any(|o| o.starts_with(ARCHIVE));
        MIRRORS.into_iter().find(|m| unreachable && !fixed && !self.options.iter().any(|o| o == m))
    }

    /// Runs tlmgr and repairs what commonly keeps it from working.
    fn run(&mut self, args: &[&str]) -> Result<String, String> {
        let mut updated = false;
        for _ in 0..7 {
            let (success, output) = self.once(args)?;
            let archive = self.options.iter().any(|o| o.starts_with(ARCHIVE));
            if let Some(year) = outdated(&output).filter(|_| !archive) {
                self.options.extend(["--repository".to_owned(), format!("{ARCHIVE}/{year}/tlnet-final")]);
            } else if let Some(mirror) = self.other_server(success, &output) {
                // The last one counts.
                self.options.extend(["--repository".to_owned(), mirror.to_owned()]);
            } else if output.contains("tlmgr itself needs to be updated") && !updated {
                updated = true;
                self.once(&["update", "--self"])?;
            } else if output.contains("You don't have permission") && !self.options.iter().any(|o| o == "--usermode") {
                // Installed for all users: put packages into the personal folder instead.
                self.options.insert(0, "--usermode".to_owned());
                self.once(&["init-usertree"])?;
            } else if success {
                return Ok(output);
            } else {
                return Err(reason(&output));
            }
        }
        Err(t!("The package manager of TeX does not work.").to_owned())
    }
}

/// The year of this TeX Live, if the server only has packages for a newer one.
fn outdated(output: &str) -> Option<&str> {
    let newer = output.contains("is older than remote repository");
    let year = if newer {
        between(output, "Local TeX Live (", ")")?
    } else {
        output.contains("and the repository are not compatible").then_some(())?;
        output.lines().find_map(|l| l.trim().strip_prefix("local: "))?.trim()
    };
    (year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit())).then_some(year)
}

/// How Fedora, Ubuntu, Arch and macOS Homebrew install programs.
fn system() -> Option<&'static [&'static str]> {
    if cfg!(target_os = "macos") {
        const BREW: [&[&str]; 2] = [&["/opt/homebrew/bin/brew", "install"], &["/usr/local/bin/brew", "install"]];
        return BREW.into_iter().find(|command| Path::new(command[0]).exists());
    }
    const KNOWN: [&[&str]; 3] =
        [&["/usr/bin/dnf", "install", "-y"], &["/usr/bin/apt-get", "install", "-y"], &["/usr/bin/pacman", "-S", "--noconfirm", "--needed"]];
    KNOWN.into_iter().find(|command| cfg!(target_os = "linux") && Path::new(command[0]).exists())
}

/// Whether the app can install programs such as Git.
pub fn has_system() -> bool {
    system().is_some()
}

/// Installs packages of the system. Returns false if there is no such package. The system asks for
/// the password in a window of its own.
fn install_from_system(names: &[&str]) -> Result<bool, String> {
    let root = quiet_command(Path::new("id")).arg("-u").output().is_ok_and(|o| o.stdout.trim_ascii() == b"0");
    let command = system().ok_or(t!("Install the package with the program you installed TeX with."))?;
    let args: Vec<&str> = command.iter().chain(names).copied().collect();
    let (success, output) =
        if root || cfg!(target_os = "macos") { run(Path::new(args[0]), &args[1..], None)? } else { run(Path::new("pkexec"), &args, None)? };
    if success {
        Ok(true)
    } else if ["No match for argument", "Unable to locate package", "target not found"].iter().any(|text| output.contains(text)) {
        Ok(false)
    } else if output.contains("Not authorized") || output.contains("dismissed") {
        Err(t!("Nothing was installed, because the password was not entered.").to_owned())
    } else {
        Err(reason(&output))
    }
}

pub fn install_git() -> Result<(), String> {
    let name = if has_dnf() { "git-core" } else { "git" };
    install_from_system(&[name])?.then_some(()).ok_or_else(|| t!("Your system has no package for it.").to_owned())
}

/// Whether TeX finds the file.
fn finds(texbin: &Path, file: &str) -> bool {
    let kpsewhich = texbin.join(format!("kpsewhich{}", std::env::consts::EXE_SUFFIX));
    run(&kpsewhich, &[file], Some(texbin)).is_ok_and(|(success, output)| success && !output.trim().is_empty())
}

/// Installs the package that has the file. Blocks until it is done; needs the internet.
pub fn install(texbin: &Path, file: &str) -> Result<(), String> {
    if !is_package_file(file) {
        return Err(t!("{file} does not belong to a package.", file));
    }
    let unknown = || t!("No LaTeX package contains {file}. Check that its name is spelled correctly.", file);
    match installer(texbin) {
        Some(Installer::Dnf) => {
            let name = if file == BIBER { "/usr/bin/biber".to_owned() } else { format!("tex({file})") };
            if !install_from_system(&[&name])? {
                return Err(unknown());
            }
        }
        Some(Installer::Mpm(program)) => {
            let name = if file == BIBER { BIBER } else { title(file) };
            let (success, output) = run(&program, &["--install", name], Some(texbin))?;
            if !success {
                return Err(if output.is_empty() { unknown() } else { reason(&output) });
            }
        }
        Some(Installer::Tlmgr(program)) => {
            let mut tlmgr = Tlmgr { program: &program, texbin, options: Vec::new() };
            // Most packages have the name of their file, which saves searching for it.
            let name = title(file);
            if name != file && tlmgr.run(&["install", name]).is_ok() && finds(texbin, file) {
                return Ok(());
            }
            let package = if file == BIBER {
                BIBER.to_owned()
            } else {
                // The name is a search pattern.
                let pattern = format!("/{}", file.replace('+', "."));
                let output = tlmgr.run(&["search", "--global", "--file", &pattern])?;
                package_with(&output, file).ok_or_else(unknown)?
            };
            if file.ends_with(".pfb") {
                // Also enters the font in TeX's list again, in case only that was missing.
                tlmgr.run(&["install", "--reinstall", &package])?;
            } else {
                tlmgr.run(&["install", &package])?;
            }
        }
        None => return Err(t!("Install the package with the program you installed TeX with.").to_owned()),
    }
    if file != BIBER && !finds(texbin, file) {
        return Err(t!("{file} was installed, but TeX does not find it.", file));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::{compile_project, find_texbin};

    #[test]
    fn recognizes_missing_packages() {
        for (log, file) in [
            ("! LaTeX Error: File `moderncv.cls' not found.\n", "moderncv.cls"),
            ("babel.sty:4485: Package babel Error: Unknown option 'ngerman'.\n", "ngerman.ldf"),
            ("biblatex.sty:16481: Package biblatex Error: Style 'apa' not found.\n", "apa.bbx"),
            ("The top-level auxiliary file: h.aux\nI couldn't open style file IEEEtran.bst\n", "IEEEtran.bst"),
            ("./g.tex:4: Font \\x=yfrak10 not loadable: Metric (TFM) file or installed font not found.\n", "yfrak10.tfm"),
            ("Package tikz Error: I did not find the tikz library 'cd'. I looked for files\n", "tikzlibrarycd.code.tex"),
            ("C:/a/chemfig.tex:85: I can't find file `simplekv.tex'.\n", "simplekv.tex"),
            ("! Font file `callig15.pfb' not found.\n", "callig15.pfb"),
            ("\n--- biber ---\nCould not run biber: not found\n", "biber"),
        ] {
            assert_eq!(missing(log).as_deref(), Some(file));
        }
        for log in [
            "LaTeX Error: File `chapter1.tex' not found.",
            "./main.tex:5: I can't find file `chapter1.tex'.",
            "LaTeX Error: File `images/plot.png' not found.",
            "LaTeX Error: File `styles/mine.sty' not found.",
            "LaTeX Error: File `a\" & calc.sty' not found.",
            "LaTeX Error: File `-x.sty' not found.",
            "Output written on main.pdf (1 page).",
        ] {
            assert_eq!(missing(log), None, "{log}");
        }
    }

    #[test]
    fn chooses_the_package_that_has_the_file() {
        let output = "tlmgr.pl: package repository https://example.org (not verified: pubkey missing)\n\
            confproc:\n\ttexmf-dist/doc/latex/confproc/example/IEEEtran.bst\n\
            ieeetran:\n\ttexmf-dist/bibtex/bst/ieeetran/IEEEtran.bst\n";
        assert_eq!(package_with(output, "IEEEtran.bst").as_deref(), Some("ieeetran"));
        let output = "latex-graphics-dev:\n\ttexmf-dist/tex/latex-dev/graphics/color.sty\n\
            other:\n\ttexmf-dist/tex/x/color.sty\ncolor:\n\ttexmf-dist/tex/latex/color/color.sty\n";
        assert_eq!(package_with(output, "color.sty").as_deref(), Some("color"));
        assert_eq!(package_with("", "x.sty"), None);
    }

    #[test]
    fn notices_a_newer_tex_live() {
        assert_eq!(outdated("Local TeX Live (2026) is older than remote repository (2027).\n"), Some("2026"));
        let both = "The TeX Live versions of the local installation\nand the repository are not compatible:\n      local: 2026\n repository: 2027 (x)\n";
        assert_eq!(outdated(both), Some("2026"));
        assert_eq!(outdated("done"), None);
    }

    /// Changes the TeX installation and needs the internet, so it only runs when asked for:
    /// `cargo test -- --ignored installs`
    #[test]
    fn tries_other_servers() {
        let mut tlmgr = Tlmgr { program: Path::new("tlmgr"), texbin: Path::new(""), options: Vec::new() };
        let output = "TLPDB::from_file could not get texlive.tlpdb from: https://example.org";
        assert_eq!(tlmgr.other_server(true, output), None);
        assert_eq!(tlmgr.other_server(false, "No space left"), None);
        for mirror in MIRRORS {
            assert_eq!(tlmgr.other_server(false, output), Some(mirror));
            tlmgr.options.extend(["--repository".to_owned(), mirror.to_owned()]);
        }
        assert_eq!(tlmgr.other_server(false, output), None);
    }

    #[test]
    #[ignore]
    fn installs_what_a_document_needs() {
        let texbin = find_texbin().expect("TeX should be installed");
        let dir = std::env::temp_dir().join(format!("rustytex-packages-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let main = dir.join("main.tex");
        let text = "\\documentclass{article}\n\\usepackage{algorithm2e}\n\\usepackage{chemfig}\n\\usepackage[T1]{fontenc}\n\\usepackage{calligra}\n\\begin{document}\n{\\calligra Bonjour}\n\
            \\begin{algorithm}[H]\\KwData{x}\\end{algorithm}\n\\chemfig{A-B}\n\\end{document}\n";
        fs::write(&main, text).unwrap();
        let mut installed = Vec::new();
        let result = loop {
            let result = compile_project(&dir, &main, &texbin);
            let Some(file) = missing(&result.log) else {
                break result;
            };
            assert!(!installed.contains(&file), "{file} is still missing after installing it");
            println!("installing {file}");
            install(&texbin, &file).unwrap_or_else(|e| panic!("{file}: {e}"));
            installed.push(file);
        };
        assert!(result.ok, "{}", result.log);
        assert!(!installed.is_empty(), "the packages were there already, so nothing was tested");
        let error = install(&texbin, "no-such-package-exists.sty").unwrap_err();
        assert!(error.contains("spelled correctly"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }
}
