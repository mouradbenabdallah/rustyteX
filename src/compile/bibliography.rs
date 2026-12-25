// Sources: when BibTeX or Biber has to run, and what it says.

use super::*;

/// BibTeX and Biber cannot open every file: accents are a problem on Windows, and characters such as
/// `$` everywhere. This makes a folder in which everything they need has a simple name, and the
/// document is called `b`. Returns the folder, and the real names of the .bib files.
pub fn plain_names(project: &Path, out_dir: &Path, job: &str, biber: bool) -> Option<(PathBuf, Vec<String>)> {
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
pub fn bibtex_lines(out_dir: &Path, name: &str, depth: usize, lines: &mut Vec<String>) {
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
pub fn run_bibliography(texbin: &Path, project: &Path, out_dir: &Path, job: &str, stop: &Stop) -> Option<String> {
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
    let shown = if tool == "biber" { "Biber" } else { "BibTeX" };
    match outcome {
        Ok((_, true)) => log.push_str(&format!("\n{tool} timed out.\n")),
        Ok(_) => log.push_str(&needs_library(shown, &log).unwrap_or_default()),
        Err(e) => log.push_str(&not_started(shown, &e)),
    }
    Some(log)
}

/// The files that LaTeX writes in one run and reads in the next.
pub type Notes = std::collections::BTreeMap<PathBuf, Vec<u8>>;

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
pub fn bibliography_input(notes: &Notes, project: &Path) -> Vec<u8> {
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
pub fn blames_notes(log: &str) -> bool {
    let kinds = [".aux:", ".toc:", ".out:", ".bbl:", ".lof:", ".lot:", ".nav:"];
    log.contains("File ended while scanning") || log.lines().any(|l| kinds.iter().any(|k| l.contains(k)))
}
