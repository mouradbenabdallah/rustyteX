// How long compiling takes. These run only when asked for: cargo test --release times_ -- --ignored --nocapture

use super::*;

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
        .map(|i| format!("@book{{source{i}, author={{Name, First{i}}}, title={{Book {i}}}, publisher={{House}}, year={{{}}}}}\n", 2000 + i))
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
            let wave =
                |k: u32| ((f64::from(x * k + seed % 700) / 210.0).sin() * 50.0 + (f64::from(y * k) / 160.0).cos() * 50.0 + 110.0) as u32;
            image::Rgb([1, 2, 3].map(|k| (wave(k) + noise(x, y) / 9).min(255) as u8))
        })
    } else {
        image::RgbImage::from_fn(1366, 768, |x, y| {
            let (column, row) = (x / 171, y / 24);
            let letters = y % 24 > 8 && y % 24 < 19 && x % 171 > 12 && x % 171 < 40 + noise(column, row) / 2 && noise(x / 2, y / 2) > 110;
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
