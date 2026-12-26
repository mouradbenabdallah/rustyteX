// Explains what TeX complains about in simple words, and offers to repair it.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::compile::own_message;
use crate::format::need_package;
use crate::images;
use crate::latex::joined;
use crate::pictures::{CUT, TURNED};
use crate::project::{is_picture, is_text, list_tree};
use crate::store::reason;

#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub place: Option<(String, usize)>,
    /// What is wrong.
    pub title: String,
    /// What to do about it. May be empty.
    pub advice: String,
    pub fix: Option<Fix>,
    /// The PDF was made, but something in it is not right.
    pub warning: bool,
    /// What TeX said, for people who want to search for it.
    pub raw: String,
}

/// A repair that the user can choose.
#[derive(Clone, Debug, PartialEq)]
pub struct Fix {
    pub label: String,
    pub change: Change,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Load a package in the main document.
    Package(String),
    /// Replace a line, which may have moved since.
    Line {
        file: String,
        line: usize,
        old: String,
        new: String,
    },
    /// Put a line before another one.
    Before {
        file: String,
        line: usize,
        old: String,
        new: String,
    },
    Append {
        file: String,
        text: String,
    },
    /// Turn a part into a complete document that begins with `start`.
    Document {
        file: String,
        start: String,
    },
    /// Rewrite text files that are not in UTF-8.
    Encoding,
    /// Make a PNG from a picture that TeX cannot read, and use it.
    Picture {
        from: String,
        file: String,
        line: usize,
        old: String,
        new: String,
        to: String,
    },
    /// Turn a photo the right way up.
    Turn(String),
}

impl Problem {
    /// Names the files from the folder of the project, for a document in `folder` inside it.
    pub fn placed_in(mut self, folder: &str) -> Self {
        if folder.is_empty() {
            return self;
        }
        self.place = self.place.and_then(|(file, line)| Some((joined(folder, &file)?, line)));
        self.fix = self.fix.and_then(|mut fix| {
            match &mut fix.change {
                Change::Package(_) | Change::Encoding => {}
                Change::Line { file, .. }
                | Change::Before { file, .. }
                | Change::Append { file, .. }
                | Change::Document { file, .. }
                | Change::Turn(file) => {
                    *file = joined(folder, file)?;
                }
                Change::Picture { from, file, to, .. } => {
                    for name in [from, file, to] {
                        *name = joined(folder, name)?;
                    }
                }
            }
            Some(fix)
        });
        self
    }
}

/// The answer to a file that has no main document, instead of the many errors that LaTeX would find.
pub fn only_a_part(file: &str, text: &str) -> Problem {
    let code = without_comments(text);
    let class = if code.contains("\\chapter") { "report" } else { "article" };
    let mut start = format!("\\documentclass[12pt,a4paper]{{{class}}}\n");
    let count = |words: &[&str]| code.split_whitespace().filter(|w| words.contains(&w.to_lowercase().as_str())).count();
    if count(&["le", "la", "les", "des", "du", "une", "est", "et", "dans", "pour"])
        > count(&["the", "of", "and", "is", "to", "in", "for", "with"])
    {
        start.push_str("\\usepackage[french]{babel}\n");
    }
    let mut used: HashSet<String> = HashSet::new();
    for (at, _) in code.match_indices('\\') {
        let name: String = code[at + 1..].chars().take_while(char::is_ascii_alphabetic).collect();
        if name == "begin" {
            used.extend(between(&code[at..], "{", "}").map(str::to_owned));
        }
        used.insert(format!("\\{name}"));
    }
    let needs = |names: &str| names.split_whitespace().any(|n| used.contains(n));
    let mut packages: Vec<&str> = NEEDS.iter().chain(&MORE_NEEDS).filter(|(_, names)| needs(names)).map(|(package, _)| *package).collect();
    // It changes commands of other packages, so it comes last.
    packages.sort_by_key(|p| *p == "hyperref");
    packages.dedup();
    start.extend(packages.iter().map(|p| format!("\\usepackage{{{p}}}\n")));
    Problem {
        place: Some((file.to_owned(), 1)),
        title: t!("This is only a part of a document").into(),
        advice: t!("LaTeX needs a main file that begins with \\documentclass. If you have one, open the folder it is in. If not, turn this file into a document.").into(),
        fix: Some(Fix { label: t!("Make it a document").into(), change: Change::Document { file: file.to_owned(), start } }),
        warning: false,
        raw: String::new(),
    }
}

impl From<&str> for Problem {
    fn from(text: &str) -> Self {
        Self { place: None, title: text.to_owned(), advice: String::new(), fix: None, warning: false, raw: String::new() }
    }
}

impl From<String> for Problem {
    fn from(text: String) -> Self {
        text.as_str().into()
    }
}

/// What needs which package.
const NEEDS: [(&str, &str); 36] = [
    ("graphicx", "\\includegraphics \\graphicspath \\resizebox \\scalebox \\rotatebox \\reflectbox"),
    ("xcolor", "\\textcolor \\color \\definecolor \\colorbox \\fcolorbox \\pagecolor \\colorlet"),
    ("hyperref", "\\href \\url \\nolinkurl \\hyperref \\autoref \\hypersetup \\nameref \\texorpdfstring"),
    ("booktabs", "\\toprule \\midrule \\bottomrule \\cmidrule \\addlinespace"),
    (
        "amsmath",
        "\\text \\eqref \\dfrac \\tfrac \\binom \\intertext \\operatorname \\DeclareMathOperator \\boldsymbol \\iint \\iiint \\tag \
         \\substack \\xrightarrow \\overset \\underset \\numberwithin \\cfrac \\dots \
         align align* aligned gather gather* gathered multline multline* equation* split cases pmatrix bmatrix vmatrix matrix alignat alignat* flalign subequations",
    ),
    (
        "amssymb",
        "\\mathbb \\mathfrak \\leqslant \\geqslant \\lesssim \\gtrsim \\varnothing \\therefore \\because \\checkmark \\square \\blacksquare \
         \\nexists \\subsetneq \\triangleq \\complement \\hbar \\lozenge \\bigstar",
    ),
    ("amsthm", "\\theoremstyle \\newtheoremstyle \\qedhere proof"),
    ("multirow", "\\multirow"),
    ("listings", "\\lstinputlisting \\lstset \\lstinline \\lstdefinestyle \\lstdefinelanguage lstlisting"),
    ("cleveref", "\\cref \\Cref \\crefname"),
    ("siunitx", "\\SI \\si \\qty \\unit \\num \\ang \\sisetup"),
    ("caption", "\\captionof \\captionsetup"),
    ("subcaption", "\\subcaptionbox \\subcaption subfigure subtable"),
    ("csquotes", "\\enquote"),
    ("lipsum", "\\lipsum"),
    ("tikz", "\\tikz \\usetikzlibrary \\tikzset tikzpicture"),
    ("pgfplots", "\\pgfplotsset axis"),
    ("geometry", "\\geometry \\newgeometry \\restoregeometry"),
    ("fancyhdr", "\\fancyhf \\fancyhead \\fancyfoot \\lhead \\chead \\rhead \\lfoot \\cfoot \\rfoot \\fancypagestyle"),
    ("enumitem", "\\setlist \\newlist"),
    ("setspace", "\\onehalfspacing \\doublespacing \\singlespacing \\setstretch spacing"),
    ("colortbl", "\\rowcolor \\cellcolor \\columncolor \\arrayrulecolor"),
    ("pdfpages", "\\includepdf"),
    ("fontspec", "\\setmainfont \\setsansfont \\setmonofont \\fontspec \\newfontfamily"),
    ("placeins", "\\FloatBarrier"),
    ("ulem", "\\sout \\uline \\uwave"),
    ("soul", "\\hl"),
    ("pifont", "\\ding"),
    ("bm", "\\bm"),
    ("cancel", "\\cancel \\bcancel \\xcancel"),
    ("natbib", "\\citep \\citet \\citeauthor \\citeyear"),
    ("titlesec", "\\titleformat \\titlespacing"),
    ("tcolorbox", "\\tcbset \\newtcolorbox \\tcbox tcolorbox"),
    ("longtable", "longtable"),
    ("tabularx", "tabularx"),
    ("multicol", "multicols"),
];
const MORE_NEEDS: [(&str, &str); 9] = [
    ("wrapfig", "wrapfigure wraptable"),
    ("algorithm", "algorithm"),
    ("algpseudocode", "algorithmic \\State"),
    ("pdflscape", "landscape"),
    ("comment", "comment"),
    ("adjustbox", "\\adjustbox adjustbox"),
    ("rotating", "sidewaysfigure sidewaystable"),
    ("threeparttable", "threeparttable"),
    ("float", "\\newfloat \\floatstyle"),
];

/// The package that brings a command, or an environment if there is no backslash.
fn needed(name: &str) -> Option<&'static str> {
    let all = NEEDS.iter().chain(&MORE_NEEDS);
    all.clone().find(|(_, names)| names.split_whitespace().any(|n| n == name)).map(|(package, _)| *package)
}

const COLORS: &str =
    "red green blue cyan magenta yellow black gray white darkgray lightgray brown lime olive orange pink purple teal violet";
const FOREIGN_COLORS: [(&str, &str); 10] = [
    ("rouge", "red"),
    ("vert", "green"),
    ("bleu", "blue"),
    ("jaune", "yellow"),
    ("noir", "black"),
    ("blanc", "white"),
    ("gris", "gray"),
    ("grey", "gray"),
    ("marron", "brown"),
    ("rose", "pink"),
];
const LANGUAGES: &str = "french english arabic german ngerman italian spanish turkish british american portuguese dutch";

/// Number of letters to change, up to 3. Two letters in the wrong order count once.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > 2 {
        return 3;
    }
    let mut rows = vec![(0..=b.len()).collect::<Vec<_>>()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let mut best = (rows[i - 1][j] + 1).min(row[j - 1] + 1).min(rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            row.push(best);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()].min(3)
}

/// The name that was probably meant.
fn closest<'a>(name: &str, all: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let most = match name.trim_start_matches('\\').chars().count() {
        0..=2 => return None,
        3..=5 => 1,
        _ => 2,
    };
    let near = all.into_iter().map(|other| (distance(name, other), other)).filter(|(d, _)| (1..=most).contains(d));
    near.min_by_key(|(d, _)| *d).map(|(_, other)| other)
}

fn between<'a>(text: &'a str, before: &str, after: &str) -> Option<&'a str> {
    let rest = &text[text.find(before)? + before.len()..];
    Some(&rest[..rest.find(after)?])
}

