// Tests that compile real documents. Without TeX on the computer, they do nothing.

mod documents;
mod drafts;
mod programs;
mod timing;

use super::*;
use std::sync::Mutex;

pub fn four_at_a_time<T: Sync>(items: &[T], work: impl Fn(&T) + Sync) {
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

/// Pages of a document as they look, for comparing.
pub fn drawn(document: &Document) -> Vec<Vec<u8>> {
    (0..document.pages.len()).map(|page| document.image(page, 300).unwrap()).collect()
}

pub fn compile_files(tag: &str, files: &[(&str, &str)], root: &str) -> Option<CompileResult> {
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

pub fn long_report() -> Vec<(String, String)> {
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
pub fn complete(folder: &mut BuildFolder, dir: &Path, texbin: &Path) -> Document {
    let files = chapters::files(dir);
    let result = compile_in(folder, dir, &dir.join("main.tex"), texbin, &Stop::default());
    assert!(result.ok, "{}", result.log);
    let document = Document::open(result.pdf.unwrap()).unwrap();
    folder.remember(document.clone(), result.sync.as_ref(), files, 9999);
    document
}
