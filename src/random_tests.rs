// Feeds broken and strange text to everything that reads text, because a crash costs the user text.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::{format, highlight, latex, math, packages, project, search, spell, synctex, table, templates, visual};

const PIECES: &[&str] = &[
    "\\begin{itemize}\n",
    "  \\item ",
    "\\end{itemize}",
    "\\begin{tabular}{l|r}",
    "a & b \\\\\n",
    "\\hline",
    "\\end{tabular}",
    "\\section{",
    "\\section*",
    "\\textbf{",
    "\\emph{",
    "}",
    "{",
    "[",
    "]",
    "$",
    "$$",
    "\\(",
    "\\)",
    "\\[",
    "\\]",
    "%",
    "\n\n",
    "\r\n",
    "\r\n\r\n",
    "\n",
    "\\",
    "\\\\",
    "\\cite{",
    "\\ref{",
    "\\label{",
    "\\input{",
    "\\begin{",
    "\\end{",
    "\\begin{document}",
    "\\end{document}",
    "\\begin{align*}",
    "\\end{align*}",
    "\\includegraphics[width=3cm]{",
    "\\begin{figure}",
    "\\end{figure}",
    "\\caption{",
    "\\begin{frame}{",
    "\\href{",
    "\\maketitle",
    "\\title{",
    "\\usepackage[french]{babel}",
    "\\documentclass{",
    "\\newcommand{\\",
    "@book{",
    "title = {",
    ",",
    "=",
    "~",
    "*",
    " ",
    "\t",
    "word",
    "été",
    "l’œuvre",
    "I\u{307}",
    "e\u{301}\u{302}",
    "العربية",
    "👩‍👩‍👧",
    "\u{a0}",
    "\u{202f}",
    "\u{feff}",
    "\0",
    "ß",
    "İ",
    "ﬀ",
    "日本",
    "Input:1:",
    "./main.tex:",
    "12:",
    "! ",
    "(1,3:5,6:7,8,9\n",
    "g1,3:4,5\n",
    ")\n",
    "{1\n",
    "LaTeX Error: File `",
    "' not found",
    "Font \\x=",
    "nan",
    "99999999999999999999",
];

/// A small generator of numbers that are the same in every run.
pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % limit.max(1)
    }

    /// Any place where a letter starts or ends.
    pub fn place(&mut self, text: &str) -> usize {
        let at = self.below(text.len() + 1);
        (0..=at).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0)
    }

    pub fn text(&mut self, pieces: usize) -> String {
        let real = include_str!("../assets/templates/lab-report/main.tex");
        let mut out = String::new();
        for _ in 0..pieces {
            match self.below(12) {
                0 => {
                    let (a, b) = (self.place(real), self.place(real));
                    out.push_str(&real[a.min(b)..a.max(b).min(a.min(b) + 200)]);
                }
                1 => out.push_str(&PIECES[self.below(PIECES.len())].repeat(1 + self.below(30))),
                _ => out.push_str(PIECES[self.below(PIECES.len())]),
            }
        }
        out
    }
}

/// Runs everything that reads text. Returns the slowest part.
fn read_all(text: &str, random: &mut Random) -> (Duration, &'static str) {
    let mut slowest = (Duration::ZERO, "");
    let mut timed = |name, work: &mut dyn FnMut()| {
        let start = Instant::now();
        work();
        slowest = slowest.max((start.elapsed(), name));
    };
    let (a, b) = (random.place(text), random.place(text));
    let range = a.min(b)..a.max(b);
    let info = latex::scan(text, false);
    let files = BTreeMap::from([("main.tex".to_owned(), info), ("b.bib".to_owned(), latex::scan(text, true))]);
    timed("scan", &mut || drop(latex::scan(text, false)));
    timed("scan bib", &mut || drop(latex::scan(text, true)));
    timed("outline", &mut || drop(latex::outline(&files, "main.tex")));
    timed("complete", &mut || drop(latex::complete(text, a, &files, &["é.png".into(), "x.tex".into()])));
    timed("prose", &mut || highlight::prose(text).into_iter().for_each(|r| assert!(text.get(r).is_some())));
    timed("colors", &mut || {
        let count = text.split('\n').count();
        let (a, b) = (random.below(count), random.below(count + 3));
        highlight::check(text, a.min(b)..a.max(b));
    });
    timed("formulas", &mut || {
        for f in math::formulas(text) {
            math::normalized(text, &f);
        }
    });
    timed("preamble", &mut || drop(math::preamble(text)));
    timed("visual", &mut || visual::check(text, Some(range.clone())));
    timed("format", &mut || {
        let mut edits = vec![
            format::wrap(text, range.clone(), "emph"),
            format::set_heading(text, range.clone(), "section"),
            format::set_heading(text, range.clone(), ""),
            format::list(text, range.clone(), "itemize"),
            format::formula(text, range.clone(), true),
            format::link(text, range.clone()),
            format::figure(text, range.clone(), "é/ü.png"),
        ];
        edits.extend(format::next_item(text, a));
        edits.extend(format::need_package(text, "x"));
        for edit in edits {
            assert!(text.get(edit.range).is_some() && edit.insert.get(edit.select).is_some());
        }
        format::heading_at(text, a);
        assert!(text.get(format::in_body(text, range.clone())).is_some());
    });
    timed("table", &mut || {
        table::inside(text, a);
        if let Some((mut table, range)) = table::Table::at(text, a) {
            assert!(text.get(range).is_some());
            table.to_latex(true);
            table.remove_column(0);
        }
        table::Table::new(2, 2).paste(
            &text[..text.len().min(300) - (0..4).find(|n| text.is_char_boundary(text.len().min(300) - n)).unwrap()],
            1,
            1,
        );
    });
    timed("search", &mut || {
        for query in ["é", "i\u{307}", "\\", "ss"] {
            for case in [true, false] {
                assert!(search::find_all(text, query, case).into_iter().all(|r| text.get(r).is_some()));
                search::replace_all(text, query, "ü", case);
            }
        }
    });
    timed("synctex", &mut || {
        let sync = synctex::SyncTex::parse(text, Path::new("/é"));
        sync.source_at(0, 1.0, 1.0);
        sync.place_of("main.tex", 3);
    });
    timed("log", &mut || {
        super::help::problems(text, std::path::Path::new("no-such-folder"), "main.tex");
        packages::missing(text);
    });
    timed("language", &mut || {
        spell::is_french(text);
    });
    drop(project::sanitize_project_name(text));
    slowest
}