/// Splits `./main.tex:12: Message` into its parts.
fn located(line: &str) -> Option<(&str, usize, &str)> {
    let mut from = 0;
    while let Some(i) = line[from..].find(':') {
        let colon = from + i;
        let rest = &line[colon + 1..];
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits > 0 && rest[digits..].starts_with(':') && line[..colon].contains('.') {
            return Some((&line[..colon], rest[..digits].parse().ok()?, rest[digits + 1..].trim()));
        }
        from = colon + 1;
    }
    None
}

fn is_error(line: &str) -> bool {
    line.starts_with("! ")
        || located(line).is_some_and(|(_, _, message)| message.chars().count() > 3 && !line.starts_with(['(', ' ', '<', 'l']))
}

/// The file that the system did not let LaTeX read, which are its last words then.
pub fn refused(line: &str) -> Option<&str> {
    const WHY: [&str; 4] = ["Permission denied", "Invalid argument", "Input/output error", "Too many open files"];
    // Mostly not at the start of a line, because it comes from another output.
    let (_, rest) = line.split_once("xelatex.exe: ").or_else(|| line.split_once("xelatex: "))?;
    let (file, why) = rest.rsplit_once(": ")?;
    WHY.contains(&why.trim_end()).then(|| file.trim_start_matches("./"))
}

/// The document without its comments, in the same places.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let mut escaped = false;
        let end = line.find(|c| {
            let comment = c == '%' && !escaped;
            escaped = c == '\\' && !escaped;
            comment
        });
        let end = end.unwrap_or(line.len());
        out.push_str(&line[..end]);
        out.extend(line[end..].bytes().map(|b| if b == b'\n' { '\n' } else { ' ' }));
    }
    out
}

/// The first `{` without its `}`, and the first command that it belongs to.
fn open_brace(text: &str) -> Option<usize> {
    let text = without_comments(text);
    let mut open = Vec::new();
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '{' => open.push(i),
            '}' => drop(open.pop()),
            _ => {}
        }
    }
    open.first().copied()
}

fn line_of(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

/// The command and its arguments that end or start at the end of `text[..at]`.
fn formula_around(line: &str, at: usize) -> Option<Range<usize>> {
    let before = &line[..at];
    let bytes = line.as_bytes();
    let part = |c: char| c.is_ascii_alphanumeric() || "^_\\'".contains(c);
    let mut start = before.rfind(|c: char| !part(c)).map_or(0, |i| i + before[i..].chars().next().map_or(1, char::len_utf8));
    // Only the last command of several, as in `\textbf\alpha`.
    if let Some(command) = before[start..].rfind('\\').filter(|i| *i > 0) {
        if !before[start..start + command].contains(['^', '_']) {
            start += command;
        }
    }
    let mut end = at;
    while end < line.len() {
        let c = line[end..].chars().next()?;
        if c == '{' {
            let mut depth = 0;
            let close = line[end..].bytes().position(|b| {
                depth += i32::from(b == b'{') - i32::from(b == b'}');
                depth == 0
            })?;
            end += close + 1;
        } else if part(c) && !(c == '\\' && !matches!(bytes[end - 1], b'^' | b'_' | b'{')) {
            end += c.len_utf8();
        } else {
            break;
        }
    }
    (start < end).then_some(start..end)
}

/// Text in UTF-8, or in the encoding that Windows used before.
pub fn decode(bytes: &[u8]) -> (String, bool) {
    match std::str::from_utf8(bytes) {
        Ok(text) => (text.strip_prefix('\u{feff}').unwrap_or(text).to_owned(), false),
        Err(_) => {
            if let Some(units) = bytes.strip_prefix(&[0xff, 0xfe]) {
                let units: Vec<u16> = units.as_chunks().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                return (String::from_utf16_lossy(&units), true);
            }
            const WINDOWS: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
            let windows: Vec<char> = WINDOWS.chars().collect();
            (bytes.iter().map(|b| if (0x80..0xa0).contains(b) { windows[usize::from(b - 0x80)] } else { char::from(*b) }).collect(), true)
        }
    }
}

struct Project<'a> {
    root: &'a Path,
    /// The main document.
    main: &'a str,
    files: Vec<String>,
    texts: RefCell<BTreeMap<String, Option<Rc<str>>>>,
}

impl Project<'_> {
    fn text(&self, file: &str) -> Option<Rc<str>> {
        let load = || Some(decode(&fs::read(self.root.join(file)).ok()?).0.into());
        self.texts.borrow_mut().entry(file.to_owned()).or_insert_with(load).clone()
    }

    fn line(&self, file: &str, line: usize) -> Option<String> {
        Some(self.text(file)?.lines().nth(line.checked_sub(1)?)?.to_owned())
    }

    /// The main document first.
    fn sources(&self) -> impl Iterator<Item = &str> {
        let others = self.files.iter().map(String::as_str).filter(|f| *f != self.main && f.to_ascii_lowercase().ends_with(".tex"));
        std::iter::once(self.main).chain(others)
    }

    /// The first line for which something holds, outside of comments.
    fn find(&self, test: impl Fn(&str) -> bool) -> Option<(String, usize)> {
        self.sources().find_map(|file| {
            let line = without_comments(&self.text(file)?).lines().position(&test)?;
            Some((file.to_owned(), line + 1))
        })
    }

    /// The same, for messages that give the line but not the file.
    fn at(&self, line: Option<usize>, test: impl Fn(&str) -> bool) -> Option<(String, usize)> {
        let here = line.and_then(|line| {
            let file = self.sources().find(|file| self.line(file, line).is_some_and(|l| test(&l)))?;
            Some((file.to_owned(), line))
        });
        here.or_else(|| self.find(test))
    }

    fn replace(&self, place: &Option<(String, usize)>, label: impl Into<String>, change: impl Fn(&str) -> Option<String>) -> Option<Fix> {
        let (file, line) = place.clone()?;
        let old = self.line(&file, line)?;
        let new = change(&old).filter(|new| *new != old)?;
        Some(Fix { label: label.into(), change: Change::Line { file, line, old, new } })
    }

    /// Replaces something that is in the line exactly once.
    fn swap(&self, place: &Option<(String, usize)>, old: &str, new: &str) -> Option<Fix> {
        let label = if new.is_empty() { t!("Remove {text}", text = old) } else { t!("Change to {text}", text = new) };
        self.replace(place, label, |line| (line.matches(old).count() == 1).then(|| line.replacen(old, new, 1)))
    }

    fn names(&self, of: impl Fn(&str) -> Vec<String>) -> Vec<String> {
        let files = self.files.iter().filter(|f| [".tex", ".bib", ".sty", ".cls"].iter().any(|e| f.to_ascii_lowercase().ends_with(e)));
        files.filter_map(|f| self.text(f)).flat_map(|text| of(&text)).collect()
    }
}

/// Everything in `text` that follows `before`, up to one of `ends`.
fn all_after(text: &str, before: &str, ends: &[char]) -> Vec<String> {
    let parts = text.split(before).skip(1);
    parts.filter_map(|part| Some(part[..part.find(ends)?].trim().to_owned())).filter(|n| !n.is_empty() && n.len() < 100).collect()
}

/// One message in the log.
struct Message<'a> {
    text: String,
    place: Option<(String, usize)>,
    /// The rest of the message.
    details: &'a [&'a str],
    /// The source just before the point where TeX noticed the problem, and after it.
    near: &'a str,
    after: &'a str,
    raw: String,
}

impl Message<'_> {
    /// Where in its line TeX stopped, if the file still is as it was.
    fn column(&self, line: &str) -> Option<usize> {
        let after = self.after.trim_end_matches("ETC.").trim_end_matches("...").trim();
        let fits = |at: usize| line[at..].trim_start().starts_with(after);
        if let Some(end) = self.near.strip_prefix("...") {
            let mut found = line.match_indices(end).map(|(i, _)| i + end.len()).filter(|at| fits(*at));
            return found.next().filter(|_| found.next().is_none());
        }
        // Spaces at the end of a line are not in the log.
        let near = if line.starts_with(self.near) { self.near } else { self.near.trim_end() };
        (line.starts_with(near) && fits(near.len())).then_some(near.len())
    }

    /// The command or environment just before the point where TeX stopped.
    fn command(&self) -> &str {
        let near = self.near.trim_end();
        near.rfind('\\').map_or("", |i| &near[i..])
    }
}

