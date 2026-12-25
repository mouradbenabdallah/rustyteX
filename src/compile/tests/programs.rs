// Finding and starting TeX, and what is said when that does not work.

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
    let output = "/tmp/par/biber: error while loading shared libraries: libcrypt.so.1: cannot open shared object file: No such file";
    let missing = needs_library("Biber", output).unwrap();
    assert!(missing.contains("Biber could not be started, because libcrypt.so.1 is missing. Install libxcrypt-compat with"), "{missing}");
    assert!(needs_library("Biber", "INFO - This is Biber 2.20").is_none());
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
