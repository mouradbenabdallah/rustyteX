// Saves the state of XeTeX after the preamble of a document, so that later runs do not have to
// load all packages again. A saved state is used only after a run with it gave exactly the same
// pages and notes as a normal run did.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::chapters::{RECORDER, START};
use crate::compile::{mirror_dirs, no_memory, notes, personal_tree, run_tex, run_xelatex, tex_command, xelatex_name, How, Stop};
use crate::kept::{self, Row};
use crate::project::{is_picture, is_text};

/// The names of our own files next to the saved state.
const OURS: &str = "rustytex-";
/// The name of the saved state, whatever the document is called: XeTeX for Windows does not find it
/// if there is an accent in its name.
pub const FORMAT: &str = "rustytex-state";

/// Writes the measures of XeTeX's standard font. The classes use them, for example for the
/// indentation, but a state in which the font itself is loaded cannot be saved.
const MEASURE: &str = r"\makeatletter\newwrite\o\immediate\openout\o=rustytex-measures
\def\one#1{\string\fontdimen#1\string\font=\the\fontdimen#1\font\space}
\def\measure#1{\fontsize{#1}{#1}\selectfont\immediate\write\o{\string\expandafter\string\def\string\csname
  \space rustytex@\f@size\string\endcsname{\one1\one2\one3\one4\one5\one6\one7\one8}}}
\@for\s:=5,6,7,8,9,10,10.95,12,14.4,17.28,20.74,24.88\do{\expandafter\measure\expandafter{\s}}
\immediate\closeout\o\csname @@end\endcsname
";

/// Before the preamble, in the same line as its start: the same letters in an older font format
/// stand in for the standard font, slightly scaled so that nothing else gets its measures, and `\special` commands, which are part of the first page, are collected.
const BEFORE: &str = r"\expandafter\let\expandafter\rustytex@shape\csname TU/lmr/m/n\endcsname
\chardef\rustytex@lost\tracinglostchars\tracinglostchars3 \let\rustytex@sizes\@empty
\DeclareFontShape{TU}{lmr}{m}{n}{<-5.5>s*[1.00001]cmr5<5.5-6.5>s*[1.00001]cmr6<6.5-7.5>s*[1.00001]cmr7<7.5-8.5>s*[1.00001]cmr8<8.5-9.5>s*[1.00001]cmr9<9.5-11>s*[1.00001]cmr10<11-15>s*[1.00001]cmr12<15->s*[1.00001]cmr17}{\@ifundefined{rustytex@\f@size}{\errmessage{Unknown size}}{\csname rustytex@\f@size\endcsname}\xdef\rustytex@sizes{\rustytex@sizes\noexpand\do{\f@size}}}
\let\rustytex@special\special\let\rustytex@specials\@empty\newif\ifrustytex@body
\protected\def\special#1{\ifrustytex@body\rustytex@special{#1}\else\begingroup\edef\x{\endgroup\gdef\noexpand\rustytex@specials{\unexpanded\expandafter{\rustytex@specials}\noexpand\rustytex@special{#1}}}\x\fi}
\makeatother ";