impl Project<'_> {
    fn explain(&self, m: &Message) -> (String, String, Option<Fix>, Option<(String, usize)>) {
        let text = m.text.as_str();
        let mut place = m.place.clone();
        let line = place.as_ref().and_then(|(file, line)| self.line(file, *line)).unwrap_or_default();
        let column = m.column(&line);
        let answer = |title: &str, advice: &str, fix: Option<Fix>| (title.to_owned(), advice.to_owned(), fix);
        let quoted = || between(text, "`", "'").or_else(|| between(text, "'", "'")).unwrap_or("");
        let package = |name: &str| Some(Fix { label: t!("Add the {name} package", name), change: Change::Package(name.to_owned()) });
        // Changes the character just before the point where TeX stopped.
        let last = |label: &str, old: &str, new: &str| {
            let at = column.filter(|at| line[..*at].ends_with(old))?;
            self.replace(&place, label, |line| Some(format!("{}{new}{}", &line[..at - old.len()], &line[at..])))
        };
        let as_formula = || {
            let range = formula_around(&line, column?)?;
            let formula = line[range.clone()].to_owned();
            self.replace(&place, t!("Write ${formula}$", formula), |line| {
                Some(format!("{}${formula}${}", &line[..range.start], &line[range.end..]))
            })
        };
        let missing_brace = || {
            let (file, line, at) = self.sources().find_map(|file| {
                let text = self.text(file)?;
                let at = open_brace(&text)?;
                Some((file.to_owned(), line_of(&text, at), at))
            })?;
            let place = Some((file.clone(), line));
            let text = self.text(&file)?;
            let rest = without_comments(text[at..].lines().next().unwrap_or("")).trim_end().len();
            let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
            let end = at + rest - start;
            let fix = self
                .replace(&place, t!("Add } at the end of the line"), |line| Some(format!("{}}}{}", line.get(..end)?, line.get(end..)?)));
            Some((place, fix))
        };

        let (title, advice, fix) = if text.contains("Undefined control sequence") {
            let command = m.command().to_owned();
            let own = self.names(|t| [all_after(t, "\\newcommand{\\", &['}']), all_after(t, "\\def\\", &['{', '#'])].concat());
            let own: Vec<String> = own.into_iter().map(|n| format!("\\{n}")).collect();
            let known = crate::latex::COMMANDS.split_whitespace().map(|c| c.trim_end_matches(['{', '}']));
            let known = known.chain(NEEDS.iter().flat_map(|(_, names)| names.split_whitespace())).filter(|c| c.starts_with('\\'));
            let title = if command.is_empty() {
                t!("LaTeX does not know a command here").to_owned()
            } else {
                t!("LaTeX does not know {command}", command)
            };
            if let Some(name) = needed(&command) {
                (title, t!("It comes with the {name} package, which this document does not load.", name), package(name))
            } else if command == "\\chapter" {
                (
                    title,
                    t!("Articles have no chapters. Use \\section, or change the first line to \\documentclass{report}.").into(),
                    last(t!("Change to \\section"), "\\chapter", "\\section"),
                )
            } else if command.starts_with("\\pdf") {
                let fix = self.replace(&place, t!("Switch this line off"), |line| Some(format!("% {line}")));
                (title, t!("It only works with pdfLaTeX. rustyteX uses XeLaTeX, where it is not needed.").into(), fix)
            } else if command.starts_with("\\directlua") {
                (title, t!("It only works with LuaLaTeX. rustyteX uses XeLaTeX.").into(), None)
            } else if let Some(meant) = closest(&command, own.iter().map(String::as_str).chain(known)) {
                (title, t!("Did you mean {name}?", name = meant), last(&t!("Change to {text}", text = meant), &command, meant))
            } else {
                (title, t!("Check the spelling. If it is right, the package that brings it is missing.").into(), None)
            }
        } else if let Some(name) = between(text, "Environment ", " undefined") {
            let known = crate::latex::ENVIRONMENTS.split_whitespace();
            let known =
                known.chain(NEEDS.iter().chain(&MORE_NEEDS).flat_map(|(_, n)| n.split_whitespace())).filter(|n| !n.starts_with('\\'));
            let title = t!("LaTeX does not know the block “{name}”", name);
            if let Some(package_name) = needed(name) {
                (
                    title,
                    t!("It comes with the {name} package, which this document does not load.", name = package_name),
                    package(package_name),
                )
            } else if let Some(meant) = closest(name, known) {
                let fix = self.swap(&place, &format!("\\begin{{{name}}}"), &format!("\\begin{{{meant}}}"));
                let fix = fix.map(|mut fix| {
                    if let Change::Line { new, .. } = &mut fix.change {
                        *new = new.replace(&format!("\\end{{{name}}}"), &format!("\\end{{{meant}}}"));
                    }
                    fix
                });
                (title, t!("Did you mean {name}? Change it in \\begin and \\end.", name = meant), fix)
            } else if ["theorem", "lemma", "definition", "corollary", "proposition", "remark", "example", "theoreme", "exemple"]
                .contains(&name)
            {
                (title, t!("Define it before \\begin{document}, for example with \\newtheorem{{name}}{{name}}.", name), None)
            } else {
                (title, t!("Check the spelling. If it is right, the package that brings it is missing.").into(), None)
            }
        } else if text.starts_with("File ended while scanning")
            || text.starts_with("Paragraph ended before")
            || text.contains("Argument of") && text.contains("extra }")
        {
            let mut fix = None;
            if let Some((at, repair)) = missing_brace() {
                (place, fix) = (at, repair);
            }
            answer(t!("A } is missing"), t!("A command starts with { here, but it never ends. Add the } where its text ends."), fix)
        } else if text.contains("Too many }'s") || text.contains("Extra }, or forgotten") {
            answer(t!("There is one } too many"), t!("Delete it, or add the { that belongs to it."), last(t!("Remove the }"), "}", ""))
        } else if text.contains("Missing } inserted") || text.contains("Missing { inserted") {
            let mut fix = None;
            if let Some((at, repair)) = missing_brace() {
                (place, fix) = (at, repair);
            }
            answer(t!("A { or } is missing"), t!("Every { needs a } in the same formula or paragraph."), fix)
        } else if text.contains("Missing $ inserted") {
            let near = column.map_or("", |at| &line[..at]);
            let command = m.command();
            if let Some(before) = near.strip_suffix('_') {
                let letter = before.rsplit(|c: char| !c.is_alphanumeric()).next().is_some_and(|word| word.chars().count() == 1);
                let fix = if letter { as_formula() } else { last(t!("Write \\_"), "_", "\\_") };
                answer(t!("_ only works in formulas"), t!("To print it, write \\_. In a formula, put $ before and after it."), fix)
            } else if near.ends_with('^') {
                answer(t!("^ only works in formulas"), t!("Put $ before and after the formula, for example $x^2$."), as_formula())
            } else if let Some(name) = Some(command.split(['{', ' ']).next().unwrap_or(""))
                .filter(|name| name.len() > 1 && name[1..].chars().all(char::is_alphabetic))
            {
                // TeX may have read its arguments already.
                let fix = column.filter(|at| line[..*at].ends_with(command)).and_then(|at| {
                    let range = at - command.len()..formula_around(&line, at).map_or(at, |r| r.end);
                    let formula = line[range.clone()].trim_end().to_owned();
                    let end = range.start + formula.len();
                    self.replace(&place, t!("Write ${formula}$", formula), |line| {
                        Some(format!("{}${formula}${}", &line[..range.start], &line[end..]))
                    })
                });
                (t!("{name} only works in formulas", name), t!("Put $ before and after the formula.").into(), fix)
            } else {
                // A formula was still open at the end of the paragraph.
                if let Some((file, number)) = place.clone() {
                    let text = self.text(&file).map(|t| without_comments(&t)).unwrap_or_default();
                    let lines: Vec<&str> = text.lines().take(number).collect();
                    let odd = |l: &&str| l.replace("\\$", "").matches('$').count() % 2 == 1;
                    if let Some(at) = lines.iter().rposition(odd).or_else(|| lines.iter().rposition(|l| l.contains("\\["))) {
                        place = Some((file, at + 1));
                    }
                }
                answer(
                    t!("A formula does not end"),
                    t!("It starts with $ or \\[ but its end is missing. Formulas must not contain empty lines."),
                    None,
                )
            }
        } else if text.contains("Display math should end with $$") {
            answer(
                t!("There is a $ inside a formula"),
                t!("Between \\[ and \\] the text already is a formula. Delete the $ signs there."),
                last(t!("Remove this $"), "$", ""),
            )
        } else if text.contains("Double subscript") || text.contains("Double superscript") {
            answer(
                t!("Two small letters at the same place"),
                t!("Group them with braces, for example $x_{1,2}$ in place of $x_1_2$."),
                None,
            )
        } else if text.contains("Misplaced alignment tab character &") {
            answer(t!("& only works in tables"), t!("To print it, write \\&."), last(t!("Write \\&"), "&", "\\&"))
        } else if text.contains("macro parameter character #") {
            answer(t!("# has a special meaning in LaTeX"), t!("To print it, write \\#."), last(t!("Write \\#"), "#", "\\#"))
        } else if text.contains("Extra alignment tab") {
            answer(
                t!("This table row has too many cells"),
                t!("It has more & than the table has columns. Delete one, or add a letter such as c to the columns after \\begin{tabular}."),
                None,
            )
        } else if text.contains("Misplaced \\noalign") || text.contains("Misplaced \\omit") {
            let mut fix = None;
            if let Some((file, number)) = place.as_ref().filter(|_| line.trim_start().starts_with('\\')) {
                let source = self.text(file).unwrap_or_default();
                let lines: Vec<&str> = source.lines().take(number - 1).collect();
                if let Some(row) = lines
                    .iter()
                    .rposition(|l| !l.trim().is_empty())
                    .filter(|i| lines[*i].contains('&') && !lines[*i].trim_end().ends_with("\\\\"))
                {
                    fix = self.replace(&Some((file.clone(), row + 1)), t!("End the row before with \\\\"), |line| {
                        Some(format!("{} \\\\", line.trim_end()))
                    });
                }
            }
            answer(
                t!("A line of the table is at the wrong place"),
                t!("Lines such as \\hline only work in tables, and only after \\\\ at the end of a row."),
                fix,
            )
        } else if let Some((begin, end)) = between(text, "\\begin{", "}").zip(between(text, "ended by \\end{", "}")) {
            let started = between(text, "on input line ", " ").and_then(|n| n.parse::<usize>().ok());
            if begin == "document" {
                let title = t!("\\end{{name}} has no \\begin{{name}}", name = end);
                (title, t!("Delete it, or add the beginning.").to_owned(), self.swap(&place, &format!("\\end{{{end}}}"), ""))
            } else {
                let title = t!("The block “{name}” does not end", name = begin);
                let end_here = format!("\\end{{{begin}}}");
                let ended = place.clone();
                if let Some(started) = started {
                    let starts = format!("\\begin{{{begin}}}");
                    place = self.at(Some(started), |l| l.contains(&starts)).or(place);
                }
                let before = place.as_ref().zip(ended.as_ref()).and_then(|((file, from), (_, to))| {
                    let source = self.text(file)?;
                    let lines: Vec<&str> = source.lines().collect();
                    let open = lines.get(..from - 1)?.iter().any(|l| l.contains(&format!("\\begin{{{end}}}")));
                    if end != "document" && !open {
                        // The two names do not fit together.
                        return self.swap(&ended, &format!("\\end{{{end}}}"), &end_here);
                    }
                    let list = lines[from - 1..].iter().take(3).any(|l| l.contains("\\item"));
                    let next =
                        |i: usize| lines[i..].iter().find(|l| !l.trim().is_empty()).is_some_and(|l| l.trim_start().starts_with("\\item"));
                    let gap = (*from..lines.len().min(*to)).find(|i| lines[*i].trim().is_empty() && !(list && next(*i)));
                    let line = if end == "document" { gap.map_or(*to, |i| i + 1) } else { *to };
                    let old = (*lines.get(line - 1)?).to_owned();
                    if line == *from {
                        return self.swap(&ended, &format!("\\end{{{end}}}"), &format!("{end_here}\\end{{{end}}}"));
                    }
                    Some(Fix {
                        label: t!("Add {command}", command = end_here),
                        change: Change::Before { file: file.clone(), line, old, new: end_here.clone() },
                    })
                });
                (title, t!("Write {command} where it ends.", command = end_here), before)
            }
        } else if text.contains("perhaps a missing \\item") {
            if m.near.contains("thebibliography") || line.contains("thebibliography") {
                answer(t!("The list of sources is empty"), t!("Cite at least one source with \\cite, or remove the list."), None)
            } else {
                answer(t!("The list has no \\item"), t!("Every entry of a list starts with \\item."), None)
            }
        } else if text.contains("Lonely \\item") {
            answer(
                t!("\\item only works in lists"),
                t!("Put \\begin{itemize} before the first \\item and \\end{itemize} after the last one."),
                None,
            )
        } else if text.contains("\\caption outside float") {
            answer(
                t!("\\caption only works in figures and tables"),
                t!("Put it between \\begin{figure} and \\end{figure}, or \\begin{table} and \\end{table}."),
                None,
            )
        } else if text.contains("Too deeply nested") {
            answer(t!("Too many lists inside each other"), t!("LaTeX allows four. An \\end{itemize} may be missing."), None)
        } else if text.contains("There's no line here to end") {
            let label = t!("Remove the \\\\");
            let fix = last(label, "\\\\", "")
                .or_else(|| self.replace(&place, label, |line| Some(line.trim_start().strip_prefix("\\\\")?.trim_start().to_owned())));
            answer(
                t!("\\\\ is at the wrong place"),
                t!("There is no text before it that could end. For more space, use an empty line or \\vspace{1cm}."),
                fix,
            )
        } else if text.contains("Missing \\begin{document}") {
            answer(
                t!("There is text before \\begin{document}"),
                t!("Only settings belong there. Move the text after \\begin{document}."),
                None,
            )
        } else if text.contains("Can be used only in preamble") {
            answer(t!("This command is too late"), t!("Move it up, before \\begin{document}."), self.preamble(&place))
        } else if text.contains("font size command \\normalsize is not defined") {
            answer(
                t!("The document has no \\documentclass"),
                t!("The first line must name the kind of document, for example \\documentclass{article}."),
                {
                    let old = self.line(self.main, 1);
                    let new = "\\documentclass{article}".to_owned();
                    old.filter(|_| !self.names(|t| all_after(t, "\\documentclass", &['}'])).iter().any(|_| true)).map(|old| Fix {
                        label: t!("Add {command}", command = new),
                        change: Change::Before { file: self.main.to_owned(), line: 1, old, new },
                    })
                },
            )
        } else if text.starts_with("Emergency stop") || text.contains("job aborted") {
            let whole = self.text(self.main).unwrap_or_default();
            let whole = without_comments(&whole);
            if whole.contains("\\begin{document}") && !whole.contains("\\end{document}") {
                let text = "\n\\end{document}\n".to_owned();
                let fix = Fix {
                    label: t!("Add {command}", command = "\\end{document}"),
                    change: Change::Append { file: self.main.to_owned(), text },
                };
                answer(t!("The document has no end"), t!("The last line must be \\end{document}."), Some(fix))
            } else {
                answer(t!("LaTeX had to stop here"), t!("The problem before this one is the reason."), None)
            }
        } else if let Some(name) = text
            .strip_prefix("LaTeX Error: Command ")
            .and_then(|t| t.split(" already defined").next())
            .filter(|_| text.contains("already defined"))
        {
            let fix = self.replace(&place, t!("Change to \\renewcommand"), |line| {
                line.contains("\\newcommand").then(|| line.replacen("\\newcommand", "\\renewcommand", 1))
            });
            (t!("{name} already exists", name), t!("Choose another name, or use \\renewcommand to change what it does.").into(), fix)
        } else if text.contains("Option clash for package") {
            let name = text.trim_end_matches('.').rsplit(' ').next().unwrap_or("");
            (t!("The package {name} is loaded twice", name), t!("Keep one \\usepackage line for it, with all options.").into(), None)
        } else if text.contains("Unknown option") && text.contains("babel") {
            let name = between(text, "'", "'").unwrap_or("");
            place = self.find(|l| l.contains("{babel}") || l.contains("\\documentclass") && l.contains(name));
            if LANGUAGES.split_whitespace().any(|l| l == name) {
                answer(&t!("The language “{name}” is not installed", name), t!("Install it with one click above."), None)
            } else {
                let meant = closest(name, LANGUAGES.split_whitespace());
                let advice = meant
                    .map_or(t!("Check the spelling, or install the language above.").to_owned(), |m| t!("Did you mean {name}?", name = m));
                (t!("The language “{name}” is not known", name), advice, meant.and_then(|m| self.swap(&place, name, m)))
            }
        } else if text.contains("Unknown option") {
            let (option, name) = (quoted(), between(text, "for package ", ".").or_else(|| text.rsplit(' ').next()).unwrap_or(""));
            let name = name.trim_matches(|c: char| "`'.".contains(c));
            place = self.find(|l| l.contains("\\usepackage") && l.contains(name)).or(place);
            (t!("The package {name} has no option “{option}”", name, option), t!("Check the spelling, or delete the option.").into(), None)
        } else if text.contains("inputenc is not designed") {
            place = self.find(|l| l.contains("{inputenc}"));
            let fix = self.replace(&place, t!("Switch this line off"), |line| Some(format!("% {line}")));
            answer(
                t!("The package inputenc is not needed"),
                t!("It is for old documents. rustyteX uses UTF-8, which has all letters."),
                fix,
            )
        } else if text.contains("Undefined color") {
            let name = quoted();
            let foreign = FOREIGN_COLORS.iter().find(|(n, _)| *n == name).map(|(_, color)| *color);
            let meant = foreign.or_else(|| closest(name, COLORS.split_whitespace()));
            let advice = meant.map_or(t!("Use a name such as red, or define it with \\definecolor.").to_owned(), |m| {
                t!("Did you mean {name}?", name = m)
            });
            (
                t!("The color “{name}” is not known", name),
                advice,
                meant.and_then(|m| self.swap(&place, &format!("{{{name}}}"), &format!("{{{m}}}"))),
            )
        } else if text.contains("Illegal unit of measure") {
            answer(t!("A length has no unit"), t!("Write it with a unit, for example 3cm, 10mm or 12pt."), None)
        } else if text.contains("Missing number, treated as zero") {
            answer(t!("A number is missing"), t!("LaTeX expects a number here."), None)
        } else if text.contains("No counter") {
            (
                t!("There is no counter “{name}”", name = between(text, "'", "'").unwrap_or("")),
                t!("Check the spelling, for example page, section or figure.").into(),
                None,
            )
        } else if text.contains("Missing \\right.") || text.contains("Extra \\right") || text.contains("Missing delimiter") {
            answer(t!("\\left and \\right do not fit together"), t!("Every \\left( needs a \\right) in the same formula."), None)
        } else if text.contains("\\verb illegal in argument") || text.contains("\\verb ended by end of line") {
            answer(
                t!("\\verb cannot be used like this"),
                t!("It must end in the same line, and does not work inside other commands. Use \\texttt{…} there."),
                None,
            )
        } else if text.contains("Too many unprocessed floats") {
            answer(
                t!("Too many figures and tables wait for a place"),
                t!("Write \\clearpage between them, so LaTeX prints those it has."),
                None,
            )
        } else if text.contains("Unknown float option") {
            answer(t!("This position of a figure or table is not known"), t!("The position H needs the float package."), package("float"))
        } else if text.contains("Illegal character in array arg") || text.contains("Illegal pream-token") {
            answer(
                t!("The columns of this table are not right"),
                t!("Use l, c, r or p{3cm} for every column. X only works in tabularx, m{3cm} needs the array package."),
                None,
            )
        } else if text.contains("Couldn't load requested language") {
            answer(t!("This programming language is not known"), t!("listings has no colors for it, for example for JavaScript. Remove the language option, or define it with \\lstdefinelanguage."), None)
        } else if text.contains("Package fontspec Error") {
            let name = m.details.iter().find_map(|l| between(l, "\"", "\"")).unwrap_or("").to_owned();
            if !name.is_empty() && !line.contains(&name) {
                place = self.find(|l| l.contains(&name)).or(place);
            }
            let fix = self.replace(&place, t!("Use the normal font"), |line| {
                let end = line.find(&format!("{{{name}}}"))? + name.len() + 2;
                let start = line[..end]
                    .rfind("\\set")
                    .filter(|i| ["\\setmainfont", "\\setsansfont", "\\setmonofont"].iter().any(|c| line[*i..].starts_with(c)))?;
                Some(format!("{}{}", &line[..start], &line[end..]))
            });
            (
                t!("The font “{name}” is not on this computer", name),
                t!("Install it, or choose another one.").into(),
                fix.filter(|_| !name.is_empty()),
            )
        } else if text.contains("Cannot determine size of graphic")
            || text.contains("Unable to load picture")
            || text.contains("Unknown graphics extension")
        {
            let name = between(text, "graphic in ", " (")
                .or_else(|| between(text, "'", "'"))
                .unwrap_or(between(m.near, "{", "}").unwrap_or(""))
                .to_owned();
            return self.picture(&name, &place, &line);
        } else if text.contains("not found") && text.contains("File `") {
            let name = quoted().replace("(.", ".").trim_end_matches(')').to_owned();
            place = place.or_else(|| self.find(|l| l.contains(name.trim_end_matches(".tex")) && l.contains('\\')));
            if m.near.contains("\\includegraphics") || is_picture(&name) || line.contains("\\includegraphics") {
                return self.picture(&name, &place, &line);
            }
            let kind = Path::new(&name).extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
            if let Some((title, advice)) = self.unreadable(&name) {
                (title, advice, None)
            } else if ["sty", "cls"].contains(&kind.as_str()) {
                let stem = name.trim_end_matches(".sty").trim_end_matches(".cls").to_owned();
                let known = crate::latex::PACKAGES.split_whitespace().chain(NEEDS.iter().map(|(p, _)| *p));
                place = self.find(|l| l.contains(&stem) && (l.contains("package") || l.contains("\\documentclass"))).or(place);
                let meant = closest(&stem, known.chain(crate::latex::CLASSES.split_whitespace()));
                let advice = meant
                    .map_or(t!("Install it with one click above. If that does not find it, check the spelling.").to_owned(), |m| {
                        t!("Did you mean {name}? If not, install it above.", name = m)
                    });
                (t!("The package {name} is not installed", name = stem), advice, meant.and_then(|m| self.swap(&place, &stem, m)))
            } else {
                let (advice, fix) = self.other_file(&name, &place);
                (t!("The file {name} is not in the project", name), advice, fix)
            }
        } else if let Some(why) = text.strip_prefix("The PDF could not be made: ") {
            let advice =
                t!("Undo your last change, or remove the last picture or font you added. The program that writes the PDF said: {why}", why);
            answer(t!("The PDF could not be made"), &advice, None)
        } else if text.contains("TeX capacity exceeded") {
            answer(
                t!("This needs too much memory"),
                t!("Mostly a command calls itself without end. Look at the commands you defined."),
                None,
            )
        } else if text.contains("can't write on file") || text.contains("Permission denied") {
            answer(t!("A file cannot be written"), t!("Close other programs that use it, and check that the disk is not full."), None)
        } else if text.contains("format file") {
            answer(t!("The LaTeX installation is damaged"), t!("Install rustyteX again."), None)
        } else {
            let title = text.trim_start_matches("LaTeX Error: ").trim_start_matches("Package ").trim_end_matches('.');
            (title.to_owned(), t!("Look at this line and the ones before it.").into(), None)
        };
        (title, advice, fix, place)
    }

    /// Moves a line to where packages are loaded.
    fn preamble(&self, place: &Option<(String, usize)>) -> Option<Fix> {
        let (file, line) = place.as_ref()?;
        let text = self.line(file, *line)?;
        let name = text.trim().strip_prefix("\\usepackage{")?.strip_suffix('}')?.to_owned();
        Some(Fix { label: t!("Move it up").into(), change: Change::Package(name) })
    }

    /// Looks for a file that was probably meant.
    fn other_file(&self, name: &str, place: &Option<(String, usize)>) -> (String, Option<Fix>) {
        let stem = |path: &str| path.rsplit_once('.').map_or(path, |(s, _)| s).to_owned();
        let last = |path: &str| path.rsplit('/').next().unwrap_or(path).to_lowercase();
        let kind = |f: &&String| if is_picture(name) || !name.contains('.') { is_picture(f) } else { !is_picture(f) };
        let files: Vec<&String> = self.files.iter().filter(kind).collect();
        let bare = !name.contains('.');
        let same = |f: &&&String| if bare { last(&stem(f)) == last(name) } else { last(f) == last(name) };
        let elsewhere = files.iter().find(same).or_else(|| files.iter().find(|f| last(&stem(f)) == last(&stem(name))));
        let meant = elsewhere.map(|f| f.to_string()).or_else(|| {
            let names: Vec<String> = files.iter().map(|f| if bare { last(&stem(f)) } else { last(f) }).collect();
            let near = closest(&last(name), names.iter().map(String::as_str))?.to_owned();
            names.iter().position(|n| *n == near).map(|i| files[i].clone())
        });
        let Some(meant) = meant else {
            return (t!("Check the name, or add the file to the project. You can drop it on the window.").into(), None);
        };
        // The source may leave out the extension.
        let source = place.as_ref().and_then(|(file, line)| self.line(file, *line)).unwrap_or_default();
        let old = if source.contains(name) { name.to_owned() } else { stem(name) };
        let new = if meant.ends_with(".tex") && !source.contains(".tex") { stem(&meant) } else { meant.clone() };
        (t!("Did you mean {name}?", name = meant), self.swap(place, &format!("{{{old}}}"), &format!("{{{new}}}")))
    }

    /// The line where a command uses this file.
    fn uses(&self, command: &str, file: &str) -> Option<(String, usize)> {
        let name = file.rsplit('/').next().unwrap_or(file);
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        // The name may be written without its ending, and be the start of another one.
        let more = |c: char| c.is_alphanumeric() || "-_".contains(c);
        let whole =
            |line: &str| line.match_indices(stem).any(|(at, _)| !line[..at].ends_with(more) && !line[at + stem.len()..].starts_with(more));
        self.find(|line| line.contains(command) && whole(line))
    }

    /// Why LaTeX does not find a file that is there: another program uses it, or it is in the cloud.
    fn unreadable(&self, name: &str) -> Option<(String, String)> {
        let name = name.trim_start_matches("./");
        let file = self.files.iter().find(|f| f.as_str() == name || f.strip_suffix(".tex") == Some(name))?;
        let why = reason(&File::open(self.root.join(file)).err()?);
        let (why, advice) = why.split_once(". ").unwrap_or((&why, t!("Look at the file outside rustyteX, then recompile")));
        Some((t!("LaTeX cannot read {name}, because {reason}", name = file, reason = why), format!("{advice}.")))
    }

    fn picture(&self, name: &str, place: &Option<(String, usize)>, line: &str) -> (String, String, Option<Fix>, Option<(String, usize)>) {
        // Not known if the PDF writer found the mistake.
        let place = &place.clone().or_else(|| self.uses("\\includegraphics", name));
        if let Some((title, advice)) = self.unreadable(name) {
            return (title, advice, None, place.clone());
        }
        let path = self.files.iter().find(|f| f.as_str() == name.trim_start_matches("./"));
        let Some(bytes) = path.and_then(|p| fs::read(self.root.join(p)).ok()) else {
            let (advice, fix) = self.other_file(name, place);
            return (t!("The picture {name} is not in the project", name), advice, fix, place.clone());
        };
        let kind = images::kind(&bytes);
        let title = t!("LaTeX cannot read the picture {name}", name);
        let from = path.cloned().unwrap_or_default();
        let to = format!("{}-converted.png", from.rsplit_once('.').map_or(from.as_str(), |(stem, _)| stem));
        if ["WebP", "GIF", "BMP"].contains(&kind) && image::load_from_memory(&bytes).is_ok() {
            let new = line.replacen(name, &to, 1);
            let change = place.clone().filter(|_| line.matches(name).count() == 1);
            let change = change.map(|(file, line_number)| Change::Picture { from, file, line: line_number, old: line.to_owned(), new, to });
            let fix = change.map(|change| Fix { label: t!("Convert it to PNG").into(), change });
            return (title, t!("It is a {kind} picture. LaTeX needs PNG, JPEG or PDF.", kind), fix, place.clone());
        }
        (title, images::advice(kind), None, place.clone())
    }

    fn warnings(&self, log: &str) -> Vec<Problem> {
        let mut out: Vec<Problem> = Vec::new();
        let mut seen = HashSet::new();
        let mut scripts: BTreeMap<&str, String> = BTreeMap::new();
        for line in log.lines() {
            if out.len() >= 40 {
                break;
            }
            let number = || between(line, "input line ", ".").and_then(|n| n.parse().ok());
            let quoted = || between(line, "`", "'").or_else(|| between(line, "'", "'"));
            let mut add = |title: String, advice: String, fix: Option<Fix>, place: Option<(String, usize)>| {
                out.push(Problem { place, title, advice, fix, warning: true, raw: line.to_owned() });
            };
            if line.contains("Warning: Reference `") || line.contains("Warning: Citation ") {
                let reference = line.contains("Reference `");
                let Some(name) = quoted().filter(|n| seen.insert((reference, n.to_string()))) else {
                    continue;
                };
                let place = self.at(number(), |l| l.contains(name) && !l.contains(&format!("\\label{{{name}}}")));
                let known = self.names(|t| {
                    if reference {
                        all_after(t, "\\label{", &['}'])
                    } else {
                        [all_after(t, "\\bibitem{", &['}']), bibliography_keys(t)].concat()
                    }
                });
                let meant = closest(name, known.iter().map(String::as_str));
                let (title, advice) = if reference {
                    (t!("Nothing is labeled “{name}”", name), t!("Add \\label{{name}} to what you mean, or check the spelling.", name))
                } else {
                    (
                        t!("The source “{name}” is not in the bibliography", name),
                        t!("Add it to your .bib file, or check the spelling.").to_owned(),
                    )
                };
                let advice = meant.map_or(advice, |m| t!("Did you mean {name}?", name = m));
                add(title, advice, meant.and_then(|m| self.swap(&place, name, m)), place);
            } else if let Some(name) = line
                .strip_prefix("LaTeX Warning: Label `")
                .and_then(|l| l.split('\'').next())
                .filter(|n| seen.insert((true, format!("label {n}"))))
            {
                let place = self.find(|l| l.contains(&format!("\\label{{{name}}}")));
                add(
                    t!("Two things are labeled “{name}”", name),
                    t!("References to it may show the wrong number. Rename one of them.").into(),
                    None,
                    place,
                );
            } else if let Some(name) = line.strip_prefix("No file ").map(|n| n.trim_end_matches('.')).filter(|n| n.ends_with(".tex")) {
                let place = self.find(|l| l.contains("\\include{") && l.contains(name.trim_end_matches(".tex")));
                if let Some((title, advice)) = self.unreadable(name) {
                    add(title, advice, None, place);
                    continue;
                }
                let (advice, fix) = self.other_file(name, &place);
                add(t!("The file {name} is not in the project", name), advice, fix, place);
            } else if let Some(name) = line.strip_prefix("I couldn't open database file ").or_else(|| between(line, "Cannot find '", "'")) {
                let name = name.trim();
                let place = self.find(|l| l.contains("bib") && l.contains(name.trim_end_matches(".bib")));
                if let Some((title, advice)) = self.unreadable(name) {
                    add(title, advice, None, place);
                    continue;
                }
                let (advice, fix) = self.other_file(name, &place);
                add(t!("The bibliography {name} is not in the project", name), advice, fix, place);
            } else if let Some(name) = line.strip_prefix(CUT).map(|n| n.trim_matches('\'')) {
                let place = self.uses("\\includegraphics", name);
                add(t!("A part of the photo {name} is missing", name), t!("Copy or download it again.").into(), None, place);
            } else if let Some(name) = line.strip_prefix(TURNED).map(|n| n.trim_matches('\'')) {
                let place = self.uses("\\includegraphics", name);
                let Some(text) = place.as_ref().and_then(|(file, number)| Some(self.text(file)?.lines().nth(number - 1)?.to_owned()))
                else {
                    continue;
                };
                // Turned by hand already.
                if ["angle", "rotate", "sideways"].iter().any(|word| text.contains(word)) {
                    continue;
                }
                let photo = self.files.iter().find(|f| f.as_str() == name.trim_start_matches("./"));
                let fix = photo.map(|photo| Fix { label: t!("Turn it").into(), change: Change::Turn(photo.clone()) });
                add(
                    t!("The photo {name} lies on its side", name),
                    t!("LaTeX shows photos the way the camera was held.").into(),
                    fix,
                    place,
                );
            } else if line.contains("Invalid UTF-8 byte") {
                if seen.insert((true, "utf".into())) {
                    let fix = Fix { label: t!("Convert the files").into(), change: Change::Encoding };
                    add(
                        t!("Some letters are lost in the PDF").into(),
                        t!("A file is saved in an old format. rustyteX can convert it to UTF-8.").into(),
                        Some(fix),
                        None,
                    );
                }
            } else if let Some(c) = line.strip_prefix("Missing character: There is no ").and_then(|l| l.chars().next()) {
                let script = match u32::from(c) {
                    0x600..=0x6ff | 0x750..=0x77f | 0xfb50..=0xfdff | 0xfe70..=0xfefe => "arabic",
                    0x1f000..=0x1ffff | 0x2600..=0x27bf | 0xfe0f => "emoji",
                    // Not visible.
                    0..=0x20 | 0x200b..=0x200f | 0xfeff => continue,
                    _ => "other",
                };
                let found = scripts.entry(script).or_default();
                if !found.contains(c) && found.chars().count() < 8 {
                    found.push(c);
                }
            }
        }
        for (script, found) in scripts {
            let (title, advice) = match script {
                "arabic" => (
                    t!("The PDF shows no Arabic letters").to_owned(),
                    t!("The font of this document has none. Choose one that has them, for example with \\usepackage{fontspec} and \\setmainfont{Amiri}, or leave this text out."),
                ),
                "emoji" => (
                    t!("The PDF does not show emoji ({found})", found),
                    t!("LaTeX fonts have no emoji. Delete them, or insert them as pictures."),
                ),
                _ => (
                    t!("The PDF does not show some characters ({found})", found),
                    t!("The font of this document does not have them. Choose another font, or write them with LaTeX commands."),
                ),
            };
            let place = self.find(|l| l.contains(|c| found.contains(c)));
            let raw = format!("Missing characters: {found}");
            out.push(Problem { place, title, advice: advice.to_owned(), fix: None, warning: true, raw });
        }
        out
    }
}

