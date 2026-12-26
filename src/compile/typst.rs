// Typst compilation and diagnostic parsing.

use super::*;
use crate::help::Problem;

pub fn typst_name() -> &'static str {
    if cfg!(windows) {
        "typst.exe"
    } else {
        "typst"
    }
}

/// Finds the `typst` CLI executable on this computer.
pub fn find_typst() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(path) = std::env::var("TYPST") {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Some(p);
        }
        candidates.push(p.join(typst_name()));
    }
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).filter(|p| p.is_absolute()).map(|p| p.join(typst_name())));
    }
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from) {
        candidates.push(home.join(".cargo/bin").join(typst_name()));
    }
    if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            candidates.push(local.join("Microsoft/WinGet/Links").join(typst_name()));
        }
    } else if cfg!(target_os = "macos") {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/run/current-system/sw/bin", "/usr/bin"] {
            candidates.push(PathBuf::from(dir).join(typst_name()));
        }
    } else {
        for dir in ["/usr/local/bin", "/usr/bin"] {
            candidates.push(PathBuf::from(dir).join(typst_name()));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// Compiles a Typst document to PDF using the `typst` CLI.
pub fn compile_typst(folder: &mut BuildFolder, project: &Path, root: &Path, stop: &Stop) -> CompileResult {
    let started = Instant::now();
    let fail = |status: i32, log: String| CompileResult {
        ok: false,
        status,
        passes: 0,
        log,
        pdf: None,
        sync: None,
        elapsed_ms: started.elapsed().as_millis(),
    };
    let Some(program) = find_typst() else {
        let msg = if cfg!(target_os = "macos") {
            "Typst is not installed. Install it with `brew install typst` or from typst.app."
        } else {
            "Typst is not installed. Install it from typst.app or with your package manager."
        };
        return fail(-2, own_line("Typst", msg));
    };
    let out_dir = &folder.path;
    if let Err(e) = fs::create_dir_all(out_dir) {
        return fail(-1, cannot_save(&e));
    }
    let pdf_path = out_dir.join("typst.pdf");
    let log_path = out_dir.join("__typst.log");
    let start = || {
        let out = File::create(&log_path)?;
        let err = out.try_clone()?;
        let mut cmd = quiet_command(&program);
        cmd.args(["compile", "--diagnostic-format", "short", "--root"])
            .arg(project)
            .arg(root)
            .arg(&pdf_path)
            .current_dir(project)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .spawn()
    };
    let mut child = match start() {
        Ok(child) => child,
        Err(e) => return fail(-1, not_started("Typst", &e)),
    };
    let (code, timed_out) = loop {
        if stop.requested() {
            let _ = child.kill();
            let _ = child.wait();
            return fail(-1, format!("{}\nCompilation stopped.\n", read_lossy(&log_path)));
        }
        match child.try_wait() {
            Ok(Some(status)) => break (status.code(), false),
            Ok(None) if started.elapsed() < TIMEOUT => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break (None, true);
            }
        }
    };
    let mut log = read_lossy(&log_path);
    if timed_out {
        log.push_str("\nTypst timed out.\n");
    }
    let ok = code == Some(0) && !timed_out;
    let pdf = ok.then(|| fs::read(&pdf_path).ok()).flatten();
    CompileResult {
        ok: ok && pdf.is_some(),
        status: code.unwrap_or(-1),
        passes: 1,
        log,
        pdf,
        sync: None,
        elapsed_ms: started.elapsed().as_millis(),
    }
}

/// Parses `typst compile --diagnostic-format short` output into `Problem` items.
pub fn problems(log: &str) -> Vec<Problem> {
    let mut out = Vec::new();
    for line in log.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some((_, text)) = own_message(line) {
            let (title, advice) = text.split_once(". ").unwrap_or((text.trim_end_matches('.'), ""));
            out.push(Problem { advice: advice.to_owned(), ..title.into() });
            continue;
        }
        // Short format: `file.typ:line:col: error: message` or `warning: message`
        let (place, kind, msg) = if let Some((loc, rest)) = line.split_once(": error: ") {
            (parse_loc(loc), false, rest)
        } else if let Some((loc, rest)) = line.split_once(": warning: ") {
            (parse_loc(loc), true, rest)
        } else if let Some(rest) = line.strip_prefix("error: ") {
            (None, false, rest)
        } else if let Some(rest) = line.strip_prefix("warning: ") {
            (None, true, rest)
        } else {
            continue;
        };
        out.push(Problem { place, title: msg.trim().to_owned(), advice: String::new(), fix: None, warning: kind, raw: line.to_owned() });
    }
    out
}

fn parse_loc(loc: &str) -> Option<(String, usize)> {
    let (file_and_line, _col) = loc.rsplit_once(':')?;
    let (file, line) = file_and_line.rsplit_once(':')?;
    let number = line.parse::<usize>().ok()?;
    Some((file.trim_start_matches("./").replace('\\', "/"), number))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_short_typst_diagnostics() {
        let log = "main.typ:12:5: error: unknown variable: foo\nchapters/intro.typ:3:1: warning: unused import\n";
        let found = problems(log);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].place, Some(("main.typ".into(), 12)));
        assert!(!found[0].warning);
        assert_eq!(found[0].title, "unknown variable: foo");
        assert_eq!(found[1].place, Some(("chapters/intro.typ".into(), 3)));
        assert!(found[1].warning);
    }
}
