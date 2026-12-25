// Whole documents: pages, sources, templates and mistakes.

use super::*;
use crate::templates::Template;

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

#[test]
fn shows_the_pages_around_a_mistake() {
    let Some(texbin) = find_texbin() else {
        return;
    };
    let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-partial");
    fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.tex");
    let text = |line: &str| {
        format!(
            "\\documentclass{{article}}\n\\begin{{document}}\n\\section{{One}}\\label{{a}}\n{line}\nSee \\ref{{a}}.\n\\end{{document}}\n"
        )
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
    let mut documents: Vec<Document> = crate::templates::built_in().iter().map(|t| (t.name.clone(), texts(t, "Title"), None)).collect();
    for (name, text, used) in [("rapport é", report, true), ("color", color, true), ("writes", writes, false), ("native", native, false)] {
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
        println!("{name}: saved {saved}, first {} ms, preparing {prepared} ms, again {} ms {reason}", normal.elapsed_ms, again.elapsed_ms);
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

/// The files of a template that are text.
fn texts(template: &Template, title: &str) -> Vec<(String, String)> {
    template
        .files(title)
        .unwrap()
        .into_iter()
        .filter_map(|(name, bytes)| Some((name, String::from_utf8(bytes.into_owned()).ok()?)))
        .collect()
}

/// Compiles a new project from this template.
fn compile_template(template: &Template, title: &str) -> Option<CompileResult> {
    let texbin = find_texbin()?;
    let dir = crate::project::unique_dir(&std::env::temp_dir(), &format!("rustytex-template-{}", template.id));
    template.create(&dir, title).unwrap();
    let result = compile_project(&dir, &dir.join("main.tex"), &texbin);
    let _ = fs::remove_dir_all(dir);
    Some(result)
}

#[test]
fn every_template_compiles() {
    let compile = |template: Template| std::thread::spawn(move || (compile_template(&template, "R&D 100% test_1"), template.name));
    let threads: Vec<_> = crate::templates::built_in().into_iter().map(compile).collect();
    for thread in threads {
        let (result, name) = thread.join().unwrap();
        assert!(result.as_ref().is_none_or(|r| r.ok), "{name}:\n{}", result.unwrap().log);
    }
}

/// Makes preview.png for the templates that have none: cargo test --release draws_missing -- --ignored
#[test]
#[ignore]
fn draws_missing_template_pictures() {
    for template in crate::templates::built_in().into_iter().filter(|t| t.preview().is_none()) {
        let result = compile_template(&template, &template.name).expect("This needs TeX");
        let page = crate::pdf::render_page(std::sync::Arc::new(result.pdf.expect(&result.log)), 0, 280).unwrap();
        let [width, height] = page.size.map(|n| n as u32);
        let colors: Vec<u8> = page.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/templates").join(&template.id).join("preview.png");
        image::save_buffer(&path, &colors, width, height, image::ExtendedColorType::Rgb8).unwrap();
        println!("{}", path.display());
    }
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
    let dark: Vec<(f32, f32)> = (0..width * height).filter(ink).map(|i| ((i % width) as f32 / scale, (i / width) as f32 / scale)).collect();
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

/// Documents from other systems often ask for fonts like this.
#[test]
fn finds_fonts_of_tex_by_their_names() {
    let Some(texbin) = find_texbin() else {
        return;
    };
    let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-fonts");
    fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.tex");
    let text =
        "\\documentclass{article}\n\\usepackage{fontspec}\n\\setmainfont{TeX Gyre Termes}\n\\begin{document}\nHello\n\\end{document}\n";
    fs::write(&main, text).unwrap();
    let result = compile_project(&dir, &main, &texbin);
    assert!(result.ok, "{}", result.log);
    let _ = fs::remove_dir_all(dir);
}

/// Windows and other programs delete old files that nobody seems to need, also while the app is open.
#[test]
fn works_after_a_cleanup_of_its_files() {
    let Some(texbin) = find_texbin() else {
        return;
    };
    let rounds = std::env::var("ROUNDS").map_or(2, |n| n.parse().unwrap());
    four_at_a_time(&[1, 2, 3, 4], |seed| {
        let base = crate::project::unique_dir(&std::env::temp_dir(), &format!("rustytex-cleanup-{seed}"));
        let (dir, home) = (base.join("Report"), base.join("builds"));
        fs::create_dir_all(dir.join("part 3")).unwrap();
        for (name, text) in long_report() {
            fs::write(
                dir.join(name),
                text.replace("\\input{end}", "\\cite{one}\\bibliographystyle{plain}\\bibliography{refs}\\input{end}"),
            )
            .unwrap();
        }
        fs::write(dir.join("refs.bib"), "@book{one, title={A book}, author={A. Person}, year=2001, publisher={P}}").unwrap();
        image::RgbaImage::from_pixel(30, 20, image::Rgba([200, 30, 30, 120])).save(dir.join("a.png")).unwrap();
        let first = fs::read_to_string(dir.join("c1.tex")).unwrap() + "\\includegraphics{a.png}\n";
        fs::write(dir.join("c1.tex"), &first).unwrap();
        let (main, stop) = (dir.join("main.tex"), Stop::default());
        let mut folder = BuildFolder::lasting(home.clone());
        folder.open(&dir, &main);
        let expected = drawn(&complete(&mut folder, &dir, &texbin));
        let mut random = *seed;
        let mut dice = |sides: u32| {
            random = random * 1_103_515_245 % 2_147_483_647 + 12_345;
            (random >> 7) as u32 % sides
        };
        for round in 0..rounds {
            folder.prepare(&dir, &main, &texbin, &stop);
            if dice(2) == 0 {
                // Between two starts of the app.
                drop(folder);
                folder = BuildFolder::lasting(home.clone());
            }
            let share = dice(4);
            let gone = delete_some(&home, &mut |_| dice(4) <= share);
            folder.open(&dir, &main);
            fs::write(dir.join("c1.tex"), format!("{first}% {round}\n")).unwrap();
            if dice(2) == 0 {
                folder.draft(&dir, &main, &texbin, &stop);
            }
            let result = compile_in(&mut folder, &dir, &main, &texbin, &stop);
            assert!(result.ok, "{seed}/{round} without {gone:?}\n{}", result.log);
            assert!(drawn(&Document::open(result.pdf.unwrap()).unwrap()) == expected, "{seed}/{round}: other pages without {gone:?}");
        }
        drop(folder);
        let _ = fs::remove_dir_all(base);
    });
}

fn delete_some(folder: &Path, choose: &mut dyn FnMut(&Path) -> bool) -> Vec<String> {
    let mut gone = Vec::new();
    for path in fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()) {
        if path.is_dir() {
            gone.extend(delete_some(&path, choose));
        } else if choose(&path) && fs::remove_file(&path).is_ok() {
            gone.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    gone
}