fn bibliography_keys(text: &str) -> Vec<String> {
    let entries = text.lines().filter(|l| l.trim_start().starts_with('@'));
    entries.filter_map(|l| Some(l.split_once('{')?.1.split(',').next()?.trim().to_owned())).filter(|k| !k.is_empty()).collect()
}

/// Strips macOS fontconfig locale noise and unwraps TeX's 79-column log lines.
fn normalize_log(log: &str) -> String {
    let cleaned = log.replace("Fontconfig warning: ignoring UTF-8: not a valid region tag", "");
    let raw_lines: Vec<&str> = cleaned.lines().collect();
    let mut out = String::with_capacity(cleaned.len());
    let mut i = 0;
    while i < raw_lines.len() {
        let mut line = raw_lines[i].to_owned();
        let mut last_len = line.len();
        while last_len == 79 && i + 1 < raw_lines.len() {
            let next = raw_lines[i + 1];
            let starts_new =
                next.is_empty() || next.starts_with(['!', '(', ')', '*', ' ', '\t']) || next.starts_with("l.") || next.starts_with("---");
            if starts_new {
                break;
            }
            last_len = next.len();
            line.push_str(next);
            i += 1;
        }
        out.push_str(&line);
        out.push('\n');
        i += 1;
    }
    out
}