/// After the preamble: undoes `BEFORE` and makes XeTeX skip the preamble when it starts with the
/// saved state. The document is still read from its first line, so line numbers stay right.
const AFTER: &str = r"
\makeatletter
\let\special\rustytex@special\rustytex@bodytrue\tracinglostchars\rustytex@lost
\def\do#1{\global\expandafter\let\csname TU/lmr/m/n/#1\endcsname\relax}\rustytex@sizes
\global\expandafter\let\csname TU/lmr/m/n\endcsname\rustytex@shape
@PICTURES@
@RECORDER@
\begingroup\catcode`\%=14 \catcode`\^^M=12 %
\gdef\rustytex@skip{\selectfont\begingroup\catcode`\\=12 \catcode`\{=12 \catcode`\}=12 \catcode`\%=12 \catcode`\#=12 %
\catcode`\^=12 \catcode`\~=12 \catcode`\$=12 \catcode`\&=12 \catcode`\_=12 \catcode`\^^L=12 \catcode13=12 \rustytex@line}%
\gdef\rustytex@line#1^^M{\ifnum\inputlineno<@LINES@ \expandafter\rustytex@line\else\endgroup\rustytex@specials\fi}%
\endgroup
\everyjob\expandafter{\the\everyjob @START@\rustytex@skip}
\makeatother
\dump
";

/// For every picture, LaTeX searches all folders for a `.bb` file with its size. With hundreds of
/// pictures that takes longer than everything else, and nobody has such files for XeTeX.
const PICTURES: &str = r"\ifdefined\Gread@@xetex@aux\def\Gread@@xetex#1{\Gread@@xetex@aux#1}\fi";

#[derive(Clone, Copy, PartialEq)]
enum State {
    /// Saved, but not yet compared with a normal run.
    Made,
    Usable,
    Refused,
}

pub struct Preamble {
    folder: PathBuf,
    /// Everything but the files below that the state depends on.
    key: String,
    /// The files that were read, and their sizes and dates.
    files: Vec<(PathBuf, Stamp)>,
    state: State,
    /// Why it is refused, for tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub reason: String,
}

type Stamp = Option<(u64, SystemTime)>;

fn stamp(path: &Path) -> Stamp {
    let data = fs::metadata(path).ok()?;
    Some((data.len(), data.modified().ok()?))
}

/// The text before `\begin{document}`, and its number of lines.
fn split(text: &str) -> Option<(&str, usize)> {
    const BEGIN: &str = "\\begin{document}";
    let mut at = 0;
    for (i, line) in text.split_inclusive('\n').enumerate() {
        if line.starts_with(BEGIN) {
            return (i > 0 && !text.starts_with("%&")).then_some((&text[..at], i));
        }
        let code = line.split('%').next().unwrap_or("");
        if code.contains(BEGIN) {
            return None;
        }
        at += line.len();
    }
    None
}

/// Everything but the files it reads that the state depends on, and the files that do not matter.
fn key(project: &Path, root: &Path, texbin: &Path) -> Option<(String, Vec<String>)> {
    let text = fs::read_to_string(root).ok()?;
    let (preamble, _) = split(&text)?;
    let (names, others) = names(project, preamble);
    // Packages can remember the date.
    let day = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400);
    let installed = stamp(&texbin.join("../../texmf-dist/ls-R"));
    let personal = personal_tree().map(|t| stamp(&t.join("tlpkg/texlive.tlpdb")));
    Some((format!("{}\n{}\n{day} {installed:?} {personal:?}\n{names:?}\n{preamble}", root.display(), texbin.display()), others))
}

/// The files of the project that can change what the preamble does, and all others. Packages look
/// for files that may not be there, such as `hyperref.cfg`. But a picture, a chapter or a list of
/// sources matters only if it is named in the preamble, or in a file that is named there.
fn names(project: &Path, preamble: &str) -> (Vec<String>, Vec<String>) {
    let mut others: Vec<String> = crate::project::list_tree(project).into_iter().filter(|i| !i.is_dir).map(|i| i.rel).collect();
    let (mut names, mut text) = (Vec::new(), preamble.to_owned());
    loop {
        let matters = |rel: &String| {
            let name = rel.rsplit('/').next().unwrap_or(rel);
            let (stem, kind) = name.rsplit_once('.').unwrap_or((name, ""));
            let common = is_picture(name) || ["tex", "bib", "txt", "md"].iter().any(|k| kind.eq_ignore_ascii_case(k));
            !common || text.contains(stem)
        };
        let found: Vec<String> = others.extract_if(.., |rel| matters(rel)).collect();
        if found.is_empty() {
            names.sort();
            return (names, others);
        }
        for rel in found.iter().filter(|rel| is_text(rel) && !rel.ends_with(".bib")) {
            text += &String::from_utf8_lossy(&fs::read(project.join(rel)).unwrap_or_default());
        }
        names.extend(found);
    }
}

impl Preamble {
    /// Only a state that works is worth keeping.
    pub fn rows(&self) -> Vec<Row> {
        if self.state != State::Usable {
            return Vec::new();
        }
        let mut rows = vec![vec!["preamble".to_owned(), self.key.clone()]];
        for (path, stamp) in &self.files {
            let [len, time] = kept::stamp(stamp.map(|(len, time)| (len, Some(time))));
            rows.push(vec!["read".to_owned(), kept::name(path), len, time]);
        }
        rows
    }

    /// Reads what `rows` wrote.
    pub fn restore(rows: &[Row], folder: &Path) -> Option<Self> {
        let key = rows.iter().find(|r| r[0] == "preamble")?.get(1)?.clone();
        let mut files = Vec::new();
        for row in rows.iter().filter(|r| r[0] == "read") {
            let [_, path, len, time] = &row[..] else { return None };
            files.push((path.into(), kept::read_stamp(len, time).and_then(|(len, time)| Some((len, time?)))));
        }
        Some(Self { folder: folder.to_owned(), key, files, state: State::Usable, reason: String::new() })
    }

    fn fits(&self, (key, others): &(String, Vec<String>)) -> bool {
        // A new file can take the place of one that a package reads.
        let instead = |path: &Path| others.iter().any(|rel| path.file_name().is_some_and(|name| name == rel.as_str()));
        self.key == *key && self.files.iter().all(|(path, old)| stamp(path) == *old && !instead(path))
    }

    /// The folder with the saved state, if it may be used for this document.
    pub fn format(&self, project: &Path, root: &Path, texbin: &Path) -> Option<PathBuf> {
        let fits = self.state == State::Usable && self.fits(&key(project, root, texbin)?);
        fits.then(|| self.folder.clone())
    }

    /// The state turned out not to work for this document.
    pub fn refuse(&mut self) {
        self.state = State::Refused;
    }

    /// Makes or checks the saved state for a document that was just compiled in `built`.
    pub fn prepare(
        old: Option<Self>,
        folder: &Path,
        built: &Path,
        project: &Path,
        root: &Path,
        texbin: &Path,
        stop: &Stop,
    ) -> Option<Self> {
        let key = key(project, root, texbin)?;
        let mut new = match old.filter(|o| o.fits(&key)) {
            Some(old) => old,
            None => {
                let files = make(folder, built, project, root, texbin, stop);
                if stop.requested() {
                    return None;
                }
                let (files, state, reason) = match files {
                    Ok(files) => (files, State::Made, String::new()),
                    // That says nothing about the document.
                    Err(reason) if no_memory(&reason) => return None,
                    Err(reason) => (Vec::new(), State::Refused, reason),
                };
                Self { folder: folder.to_owned(), key: key.0, files, state, reason }
            }
        };
        if new.state == State::Made {
            let (same, log) = same_result(folder, built, project, root, texbin, stop);
            if !stop.requested() && !no_memory(&log) {
                new.state = if same { State::Usable } else { State::Refused };
                if !same {
                    new.reason = "The result is different.".to_owned();
                }
            }
        }
        Some(new)
    }
}

/// Copies the notes of the last run, which the next one would read.
pub fn copy_notes(folder: &Path, built: &Path) -> Option<()> {
    for (path, bytes) in notes(built) {
        fs::write(folder.join(path.strip_prefix(built).ok()?), bytes).ok()?;
    }
    Some(())
}

/// Saves the state in `folder`. Returns the files that were read, or why it cannot be saved.
fn make(folder: &Path, built: &Path, project: &Path, root: &Path, texbin: &Path, stop: &Stop) -> Result<Vec<(PathBuf, Stamp)>, String> {
    let failed = |e: std::io::Error| e.to_string();
    let began = SystemTime::now();
    let _ = fs::remove_dir_all(folder);
    fs::create_dir_all(folder).map_err(failed)?;
    mirror_dirs(project, folder, Path::new(""), 0);
    copy_notes(folder, built).ok_or("The notes could not be copied.")?;
    let job = root.file_stem().unwrap_or_default().to_string_lossy();
    let text = fs::read_to_string(root).map_err(failed)?;
    let (preamble, lines) = split(&text).ok_or("No preamble.")?;
    let run = |options: &[&str], input: &[&str]| -> Result<(), String> {
        let mut command = tex_command(&texbin.join(xelatex_name()), texbin);
        command.args(["-interaction=nonstopmode", "-halt-on-error", "-no-shell-escape", "-recorder"]).args(options);
        command.arg(format!("-output-directory={}", folder.display())).args(input).current_dir(project);
        let (code, output, _) = run_tex(command, &folder.join("__run.log"), stop);
        if code == Some(0) {
            Ok(())
        } else {
            Err(output)
        }
    };
    let read = |kind: &str| String::from_utf8_lossy(&fs::read(folder.join(format!("{job}.{kind}"))).unwrap_or_default()).into_owned();
    let log = || read("log");
    fs::write(folder.join("rustytex-measure.tex"), MEASURE).map_err(failed)?;
    run(&["-no-pdf"], &["rustytex-measure.tex"])?;
    let measures = fs::read_to_string(folder.join("rustytex-measures.tex")).map_err(failed)?;
    let own_sizes = crate::project::list_tree(project).iter().any(|i| i.rel.to_ascii_lowercase().ends_with(".bb"));
    let after = AFTER
        .replace("@LINES@", &lines.to_string())
        .replace("@PICTURES@", if own_sizes { "" } else { PICTURES })
        .replace("@RECORDER@", RECORDER)
        .replace("@START@", START);
    let before = format!("\\makeatletter {measures}{BEFORE}").replace(['\r', '\n'], " ");
    fs::write(folder.join("rustytex-preamble.tex"), format!("{before}{preamble}{after}")).map_err(failed)?;
    run(&["-ini", &format!("-jobname={job}")], &["&xelatex", "rustytex-preamble.tex"])?;
    fs::rename(folder.join(format!("{job}.fmt")), folder.join(format!("{FORMAT}.fmt"))).map_err(failed)?;
    // Files that stay open and programs that ran are not part of a saved state.
    let log = log();
    if log.contains("runsystem(") || log.contains("runpopen(") {
        return Err("It runs a program.".to_owned());
    }
    let record = read("fls");
    let mut files: Vec<PathBuf> = Vec::new();
    for line in record.lines() {
        if let Some(written) = line.strip_prefix("OUTPUT ") {
            let name = Path::new(written).file_name().unwrap_or_default().to_string_lossy();
            if ![".log", ".fmt"].iter().any(|kind| name == format!("{job}{kind}")) {
                return Err(format!("It writes {name}."));
            }
        } else if let Some(read) = line.strip_prefix("INPUT ") {
            let path = project.join(read);
            if path.starts_with(folder) {
                // The notes change in every run.
                if !path.file_name().unwrap_or_default().to_string_lossy().starts_with(OURS) {
                    return Err(format!("It reads {read}."));
                }
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    files.dedup();
    let files: Vec<_> = files.into_iter().map(|p| (stamp(&p), p)).map(|(s, p)| (p, s)).collect();
    // A file that changed in the meantime may have been read before or after that.
    match files.iter().find(|(_, s)| !s.is_some_and(|(_, changed)| changed < began)) {
        Some((path, _)) => Err(format!("{} changed.", path.display())),
        None => Ok(files),
    }
}

/// The pages in an XDV file, without the date, and with fonts numbered in the order of their use.
/// The numbers of XeTeX depend on which fonts were loaded before.
fn pages(xdv: &[u8]) -> Option<Vec<u8>> {
    let number = |bytes: &[u8]| bytes.iter().fold(0, |n, b| (n << 8) | usize::from(*b));
    let mut fonts: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    let mut at = 15 + usize::from(*xdv.get(14)?);
    loop {
        let code = *xdv.get(at)?;
        let field = |from: usize, len: usize| xdv.get(at + from..at + from + len).map(number);
        let use_font = |n: usize, out: &mut Vec<u8>| {
            out.push(235);
            out.extend(fonts.iter().rposition(|f| *f == n)?.to_be_bytes());
            Some(())
        };
        // The length of the parameters, by the DVI standard and XeTeX's additions to it.
        let len = match code {
            0..=127 | 138 | 140..=142 | 147 | 152 | 161 | 166 => 0,
            128..=131 | 133..=136 | 143..=146 | 148..=151 | 153..=156 | 157..=160 | 162..=165 | 167..=170 => {
                usize::from([128, 133, 143, 148, 153, 157, 162, 167].into_iter().rfind(|base| *base <= code).map(|base| code - base + 1)?)
            }
            132 | 137 => 8,
            139 => {
                // The rest is the place of the previous page in the file.
                out.extend(xdv.get(at..at + 41)?);
                at += 45;
                continue;
            }
            171..=234 => {
                use_font(usize::from(code) - 171, &mut out)?;
                at += 1;
                continue;
            }
            235..=238 => {
                let len = usize::from(code) - 234;
                use_font(field(1, len)?, &mut out)?;
                at += 1 + len;
                continue;
            }
            239..=242 => {
                let len = usize::from(code) - 238;
                len + field(1, len)?
            }
            243..=246 | 252 => {
                let id = if code == 252 { 4 } else { usize::from(code) - 242 };
                let rest = if code == 252 {
                    let flags = field(9, 2)?;
                    let extra = [0x0200, 0x1000, 0x2000, 0x4000].iter().filter(|f| flags & **f != 0).count();
                    4 + 2 + 1 + field(11, 1)? + 4 + 4 * extra
                } else {
                    12 + 2 + field(id + 13, 1)? + field(id + 14, 1)?
                };
                fonts.push(field(1, id)?);
                out.push(243);
                out.extend(xdv.get(at + 1 + id..at + 1 + id + rest)?);
                at += 1 + id + rest;
                continue;
            }
            253 => 6 + 10 * field(5, 2)?,
            254 => {
                let text = 2 + 2 * field(1, 2)?;
                text + 6 + 10 * field(text + 5, 2)?
            }
            // The end of the pages.
            248 => return Some(out),
            _ => return None,
        };
        out.extend(xdv.get(at..at + 1 + len)?);
        at += 1 + len;
    }
}

/// Whether a run with the saved state gives what the normal run in `built` gave, and its log.
fn same_result(folder: &Path, built: &Path, project: &Path, root: &Path, texbin: &Path, stop: &Stop) -> (bool, String) {
    let (Some(job), Ok(relative)) = (root.file_stem(), root.strip_prefix(project)) else {
        return (false, String::new());
    };
    if copy_notes(folder, built).is_none() {
        return (false, String::new());
    }
    let relative = PathBuf::from(relative.to_string_lossy().replace('\\', "/"));
    let (code, log, _) = run_xelatex(
        texbin,
        project,
        folder,
        &relative,
        &folder.join("__run.log"),
        &How { format: Some(folder), ..Default::default() },
        stop,
    );
    let inside = |folder: &Path| -> Vec<(PathBuf, Vec<u8>)> {
        let ours = |p: &Path| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(OURS));
        let found = notes(folder).into_iter().filter(|(path, _)| !ours(path));
        found.filter_map(|(path, bytes)| Some((path.strip_prefix(folder).ok()?.to_owned(), bytes))).collect()
    };
    let job = job.to_string_lossy();
    let [normal, saved] = [built, folder].map(|f| pages(&fs::read(f.join(format!("{job}.xdv"))).ok()?));
    (code == Some(0) && normal.is_some() && normal == saved && inside(built) == inside(folder), log)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_end_of_the_preamble() {
        let text = "\\documentclass{article}\r\n% \\begin{document}\r\n\\begin{document}\r\nHi";
        assert_eq!(split(text), Some(("\\documentclass{article}\r\n% \\begin{document}\r\n", 2)));
        for text in ["\\begin{document}", "x\ny \\begin{document}\n\\begin{document}", "%&other\nx\n\\begin{document}", "x\n"] {
            assert_eq!(split(text), None, "{text}");
        }
    }

    #[test]
    fn only_files_that_the_preamble_can_notice_matter() {
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-names");
        fs::create_dir_all(dir.join("images")).unwrap();
        for (name, text) in [
            ("main.tex", ""),
            ("mine.sty", "\\IfFileExists{crest}{}{}"),
            ("settings.tex", "\\input{colors}"),
            ("colors.tex", "\\newcommand{\\logo}{logo}"),
            ("refs.bib", "photo"),
            ("chapter-1.tex", ""),
            ("images/photo.jpg", ""),
            ("images/logo.png", ""),
            ("crest.pdf", ""),
            ("hyperref.cfg", ""),
        ] {
            fs::write(dir.join(name), text).unwrap();
        }
        let (matter, others) = names(&dir, "\\input{settings}\\addbibresource{refs.bib}");
        assert_eq!(matter, ["colors.tex", "crest.pdf", "hyperref.cfg", "images/logo.png", "mine.sty", "refs.bib", "settings.tex"]);
        assert_eq!(others, ["images/photo.jpg", "chapter-1.tex", "main.tex"]);
        let state = |files: &[&str]| {
            let files = files.iter().map(|name| (Path::new("tex").join(name), None)).collect();
            Preamble { folder: PathBuf::new(), key: "k".into(), files, state: State::Usable, reason: String::new() }
        };
        let now = ("k".to_owned(), others);
        assert!(state(&["article.cls", "photo.jpg"]).fits(&now));
        assert!(!state(&["article.cls", "chapter-1.tex"]).fits(&now), "TeX would take the one in the project");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn compares_pages_without_dates_and_font_numbers() {
        let file = |date: &[u8], font: u8, letter: u8| {
            let mut out = vec![0; 14];
            out.push(date.len() as u8);
            out.extend(date);
            out.push(139);
            out.extend([0; 40]);
            out.extend([font; 4]);
            out.extend([243, font, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, b'f', 171 + font, letter, 239, 2, b'h', b'i', 140, 248]);
            pages(&out)
        };
        assert!(file(b"1", 5, 65).is_some());
        assert_eq!(file(b"1", 5, 65), file(b"22", 9, 65));
        assert_ne!(file(b"1", 5, 65), file(b"1", 5, 66));
        assert_eq!(pages(&[0; 20]), None);
    }
}