#[test]
fn strange_text_never_crashes_or_hangs() {
    let mut random = Random(0x5EED_CAFE);
    let seconds = std::env::var("RUSTYTEX_FUZZ_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(2);
    let start = Instant::now();
    let mut count = 0;
    while start.elapsed() < Duration::from_secs(seconds) {
        let size = 1 + random.below(40);
        let text = random.text(size);
        read_all(&text, &mut random);
        count += 1;
    }
    println!("{count} texts");
}

#[test]
fn deep_and_long_text_is_read_quickly() {
    let mut random = Random(7);
    let mut slow = Vec::new();
    // Every one of these once took time that grew with the square of the length, or filled the stack.
    let size = if std::env::var_os("RUSTYTEX_FUZZ_SECONDS").is_some() { 1 << 20 } else { 30_000 };
    for piece in [
        "\\emph{",
        "\\section{a ",
        "\\begin{itemize}",
        "\\begin{x}",
        "\\(",
        "\\a{",
        "$x$ é ",
        "{",
        "[",
        "word été ",
        "\\item[",
        "\\begin{align}",
        "%",
        "\\\\",
        "\r\n",
        "\\maketitle ",
        "\\input{a}",
    ] {
        let text = piece.repeat(size / piece.len());
        let start = Instant::now();
        let (time, name) = read_all(&text, &mut random);
        println!("{piece:?}: {:?}, slowest {name} {time:?}", start.elapsed());
        if time > Duration::from_secs(3) {
            slow.push(format!("{piece:?}: {name} took {time:?}"));
        }
    }
    assert!(slow.is_empty(), "{slow:?}");
}

/// A PDF with one page of the given size.
fn pdf(width: &str, height: &str, content: &str) -> Vec<u8> {
    format!(
        "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
         3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 {width} {height}]/Contents 4 0 R>>endobj\n\
         4 0 obj<</Length {}>>stream\n{content}\nendstream endobj\ntrailer<</Root 1 0 R>>\n",
        content.len()
    )
    .into_bytes()
}

/// Draws a page, and fails if the picture is too large for a graphics card.
fn draw(bytes: Vec<u8>, width: u32) -> Result<(), String> {
    let bytes = std::sync::Arc::new(bytes);
    crate::pdf::Document::open(bytes.to_vec())?;
    let page = crate::pdf::render_page(bytes, 0, width)?;
    assert!(page.size[0] <= 4096 && page.size[1] <= 4096, "{:?}", page.size);
    Ok(())
}

#[test]
fn damaged_pdfs_and_pictures_are_refused() {
    draw(pdf("200", "100", "1 0 0 rg 10 10 50 50 re f"), 400).unwrap();
    for (w, h) in [("16000", "20"), ("1e6", "1e6"), ("0", "0"), ("-5", "9"), ("99999999999", "1"), ("1", "99999999999"), ("nan", "x")] {
        let _ = draw(pdf(w, h, "1 0 0 rg 0 0 50 50 re f"), 64_000);
    }
    let mut files = vec![
        ("pdf".to_owned(), pdf("200", "100", "q 1 0 0 rg 10 10 50 50 re f Q BT (x) Tj ET")),
        ("png".into(), templates::find("cv").unwrap().preview().unwrap().into_owned()),
    ];
    // Own files can be tested too: RUSTYTEX_FILES is a folder.
    for entry in std::env::var_os("RUSTYTEX_FILES").into_iter().flat_map(|d| std::fs::read_dir(d).unwrap()).flatten() {
        let kind = entry.path().extension().unwrap().to_string_lossy().into_owned();
        files.push((kind, std::fs::read(entry.path()).unwrap()));
    }
    let mut random = Random(99);
    let start = Instant::now();
    let rounds = if files.len() > 2 { 60 } else { 30 };
    let mut slowest = Duration::ZERO;
    for (kind, good) in &files {
        for round in 0..rounds {
            let mut bad = good.clone();
            if round % 3 == 0 {
                bad.truncate(random.below(good.len()));
            }
            for _ in 0..1 + random.below(20) {
                let at = random.below(bad.len());
                if let Some(byte) = bad.get_mut(at) {
                    *byte = random.below(256) as u8;
                }
            }
            let began = Instant::now();
            if kind == "pdf" {
                let _ = draw(bad, 600);
            } else {
                let _ = visual::decode(&bad, 1600);
            }
            slowest = slowest.max(began.elapsed());
        }
    }
    println!("{} files, {:?}, slowest {slowest:?}", files.len(), start.elapsed());
}