/// Everything in the log that the user should know. `main` is the document inside `root`.
pub fn problems(log: &str, root: &Path, main: &str) -> Vec<Problem> {
    let log = &normalize_log(log);
    let files = list_tree(root).into_iter().filter(|i| !i.is_dir).map(|i| i.rel).collect();
    let project = Project { root, main, files, texts: RefCell::default() };
    let lines: Vec<&str> = log.lines().collect();
    let own: Vec<(&str, &str)> = lines.iter().filter_map(|line| own_message(line)).collect();
    let mut out: Vec<Problem> = Vec::new();
    for (_, text) in &own {
        let (title, advice) = text.split_once(". ").unwrap_or((text.trim_end_matches('.'), ""));
        out.push(Problem { advice: advice.to_owned(), ..title.into() });
    }
    if own.iter().any(|(stopped, _)| *stopped == "LaTeX") {
        // Everything else in the log only follows from that.
        return out;
    }
    let no_sources = own.iter().any(|(stopped, _)| ["BibTeX", "Biber"].contains(stopped));
    if let Some(file) = lines.iter().find_map(|line| refused(line)) {
        let again = || (t!("LaTeX could not read {name}", name = file), t!("Another program used it for a moment. Recompile.").to_owned());
        let (title, advice) = project.unreadable(file).unwrap_or_else(again);
        out.push(Problem { place: project.uses("\\in", file), advice, ..title.into() });
    }
    let mut raws = HashSet::new();
    let starts: Vec<usize> = (0..lines.len()).filter(|i| is_error(lines[*i]) && own_message(lines[*i]).is_none()).collect();
    for (n, start) in starts.iter().enumerate() {
        if out.len() >= 30 {
            break;
        }
        let line = lines[*start];
        let next = starts.get(n + 1).copied().unwrap_or(lines.len()).min(start + 40);
        let details = &lines[start + 1..next];
        let (place, text) = match located(line) {
            Some((file, number, text)) => (Some((file.trim_start_matches("./").replace('\\', "/"), number)), text),
            None => (None, line.trim_start_matches("! ")),
        };
        if out.last().is_some() && ["Emergency stop", "Fatal error", "==> Fatal"].iter().any(|t| text.starts_with(t)) {
            continue;
        }
        // The end of a block that LaTeX does not know is no second mistake.
        if out.iter().filter_map(|p| between(&p.raw, "Environment ", " undefined")).any(|name| text.contains(&format!("\\end{{{name}}}"))) {
            continue;
        }
        let context = details.iter().position(|l| l.strip_prefix("l.").is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit())));
        let (mut near, mut after) = ("", "");
        if let Some(i) = context {
            near = details[i].split_once(' ').map_or("", |(_, rest)| rest);
            after = details.get(i + 1).filter(|l| l.starts_with(' ')).map_or("", |l| l.trim());
        }
        // A file that is not there is reported without a place, and after that TeX stops there.
        let mut place = place;
        if place.is_none() {
            let stop = starts.get(n + 1).and_then(|i| located(lines[*i])).filter(|(.., text)| text.starts_with("Emergency stop"));
            place = stop.map(|(file, line, _)| (file.trim_start_matches("./").replace('\\', "/"), line));
        }
        // Mistakes that a package notices are in the document, not in the package.
        if place.as_ref().is_some_and(|(file, _)| !project.files.contains(file)) {
            place = None;
        }
        let raw = line.to_owned();
        if !raws.insert((text.to_owned(), place.clone())) {
            continue;
        }
        let message = Message { text: text.to_owned(), place, details, near, after, raw };
        let (title, advice, fix, place) = project.explain(&message);
        out.push(Problem { place, title, advice, fix, warning: false, raw: message.raw });
    }
    // Without BibTeX or Biber, no source is known.
    out.extend(project.warnings(log).into_iter().filter(|p| !no_sources || !p.raw.contains("Warning: Citation ")));
    out
}

/// Replaces a line that may have moved a little. None if it is gone.
fn with_line(text: &str, line: usize, old: &str, new: &str, before: bool) -> Option<String> {
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    let is_old = |i: &usize| text[starts[*i]..].split('\n').next().is_some_and(|l| l.trim_end_matches('\r') == old);
    let at = (0..starts.len()).filter(is_old).min_by_key(|i| i.abs_diff(line - 1))?;
    let start = starts[at];
    let end = if before { start } else { start + old.len() };
    let gap = if before { "\n" } else { "" };
    Some(format!("{}{new}{gap}{}", &text[..start], &text[end..]))
}

impl Change {
    /// The file this changes, inside the project.
    pub fn file<'a>(&'a self, main: &'a str) -> Option<&'a str> {
        match self {
            Self::Package(_) => Some(main),
            Self::Line { file, .. }
            | Self::Before { file, .. }
            | Self::Append { file, .. }
            | Self::Document { file, .. }
            | Self::Picture { file, .. } => Some(file),
            Self::Encoding | Self::Turn(_) => None,
        }
    }

    /// The text with the repair. None if the text is not as it was.
    pub fn apply(&self, text: &str) -> Option<String> {
        match self {
            Self::Package(name) => {
                // It may be loaded at a place where that is not allowed.
                let own = format!("\\usepackage{{{name}}}");
                let body = text.find("\\begin{document}").unwrap_or(text.len());
                let tail = text[body..].replacen(&own, "", 1);
                let text = format!("{}{tail}", &text[..body]);
                let edit = need_package(&text, name)?;
                Some(format!("{}{}{}", &text[..edit.range.start], edit.insert, &text[edit.range.end..]))
            }
            Self::Line { line, old, new, .. } | Self::Picture { line, old, new, .. } => with_line(text, *line, old, new, false),
            Self::Before { line, old, new, .. } => with_line(text, *line, old, new, true),
            Self::Append { text: more, .. } => Some(format!("{}{more}", text.trim_end())),
            Self::Document { start, .. } => {
                let text = text.replace("\\end{document}", "");
                Some(format!("{start}\n\\begin{{document}}\n\n{}\n\n\\end{{document}}\n", text.trim()))
            }
            Self::Encoding | Self::Turn(_) => None,
        }
    }
}

/// What to do with a file that is neither text nor a picture.
pub fn cannot_open(name: &str) -> String {
    let extension = name.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_ascii_lowercase());
    match extension.as_str() {
        "doc" | "docx" | "odt" | "rtf" => t!("{name} is a Word document. To use its text, copy it into a .tex file.", name),
        "rar" | "7z" | "tar" | "gz" | "tgz" | "xz" => t!("{name} is packed. Unpack it first, then open the folder.", name),
        "pdf" => t!("{name} is a PDF. Open the .tex file that it was made from.", name),
        _ if images::ENDINGS.contains(&extension.as_str()) => {
            t!("{name} is a picture. Open a document first, then drop the picture into it.", name)
        }
        _ => t!("rustyteX cannot open {name}. Open a .tex file, a folder or a ZIP file.", name),
    }
}

/// Text files of the project that are not in UTF-8.
pub fn old_encodings(root: &Path) -> Vec<PathBuf> {
    let files = list_tree(root).into_iter().filter(|i| !i.is_dir && is_text(&i.rel)).map(|i| root.join(i.rel));
    files.filter(|f| fs::read(f).is_ok_and(|bytes| std::str::from_utf8(&bytes).is_err())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::{compile_in, find_texbin, BuildFolder};

    /// What is in the document, how the title starts, and whether there is a repair that works.
    const BODIES: &[(&str, &str, bool)] = &[
        (r"\textbff{x}", r"LaTeX does not know \textbff", true),
        (r"\includegraphics{x}", r"LaTeX does not know \includegraphics", true),
        (r"\zzzzzz", r"LaTeX does not know \zzzzzz", false),
        (r"\chapter{One}", r"LaTeX does not know \chapter", true),
        (r"\directlua{x}", r"LaTeX does not know \directlua", false),
        (r"\begin{align}x\end{align}", "LaTeX does not know the block “align”", true),
        (r"\begin{itemise}\item x\end{itemise}", "LaTeX does not know the block “itemise”", true),
        (r"\begin{theorem}x\end{theorem}", "LaTeX does not know the block “theorem”", false),
        ("\\textbf{bold\n\nnext", "A } is missing", true),
        ("\\section{Titre\nText", "A } is missing", true),
        ("text } more", "There is one } too many", true),
        ("my_file name", "_ only works in formulas", true),
        ("so x_1 here", "_ only works in formulas", true),
        ("so x^2 here", "^ only works in formulas", true),
        (r"half \frac{1}{2} of it", r"\frac only works in formulas", true),
        (r"an \alpha here", r"\alpha only works in formulas", true),
        ("a\n\n$x+1 text\n\nmore", "A formula does not end", false),
        ("\\[ x\n\n y \\]", "A formula does not end", false),
        ("$x_1_2$", "Two small letters", false),
        ("R&D", "& only works in tables", true),
        ("C# code", "# has a special meaning", true),
        (r"\begin{tabular}{cc}a&b&c\\\end{tabular}", "This table row has too many cells", false),
        ("\\begin{tabular}{cc}\na & b\n\\hline\n\\end{tabular}", "A line of the table", true),
        ("\\begin{itemize}\n\\item x\n\nMore text", "The block “itemize” does not end", true),
        ("\\begin{itemize}\n\\item x\n\\end{enumerate}", "The block “itemize” does not end", true),
        ("\\begin{center}\n\\begin{itemize}\n\\item x\n\\end{center}", "The block “itemize” does not end", true),
        ("x\\end{center}", "\\end{center} has no", true),
        (r"\begin{itemize}text\end{itemize}", r"The list has no \item", false),
        (r"\item x", r"\item only works in lists", false),
        (r"\input{chapitre9}", "The file chapitre9.tex is not in the project", false),
        (r"\input{chapter-on}", "The file chapter-on.tex is not in the project", true),
        (r"\usepackage{xcolor}", "This command is too late", true),
        ("x\n\n\\\\ y", "\\\\ is at the wrong place", true),
        (r"\caption{x}", r"\caption only works", false),
        (r"\hspace{3}", "A length has no unit", false),
        (r"\setcounter{pag}{2}", "There is no counter “pag”", false),
        (r"$\left( x$", r"\left and \right", false),
        (r"\[ $x$ \]", "There is a $ inside a formula", false),
        (r"\textbf{\verb|x|}", r"\verb cannot be used", false),
        (r"\begin{itemize}\item\begin{itemize}\item\begin{itemize}\item\begin{itemize}\item\begin{itemize}\item", "Too many lists", false),
        ("سلام", "The PDF shows no Arabic letters", false),
        ("ok 😀", "The PDF does not show emoji", false),
        (r"\ref{fig:plto}\label{fig:plot}", "Nothing is labeled “fig:plto”", true),
        (r"\label{a}\label{a}", "Two things are labeled “a”", false),
        (r"\cite{knuht84}\bibliographystyle{plain}\bibliography{refs}", "The source “knuht84” is not in", true),
        (r"\cite{x}\bibliographystyle{plain}\bibliography{ref}", "The bibliography ref.bib is not in the project", true),
        (r"\include{chapter-on}", "The file chapter-on.tex is not in the project", true),
    ];

    /// The same for lines before `\begin{document}`, with what follows it.
    const HEADS: &[(&str, &str, &str, bool)] = &[
        (r"\usepackage{graphicx}", r"\includegraphics{logo.png}", "The picture logo.png is not in the project", false),
        (r"\usepackage{graphicx}", r"\includegraphics{plott}", "The picture plott is not in the project", true),
        (r"\usepackage{graphicx}", r"\includegraphics{plot.png}", "The picture plot.png is not in the project", true),
        (r"\usepackage{graphicx}", r"\includegraphics{drawing.svg}", "LaTeX cannot read the picture drawing.svg", false),
        (r"\usepackage{graphicx}", r"\includegraphics{page.png}", "LaTeX cannot read the picture page.png", false),
        (r"\usepackage{graphicx}", r"\includegraphics{old.gif}", "LaTeX cannot read the picture old.gif", true),
        (r"\usepackage{geometri}", "x", "The package geometri is not installed", true),
        (r"\usepackage{nosuchthing}", "x", "The package nosuchthing is not installed", false),
        (r"\usepackage[a4paper]{geometry}\usepackage[letterpaper]{geometry}", "x", "The package geometry is loaded twice", false),
        (r"\usepackage[foo]{xcolor}", "x", "The package xcolor has no option “foo”", false),
        ("Hello", "x", r"There is text before \begin{document}", false),
        (r"\newcommand{\emph}{x}", "x", r"\emph already exists", true),
        (r"\newcommand{\mine}{x}", r"\mien", r"LaTeX does not know \mien", true),
        (r"\newcommand{\unite}{x}", r"\unitee", r"LaTeX does not know \unitee", true),
        (r"\usepackage{xcolor}", r"\textcolor{bleu}{x}", "The color “bleu” is not known", true),
        (r"\pdfcompresslevel=9", "x", r"LaTeX does not know \pdfcompresslevel", true),
        (r"\usepackage[latin1]{inputenc}", "x", "The package inputenc is not needed", true),
        (r"\usepackage{fontspec}\setmainfont{No Such Font}", "x", "The font “No Such Font” is not on this computer", true),
        (r"\usepackage[frensh]{babel}", "x", "The language “frensh” is not known", true),
        (r"\usepackage{listings}", r"\lstset{language=JavaScript}", "This programming language is not known", false),
        (r"\usepackage{listings}", r"\lstinputlisting{code.py}", "The file code.py is not in the project", false),
        (r"\newcommand{\x}[1]{#1}", "\\x{a\n\nb", "A } is missing", true),
    ];

    fn check(texbin: &Path, folder: &mut BuildFolder, dir: &Path, document: &str, title: &str, repairs: bool) -> Result<(), String> {
        let _ = fs::remove_dir_all(dir);
        fs::create_dir_all(dir.join("images")).unwrap();
        fs::write(dir.join("main.tex"), document).unwrap();
        fs::write(dir.join("chapter-one.tex"), "One").unwrap();
        fs::write(dir.join("refs.bib"), "@book{knuth84,\n title={T}, author={K}, year={1984}, publisher={P}}\n").unwrap();
        image::RgbImage::new(4, 4).save(dir.join("images/plot.png")).unwrap();
        fs::write(dir.join("drawing.svg"), "<svg xmlns='http://www.w3.org/2000/svg'/>").unwrap();
        fs::write(dir.join("page.png"), "<!DOCTYPE html><html></html>").unwrap();
        fs::write(dir.join("old.gif"), b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;").unwrap();
        let mut compile = || {
            folder.clear();
            let result = compile_in(folder, dir, &dir.join("main.tex"), texbin, &Default::default());
            (problems(&result.log, dir, "main.tex"), result)
        };
        let (found, result) = compile();
        let Some(problem) = found.iter().find(|p| p.title.starts_with(title)) else {
            return Err(format!("{document}\nexpected {title}, found {found:#?}\n{}", result.log));
        };
        if result.ok != problem.warning {
            return Err(format!("{title}: wrong kind"));
        }
        if problem.fix.is_some() != repairs {
            return Err(format!("{document}\nrepair: {problem:#?}"));
        }
        if let Some(fix) = &problem.fix {
            if let Change::Picture { from, to, .. } = &fix.change {
                images::convert(&dir.join(from), &dir.join(to))?;
            }
            let file = dir.join(fix.change.file("main.tex").unwrap());
            let text = fs::read_to_string(&file).unwrap();
            let new = fix.change.apply(&text).ok_or_else(|| format!("{title}: cannot apply"))?;
            fs::write(&file, &new).unwrap();
            let (left, result) = compile();
            if left.iter().any(|p| p.title.starts_with(title))
                || !result.ok && !left.is_empty() && title != r"LaTeX does not know \includegraphics"
            {
                return Err(format!("{document}\nafter {:?}:\n{new}\n{left:#?}", fix.label));
            }
        }
        Ok(())
    }

    #[test]
    fn a_part_becomes_a_document() {
        let part = "% \\chapter{No}\n\\section{Été}\nThe text of the figure is \\textcolor{red}{red}, see \\url{http://a.b}.\n\\begin{tabularx}{5cm}{X}x\\end{tabularx}\n\\end{document}\n";
        let problem = only_a_part("parts/a.tex", part);
        let text = problem.fix.unwrap().change.apply(part).unwrap();
        let start = "\\documentclass[12pt,a4paper]{article}\n\\usepackage{xcolor}\n\\usepackage{tabularx}\n\\usepackage{hyperref}\n\n\\begin{document}\n\n% \\chapter{No}\n";
        assert!(text.starts_with(start), "{text}");
        assert_eq!(text.matches("\\end{document}").count(), 1);
        assert!(only_a_part("a.tex", "\\chapter{Un}")
            .fix
            .is_some_and(|f| matches!(f.change, Change::Document { start, .. } if start.contains("{report}"))));
        if let Some(texbin) = find_texbin() {
            let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-part");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("a.tex"), text).unwrap();
            let result = compile_in(&mut BuildFolder::new(), &dir, &dir.join("a.tex"), &texbin, &Default::default());
            let _ = fs::remove_dir_all(dir);
            assert!(result.ok, "{}", result.log);
        }
    }

    #[test]
    fn explains_and_repairs_common_mistakes() {
        let Some(texbin) = find_texbin() else {
            eprintln!("skipping: no xelatex found");
            return;
        };
        let class = "\\documentclass{article}\n";
        let mut cases: Vec<(String, &str, bool)> = Vec::new();
        cases.extend(
            BODIES
                .iter()
                .map(|(body, title, fix)| (format!("{class}\\begin{{document}}\nText.\n{body}\n\\end{{document}}\n"), *title, *fix)),
        );
        cases.extend(HEADS.iter().map(|(head, body, title, fix)| {
            (format!("{class}{head}\n\\begin{{document}}\nText.\n{body}\n\\end{{document}}\n"), *title, *fix)
        }));
        cases.push(("\\begin{document}\nx\n\\end{document}\n".into(), r"The document has no \documentclass", true));
        cases.push((format!("{class}\\begin{{document}}\nx\n"), "The document has no end", true));
        let base = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-help");
        let next = std::sync::atomic::AtomicUsize::new(0);
        let failed = std::sync::Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for worker in 0..4 {
                let (cases, next, failed, texbin, dir) = (&cases, &next, &failed, &texbin, base.join(worker.to_string()));
                scope.spawn(move || {
                    let mut folder = BuildFolder::new();
                    while let Some((document, title, repairs)) = cases.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        if let Err(e) = check(texbin, &mut folder, &dir, document, title, *repairs) {
                            failed.lock().unwrap().push(e);
                        }
                    }
                });
            }
        });
        let _ = fs::remove_dir_all(base);
        let failed = failed.into_inner().unwrap();
        assert!(failed.is_empty(), "{} of {} failed\n{}", failed.len(), cases.len(), failed.join("\n========\n"));
    }

    /// Compiles a document and returns the titles and advice of its problems.
    fn found(dir: &Path, body: &str) -> Option<Vec<(String, String, Option<usize>)>> {
        let texbin = find_texbin()?;
        fs::write(
            dir.join("main.tex"),
            format!("\\documentclass{{article}}\n\\usepackage{{graphicx}}\n\\begin{{document}}\nText.\n{body}\n\\end{{document}}\n"),
        )
        .unwrap();
        let result = compile_in(&mut BuildFolder::new(), dir, &dir.join("main.tex"), &texbin, &Default::default());
        let problems = problems(&result.log, dir, "main.tex").into_iter();
        Some(problems.map(|p| (p.title, p.advice, p.place.map(|(_, line)| line))).collect())
    }

    #[test]
    fn problems_of_the_computer_come_first() {
        let citation = "LaTeX Warning: Citation `a' on page 1 undefined on input line 3.";
        let titles = |log: &str| -> Vec<String> { problems(log, Path::new("nowhere"), "main.tex").into_iter().map(|p| p.title).collect() };
        // Other mistakes stay visible, because Biber may be blocked for good.
        let log = format!("! rustyteX (Biber): Biber could not be started, because Windows or the virus scanner blocks it.\n./main.tex:4: Missing $ inserted.\n{citation}\n");
        let found = titles(&log);
        assert!(found.len() == 2 && found[0].starts_with("Biber could not be started") && !found[1].contains("source"), "{found:?}");
        assert_eq!(titles(citation).len(), 1);
        assert_eq!(
            titles(&format!(
                "! rustyteX (LaTeX): LaTeX could not save its files, because the disk is full. Make some room, then try again.\n{log}"
            ))
            .len(),
            2
        );
    }

    #[test]
    fn finds_the_file_that_latex_may_not_read() {
        assert_eq!(refused("xelatex: ./parts/a b.tex: Permission denied"), Some("parts/a b.tex"));
        assert_eq!(refused("(c:/tex/l3backend-xetex.def)xelatex.exe: intro.tex: Permission denied\r"), Some("intro.tex"));
        assert_eq!(refused("This is about xelatex: a program: really"), None);
        assert_eq!(refused("No file main.aux."), None);
    }

    #[test]
    fn names_the_damaged_picture() {
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-damaged");
        fs::create_dir_all(&dir).unwrap();
        let mut noise = image::RgbImage::new(120, 90);
        noise.enumerate_pixels_mut().for_each(|(x, y, p)| *p = image::Rgb([(x * y) as u8, (x * 7) as u8, (y * 5) as u8]));
        noise.save(dir.join("good.png")).unwrap();
        let png = fs::read(dir.join("good.png")).unwrap();
        // A download that stopped, and the same with the name of another kind.
        fs::write(dir.join("half.png"), &png[..png.len() / 2]).unwrap();
        fs::write(dir.join("photo.jpg"), &png[..png.len() / 2]).unwrap();
        for name in ["half.png", "photo.jpg"] {
            let Some(found) = found(&dir, &format!("\\includegraphics{{good.png}}\n\n\\includegraphics{{{name}}}")) else {
                return;
            };
            let expected = (
                format!("LaTeX cannot read the picture {name}"),
                "The file is damaged. Copy or export the picture again.".to_owned(),
                Some(7),
            );
            assert_eq!(found, [expected]);
        }
        // The other pages are there, also the second time, and a gray box in place of the picture.
        let mut folder = BuildFolder::new();
        let compile =
            |folder: &mut BuildFolder| compile_in(folder, &dir, &dir.join("main.tex"), &find_texbin().unwrap(), &Default::default());
        for _ in 0..2 {
            let result = compile(&mut folder);
            assert!(result.ok && result.log.matches("Unable to load picture").count() == 1, "{}", result.log);
            let page = crate::pdf::render_page(std::sync::Arc::new(result.pdf.unwrap()), 0, 900).unwrap();
            let gray = page.rgba.as_chunks::<4>().0.iter().filter(|c| c[..3] == [237; 3]).count();
            assert!(gray > 5000, "{gray} gray pixels");
        }
        fs::write(dir.join("photo.jpg"), &png).unwrap();
        let result = compile(&mut folder);
        assert!(result.ok && problems(&result.log, &dir, "main.tex").is_empty(), "{}", result.log);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn photos_that_are_cut_or_lie_on_their_side_are_noticed() {
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-photos");
        fs::create_dir_all(&dir).unwrap();
        let photo = images::tests::photo(6);
        fs::write(dir.join("side.jpg"), &photo).unwrap();
        fs::write(dir.join("side-2.jpg"), &photo).unwrap();
        fs::write(dir.join("cut.jpg"), &photo[..photo.len() - 40]).unwrap();
        fs::write(dir.join("good.jpg"), images::tests::photo(1)).unwrap();
        // Some cameras write more after the photo.
        fs::write(dir.join("more.jpeg"), [images::tests::photo(1), b"MotionPhoto_Data".to_vec()].concat()).unwrap();
        let body = "\\includegraphics{good.jpg}\\includegraphics{more.jpeg}\n\\includegraphics[angle=-90]{side-2}\n\n\\includegraphics[width=3cm]{side}\n\\includegraphics{cut.jpg}";
        let Some(found) = found(&dir, body) else {
            return;
        };
        let expected = [
            ("The photo side.jpg lies on its side", "LaTeX shows photos the way the camera was held.", 8),
            ("A part of the photo cut.jpg is missing", "Copy or download it again.", 9),
        ];
        assert_eq!(found, expected.map(|(title, advice, line)| (title.to_owned(), advice.to_owned(), Some(line))));
        let log = format!("{TURNED}'side.jpg'\n");
        let fix = problems(&log, &dir, "main.tex").remove(0).fix.unwrap();
        assert_eq!((fix.label.as_str(), &fix.change), ("Turn it", &Change::Turn("side.jpg".into())));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    #[cfg(windows)]
    fn files_in_use_are_not_called_missing() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-in-use");
        fs::create_dir_all(&dir).unwrap();
        image::RgbImage::new(20, 20).save(dir.join("plot.png")).unwrap();
        fs::write(dir.join("intro.tex"), "Hello").unwrap();
        fs::write(dir.join("refs.bib"), "@book{a, title={T}, author={K}, year={1984}, publisher={P}}").unwrap();
        let cases = [
            ("intro.tex", "\\input{intro}"),
            ("intro.tex", "\\include{intro}"),
            ("plot.png", "\\includegraphics{plot.png}"),
            ("plot.png", "\\includegraphics{plot}"),
            ("refs.bib", "\\cite{a}\\bibliographystyle{plain}\\bibliography{refs}"),
        ];
        for (name, body) in cases {
            let user = fs::OpenOptions::new().read(true).share_mode(0).open(dir.join(name)).unwrap();
            let Some(found) = found(&dir, body) else {
                return;
            };
            drop(user);
            let expected = (
                format!("LaTeX cannot read {name}, because another program is using it"),
                "Close it there, then try again.".to_owned(),
                Some(5),
            );
            assert!(found.contains(&expected), "{body}: {found:?}");
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn old_encodings_become_readable() {
        assert_eq!(decode(b"\xe9t\xe9 \x80"), ("été €".into(), true));
        assert_eq!(decode("\u{feff}été".as_bytes()), ("été".into(), false));
        assert_eq!(decode(&[0xff, 0xfe, 0xe9, 0]), ("é".into(), true));
    }

    #[test]
    fn a_language_can_be_missing_or_misspelled() {
        let ask = |name: &str| {
            problems(&format!("babel.sty:4330: Package babel Error: Unknown option '{name}'.\n"), Path::new("no-such-folder"), "a.tex")
                .remove(0)
        };
        assert!(ask("french").title.contains("not installed") && ask("french").advice.contains("one click"));
        assert!(ask("frensh").title.contains("not known") && ask("frensh").advice.contains("Did you mean french?"));
        assert!(ask("klingon").advice.contains("spelling"));
    }

    #[test]
    fn follow_up_errors_are_left_out() {
        let log = "./a.tex:3: LaTeX Error: Environment foo undefined.\n./a.tex:4: LaTeX Error: \\begin{document} on input line 2 ended by \\end{foo}.\n";
        assert_eq!(problems(log, Path::new("no-such-folder"), "a.tex").len(), 1);
    }

    #[test]
    fn any_log_is_accepted() {
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-help-any");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.tex"), "é_x\n\\é{\n}$\n").unwrap();
        let mut random = crate::random_tests::Random(9);
        const PARTS: [&str; 17] = [
            "./main.tex:1: ",
            "./main.tex:99: ",
            "! ",
            "\n",
            "l.1 ",
            "l.2 é",
            "Missing $ inserted.",
            "Undefined control sequence.",
            "File `",
            "' not found",
            "\\é",
            "_",
            "LaTeX Error: \\begin{",
            "} on input line 9 ended by \\end{",
            "}",
            "Misplaced \\noalign",
            "File ended while scanning",
        ];
        for _ in 0..3000 {
            let log: String = (0..12).map(|_| PARTS[random.below(PARTS.len())]).collect();
            for problem in problems(&log, &dir, "main.tex") {
                if let Some(fix) = problem.fix {
                    let _ = fix.change.apply("é_x\n\\é{\n}$\n");
                }
            }
        }
        let _ = fs::remove_dir_all(dir);
    }
}
