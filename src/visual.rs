// The visual editor: the same source text, but with its markup hidden and formulas, tables and
// images drawn in place. Markup next to the cursor is shown, so it can always be edited.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::SystemTime;

use eframe::egui::text::{LayoutJob, LayoutSection, TextFormat};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, FontFamily, FontId, Galley, Pos2, Rect, Stroke};

use crate::latex::{literal, Literal};
use crate::math::{self, Formula, Formulas, Shown};
use crate::pdf;
use crate::theme::{semibold_family, Palette};

const LIST_INDENT: f32 = 26.0;
/// Widest picture that is kept, in pixels.
const LARGEST_IMAGE: u32 = 1400;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Style {
    bold: bool,
    italic: bool,
    mono: bool,
    /// Text size relative to normal text, in percent. 0 means normal.
    size: u16,
    look: Look,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Look {
    #[default]
    Plain,
    Link,
    /// The name of a citation or reference.
    Tag,
    Quiet,
}

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Text(Style),
    /// Source code that is not translated, or that the cursor is in.
    Code,
    Comment,
    Hidden,
    /// Hidden text with a drawing in its place.
    Drawing(Drawing),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Drawing {
    Formula {
        source: String,
        display: bool,
    },
    Table {
        source: String,
        caption: String,
    },
    Image {
        path: String,
        caption: String,
    },
    /// The mark of a list item.
    Mark(String),
    /// A named part of the document, such as its settings.
    Label(String),
    Title {
        title: String,
        author: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
struct Piece {
    range: Range<usize>,
    kind: Kind,
    /// Distance of the lines from the left edge.
    indent: f32,
    starts_line: bool,
}

struct Parser<'a> {
    text: &'a str,
    /// Source to show because the cursor is there.
    reveal: Option<Range<usize>>,
    formulas: std::iter::Peekable<std::vec::IntoIter<Formula>>,
    out: Vec<Piece>,
    /// Open lists: the number of the last item, or None for bullets.
    lists: Vec<Option<usize>>,
    /// How many commands are around the current text.
    depth: usize,
}

/// Deeper commands stay code, because every level needs space on the stack.
const DEEPEST: usize = 40;

const HEADINGS: [(&str, u16); 7] = [
    ("part", 200),
    ("chapter", 180),
    ("section", 150),
    ("subsection", 125),
    ("subsubsection", 110),
    ("paragraph", 100),
    ("subparagraph", 100),
];

/// Longest group that is looked at, so that missing brackets cost little.
const LONGEST: usize = 20_000;

/// The end of a group that starts with the bracket at `at`.
fn group_end(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let (open, close) = match bytes.get(at)? {
        b'{' => (b'{', b'}'),
        b'[' => (b'[', b']'),
        _ => return None,
    };
    let mut depth = 0;
    let mut i = at;
    while i < bytes.len().min(at + LONGEST) {
        match bytes[i] {
            b'\\' => i += 1,
            b if b == open => depth += 1,
            b if b == close => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            // Groups do not go on after an empty line, so a missing bracket stays harmless.
            b'\n' if bytes[i + 1..].starts_with(b"\n") || bytes[i + 1..].starts_with(b"\r\n") => return None,
            _ => {}
        }
        i += 1;
    }
    None
}

/// The text in the braces after a command.
fn argument<'a>(text: &'a str, command: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = text[from..].find(command) {
        let mut at = from + i + command.len();
        if text[at..].starts_with('[') {
            at = group_end(text, at)?;
        }
        if text[at..].starts_with('{') {
            let end = group_end(text, at)?;
            return Some(&text[at + 1..end - 1]);
        }
        from = at;
    }
    None
}

/// Text without commands, for captions and titles.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.peek() {
                Some(n) if n.is_ascii_alphabetic() => {
                    let mut name = String::new();
                    while let Some(n) = chars.next_if(|n| n.is_ascii_alphabetic()) {
                        name.push(n);
                    }
                    if name == "and" {
                        out.push(',');
                    }
                }
                Some('\\') => {
                    chars.next();
                    out.push(' ');
                }
                _ => {}
            },
            '{' | '}' | '$' => {}
            '~' | '\n' => out.push(' '),
            c => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl<'a> Parser<'a> {
    fn push(&mut self, range: Range<usize>, kind: Kind) {
        if range.is_empty() {
            return;
        }
        let starts_line = range.start == 0 || self.text.as_bytes()[range.start - 1] == b'\n';
        let indent = self.lists.len() as f32 * LIST_INDENT;
        self.out.push(Piece { range, kind, indent, starts_line });
    }

    fn touched(&self, range: &Range<usize>) -> bool {
        self.reveal.as_ref().is_some_and(|r| r.start <= range.end && range.start <= r.end)
    }

    /// Hides markup unless the cursor is in the construct it belongs to.
    fn markup(&mut self, range: Range<usize>, touched: bool) {
        self.push(range, if touched { Kind::Code } else { Kind::Hidden });
    }

    /// A command around text: hides the command, then goes on with the text in another style.
    fn styled(&mut self, start: usize, open: usize, end: usize, style: Style) -> usize {
        if self.depth >= DEEPEST {
            self.push(start..end, Kind::Code);
            return end;
        }
        let touched = self.touched(&(start..end));
        self.markup(start..open, touched);
        self.depth += 1;
        self.run(open..end - 1, style);
        self.depth -= 1;
        self.markup(end - 1..end, touched);
        end
    }

    fn drawing(&mut self, range: Range<usize>, drawing: Drawing) -> usize {
        let end = range.end;
        let kind = if self.touched(&range) { Kind::Code } else { Kind::Drawing(drawing) };
        self.push(range, kind);
        end
    }

    /// The end of the line if nothing else is on it, so hidden commands do not leave empty lines.
    fn rest_of_line(&self, at: usize) -> usize {
        let line = self.text[at..].find('\n').map_or(self.text.len(), |i| at + i + 1);
        if self.text[at..line].trim().is_empty() {
            line
        } else {
            at
        }
    }

    fn run(&mut self, range: Range<usize>, style: Style) {
        let text = self.text;
        let bytes = text.as_bytes();
        let mut i = range.start;
        let mut from = i;
        while i < range.end {
            while self.formulas.peek().is_some_and(|f| f.range.start < i) {
                self.formulas.next();
            }
            let line_start = i == 0 || bytes[i - 1] == b'\n';
            let special = matches!(bytes[i], b'\\' | b'%' | b'$' | b'~' | b'{' | b'}');
            let blank = line_start && matches!(bytes[i], b' ' | b'\t');
            if !special && !blank {
                i += text[i..].chars().next().map_or(1, char::len_utf8);
                if bytes[i - 1] == b'\n' {
                    // Every line is a piece of its own, because lines can be indented.
                    self.push(from..i, Kind::Text(style));
                    from = i;
                }
                continue;
            }
            self.push(from..i, Kind::Text(style));
            i = if blank {
                let end = i + bytes[i..range.end].iter().take_while(|b| matches!(b, b' ' | b'\t')).count();
                self.push(i..end, Kind::Hidden);
                end
            } else {
                self.construct(i, range.end, style)
            }
            .clamp(i + 1, range.end);
            from = i;
        }
        self.push(from..i, Kind::Text(style));
    }

    /// Handles whatever starts at a special character. Returns where it ends.
    fn construct(&mut self, i: usize, limit: usize, style: Style) -> usize {
        let text = self.text;
        let bytes = text.as_bytes();
        if let Some(formula) = self.formulas.next_if(|f| f.range.start == i && f.range.end <= limit) {
            let source = math::normalized(text, &formula);
            let drawing = Drawing::Formula { source, display: formula.display };
            return self.drawing(formula.range, drawing);
        }
        match bytes[i] {
            b'%' => {
                let end = text[i..limit].find('\n').map_or(limit, |n| i + n);
                self.push(i..end, Kind::Comment);
                return end;
            }
            b'~' => {
                self.push(i..i + 1, Kind::Comment);
                return i + 1;
            }
            b'\\' => {}
            _ => {
                self.push(i..i + 1, Kind::Code);
                return i + 1;
            }
        }
        let letters = bytes[i + 1..].iter().take_while(|b| b.is_ascii_alphabetic()).count();
        if letters == 0 {
            let next = text[i + 1..limit].chars().next();
            let end = i + 1 + next.map_or(0, char::len_utf8);
            if next.is_some_and(|c| "%&_$#{}".contains(c)) {
                let touched = self.reveal.as_ref().is_some_and(|r| r.start == i + 1 && r.is_empty());
                self.markup(i..i + 1, touched);
                self.push(i + 1..end, Kind::Text(style));
            } else {
                self.push(i..end, Kind::Comment);
            }
            return end;
        }
        let name = &text[i + 1..i + 1 + letters];
        if let Some(Literal { code, end }) = literal(text, i).filter(|literal| name != "begin" && literal.end <= limit) {
            let touched = self.touched(&(i..end));
            self.markup(i..code.start, touched);
            self.push(code.clone(), Kind::Text(Style { mono: true, ..style }));
            self.markup(code.end..end, touched);
            return end;
        }
        let mut at = i + 1 + letters;
        if bytes.get(at) == Some(&b'*') {
            at += 1;
        }
        // The braces after the command, behind any settings in brackets.
        let mut open = at;
        while bytes.get(open) == Some(&b'[') {
            match group_end(text, open) {
                Some(end) => open = end,
                None => break,
            }
        }
        let group = group_end(text, open).filter(|end| bytes[open] == b'{' && *end <= limit);
        let whole = i..group.unwrap_or(open).min(limit);

        if let (Some((_, size)), Some(end)) = (HEADINGS.iter().find(|(n, _)| *n == name), group) {
            return self.styled(i, open + 1, end, Style { bold: true, size: *size, ..Style::default() });
        }
        let changed = match name {
            "textbf" => Some(Style { bold: true, ..style }),
            "emph" | "textit" | "textsl" => Some(Style { italic: true, ..style }),
            "texttt" => Some(Style { mono: true, ..style }),
            "underline" | "textsc" | "textrm" | "textsf" | "mbox" | "text" => Some(style),
            "footnote" => Some(Style { size: 85, look: Look::Quiet, ..Style::default() }),
            "caption" => Some(Style { look: Look::Quiet, ..style }),
            "url" => Some(Style { look: Look::Link, ..style }),
            "ref" | "eqref" | "pageref" | "autoref" | "cref" | "Cref" | "cite" | "citep" | "citet" | "parencite" | "textcite" => {
                Some(Style { look: Look::Tag, ..Style::default() })
            }
            _ => None,
        };
        if let (Some(style), Some(end)) = (changed, group) {
            return self.styled(i, open + 1, end, style);
        }
        match (name, group) {
            ("href", Some(end)) => {
                if let Some(last) = group_end(text, end).filter(|last| *last <= limit) {
                    return self.styled(i, end + 1, last, Style { look: Look::Link, ..style });
                }
            }
            ("label", Some(_)) => {
                let touched = self.touched(&whole);
                self.markup(whole.clone(), touched);
                return whole.end;
            }
            ("begin", Some(_)) => return self.begin(i, open, whole.end, limit),
            ("end", Some(end)) => {
                let environment = &text[open + 1..end - 1];
                if ["itemize", "enumerate", "description"].contains(&environment) {
                    self.lists.pop();
                }
                let touched = self.touched(&(i..end));
                let end = if touched { end } else { self.rest_of_line(end).min(limit) };
                self.markup(i..end, touched);
                return end;
            }
            ("item", _) => {
                let number = self.lists.last_mut().and_then(|list| {
                    let number = list.as_mut()?;
                    *number += 1;
                    Some(*number)
                });
                let custom = bytes.get(at) == Some(&b'[');
                let mark = if custom {
                    plain(&text[at + 1..open.max(at + 2) - 1])
                } else {
                    number.map_or("\u{2022}".to_owned(), |n| format!("{n}."))
                };
                let mut end = if custom { open } else { at };
                end += usize::from(bytes.get(end) == Some(&b' '));
                let end = end.min(limit);
                // The cursor at the start of the item's text does not count.
                let inside = self.reveal.as_ref().is_some_and(|r| r.start < end && i <= r.end);
                self.push(i..end, if inside { Kind::Code } else { Kind::Drawing(Drawing::Mark(mark)) });
                return end;
            }
            ("maketitle", _) => {
                let title = argument(text, "\\title").map(plain).unwrap_or_default();
                let author = argument(text, "\\author").map(plain).unwrap_or_default();
                if !title.is_empty() {
                    return self.drawing(i..at, Drawing::Title { title, author });
                }
            }
            ("tableofcontents", _) => return self.drawing(i..at, Drawing::Label(t!("Table of contents").into())),
            ("listoffigures", _) => return self.drawing(i..at, Drawing::Label(t!("List of figures").into())),
            ("listoftables", _) => return self.drawing(i..at, Drawing::Label(t!("List of tables").into())),
            ("bibliography" | "printbibliography", _) => {
                return self.drawing(whole, Drawing::Label(t!("Bibliography").into()));
            }
            ("input" | "include", Some(end)) => {
                let file = &text[open + 1..end - 1];
                return self.drawing(whole, Drawing::Label(t!("Contents of {file}", file)));
            }
            ("includegraphics", Some(end)) => {
                let path = text[open + 1..end - 1].trim().to_owned();
                return self.drawing(whole, Drawing::Image { path, caption: String::new() });
            }
            ("centering" | "noindent" | "raggedright" | "bibliographystyle", _) => {
                let touched = self.touched(&whole);
                let end = if touched { whole.end } else { self.rest_of_line(whole.end).min(limit) };
                self.markup(i..end, touched);
                return end;
            }
            _ => {}
        }
        // Anything else stays code, with all its arguments.
        let mut end = whole.end;
        while matches!(bytes.get(end), Some(b'{' | b'[')) {
            match group_end(text, end).filter(|e| *e <= limit) {
                Some(next) => end = next,
                None => break,
            }
        }
        self.push(i..end, Kind::Code);
        end
    }

    fn begin(&mut self, i: usize, open: usize, after: usize, limit: usize) -> usize {
        let text = self.text;
        let environment = &text[open + 1..after - 1];
        let close = format!("\\end{{{environment}}}");
        let whole = text[after..limit].find(&close).map(|n| i..after + n + close.len());
        let inside = whole.as_ref().map_or("", |w| &text[after..w.end - close.len()]);
        let caption = argument(inside, "\\caption").map(plain).unwrap_or_default();
        match (environment.trim_end_matches('*'), whole) {
            ("figure", Some(whole)) if inside.matches("\\includegraphics").count() == 1 => {
                if let Some(path) = argument(inside, "\\includegraphics") {
                    return self.drawing(whole, Drawing::Image { path: path.trim().to_owned(), caption });
                }
            }
            ("table", Some(whole)) if inside.matches("\\begin{tabular}").count() == 1 => {
                let start = inside.find("\\begin{tabular}").unwrap_or(0);
                if let Some(end) = inside.find("\\end{tabular}").filter(|end| *end > start) {
                    let source = inside[start..end + "\\end{tabular}".len()].to_owned();
                    return self.drawing(whole, Drawing::Table { source, caption });
                }
            }
            ("tabular", Some(whole)) => {
                let source = text[whole.clone()].to_owned();
                return self.drawing(whole, Drawing::Table { source, caption: String::new() });
            }
            (name, Some(whole)) if name == "tikzpicture" || literal(text, i).is_some() => {
                self.push(whole.clone(), Kind::Code);
                return whole.end;
            }
            ("itemize" | "enumerate" | "description", _) => {
                self.lists.push((environment == "enumerate").then_some(0));
            }
            (
                name @ ("abstract" | "theorem" | "lemma" | "proof" | "definition" | "corollary" | "proposition" | "remark" | "example"
                | "frame"),
                _,
            ) => {
                let mut end = after;
                if text[end..].starts_with('[') {
                    end = group_end(text, end).unwrap_or(end);
                }
                // Slides have their title in a second argument.
                let mut label = name[..1].to_uppercase() + &name[1..];
                if name == "frame" && text[end..].starts_with('{') {
                    let title = end;
                    end = group_end(text, end).unwrap_or(end);
                    label = t!("Slide: {title}", title = plain(&text[title..end]));
                }
                return self.drawing(i..end.min(limit), Drawing::Label(label));
            }
            _ => {}
        }
        // Settings of the environment are hidden with it.
        let mut end = after;
        while text[end..].starts_with(['[', '{']) {
            match group_end(text, end).filter(|e| *e <= limit) {
                Some(next) => end = next,
                None => break,
            }
        }
        let touched = self.touched(&(i..end));
        let end = if touched { end } else { self.rest_of_line(end).min(limit) };
        self.markup(i..end, touched);
        end
    }
}

fn parse(text: &str, reveal: Option<Range<usize>>) -> Vec<Piece> {
    let formulas = math::formulas(text).into_iter().peekable();
    let mut parser = Parser { text, reveal, formulas, out: Vec::new(), lists: Vec::new(), depth: 0 };
    const BEGIN: &str = "\\begin{document}";
    let mut start = 0;
    if let Some(at) = text.find(BEGIN) {
        start = at + BEGIN.len();
        if parser.touched(&(0..start)) {
            parser.push(0..start, Kind::Code);
        } else {
            parser.push(0..start, Kind::Drawing(Drawing::Label(t!("Document settings").into())));
        }
    }
    parser.run(start..text.len(), Style::default());
    parser.out
}

/// Checks that no part of the text gets lost.
#[cfg(test)]
pub fn check(text: &str, reveal: Option<Range<usize>>) {
    let pieces = parse(text, reveal);
    let mut end = 0;
    for piece in &pieces {
        assert_eq!(piece.range.start, end);
        end = piece.range.end;
    }
    assert_eq!(end, text.len());
}

/// Pictures from the project, loaded in the background.
#[derive(Default)]
pub struct Images {
    done: HashMap<PathBuf, Shown>,
    /// What the files were like when they were loaded.
    seen: HashMap<PathBuf, Option<(SystemTime, u64)>>,
    /// The files that names in the document mean, so typing does not have to ask the disk.
    found: HashMap<String, Option<PathBuf>>,
    folders: Vec<PathBuf>,
    channel: Option<(Sender<Loaded>, Receiver<Loaded>)>,
    /// Loads small versions, for lists.
    small: bool,
}

type Loaded = (PathBuf, Result<egui::ColorImage, String>);

impl Images {
    pub fn small() -> Self {
        Self { small: true, ..Default::default() }
    }

    /// Looks for the picture in all `folders`, beginning with the first one.
    pub fn get(&mut self, ctx: &egui::Context, folders: &[PathBuf], name: &str) -> Shown {
        if self.folders != folders {
            self.folders = folders.to_vec();
            self.found.clear();
        }
        if !self.found.contains_key(name) {
            self.found.insert(name.to_owned(), find(folders, name));
        }
        let Some(path) = self.found.get(name).cloned().flatten() else {
            return Shown::Failed(t!("Image not found").to_owned());
        };
        if let Some(shown) = self.done.get(&path) {
            return shown.clone();
        }
        self.done.insert(path.clone(), Shown::Waiting);
        self.seen.insert(path.clone(), state(&path));
        let (tx, _) = self.channel.get_or_insert_with(channel);
        let (tx, ctx) = (tx.clone(), ctx.clone());
        let small = self.small;
        std::thread::spawn(move || {
            let largest = if small { 240 } else { LARGEST_IMAGE };
            let image = crate::store::guarded(|| load(&path, largest));
            let _ = tx.send((path, image));
            ctx.request_repaint();
        });
        Shown::Waiting
    }

    /// Loads the picture again the next time, because the file may have changed.
    pub fn forget(&mut self, path: &Path) {
        self.found.clear();
        self.done.remove(path);
        // Pictures that were looked at a while ago need not stay in memory.
        if !self.small && self.done.len() > 8 {
            self.done.clear();
        }
    }

    /// Notices pictures that were added or changed by another program. Returns whether one changed.
    pub fn look_again(&mut self) -> bool {
        self.found.clear();
        let changed = |path: &Path| self.seen.get(path).is_some_and(|before| state(path) != *before);
        let old: Vec<PathBuf> = self.done.keys().filter(|path| changed(path)).cloned().collect();
        for path in &old {
            self.done.remove(path);
        }
        !old.is_empty()
    }

    /// Collects loaded pictures. Returns whether there were any.
    pub fn update(&mut self, ctx: &egui::Context) -> bool {
        let Some((_, rx)) = &self.channel else {
            return false;
        };
        let mut changed = false;
        while let Ok((path, image)) = rx.try_recv() {
            changed = true;
            let shown = match image {
                Ok(image) => {
                    let size = vec2(image.width() as f32, image.height() as f32);
                    let texture = ctx.load_texture("image", image, egui::TextureOptions::LINEAR);
                    Shown::Ready { texture, size, depth: 0.0 }
                }
                Err(message) => Shown::Failed(message),
            };
            self.done.insert(path, shown);
        }
        changed
    }
}

/// The file of a picture. LaTeX allows to leave out the ending.
fn find(folders: &[PathBuf], name: &str) -> Option<PathBuf> {
    // Windows would connect to the computer in such a path, and sign the user in there.
    let foreign = |path: &Path| cfg!(windows) && path.to_string_lossy().starts_with(['/', '\\']);
    let places = folders.iter().filter(|_| !foreign(Path::new(name)));
    let mut files = places.flat_map(|folder| ["", ".pdf", ".png", ".jpg", ".jpeg"].map(|ending| folder.join(format!("{name}{ending}"))));
    files.find(|path| path.is_file())
}

/// When the file was changed, and its size.
fn state(path: &Path) -> Option<(SystemTime, u64)> {
    let data = path.metadata().ok()?;
    Some((data.modified().ok()?, data.len()))
}

fn load(path: &Path, largest: u32) -> Result<egui::ColorImage, String> {
    let bytes = std::fs::read(path).map_err(|_| t!("Image not found").to_owned())?;
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        let page = pdf::render_page(bytes.into(), 0, largest)?;
        return Ok(egui::ColorImage::from_rgba_unmultiplied(page.size, &page.rgba));
    }
    decode(&bytes, largest)
}

pub fn decode(bytes: &[u8], largest: u32) -> Result<egui::ColorImage, String> {
    let mut image = image::load_from_memory(bytes).map_err(|_| t!("This image cannot be shown").to_owned())?;
    if image.width() > largest || image.height() > largest {
        image = image.thumbnail(largest, largest);
    }
    let image = image.to_rgba8();
    Ok(egui::ColorImage::from_rgba_unmultiplied([image.width() as usize, image.height() as usize], &image))
}

/// Something to draw at a character of the laid out text.
#[derive(Clone)]
pub struct Placed {
    at: usize,
    pub range: Range<usize>,
    size: egui::Vec2,
    pub drawing: Drawing,
    shown: Option<Shown>,
    indent: f32,
}

pub struct Setting<'a> {
    pub palette: &'a Palette,
    pub font_size: f32,
    pub width: f32,
    /// Where the pictures are.
    pub folders: Vec<PathBuf>,
    /// The number of files in the project. A new one can be a picture that was missing.
    pub files: usize,
}

/// Lays out the text without its markup. Also returns what to draw between the text.
pub fn layout(
    ctx: &egui::Context,
    text: &str,
    reveal: Option<Range<usize>>,
    look: &Setting,
    formulas: &mut Formulas,
    images: &mut Images,
) -> (LayoutJob, Vec<Placed>) {
    let p = look.palette;
    let base = look.font_size * 1.1;
    let line = |size: f32| (size * 1.6).round();
    let mut job = LayoutJob { text: text.to_owned(), ..Default::default() };
    job.wrap.max_width = look.width;
    let mut placed = Vec::new();
    let mut chars = 0;
    let mut counted = 0;
    let hidden = |height: f32| TextFormat {
        font_id: FontId::proportional(0.001),
        color: Color32::TRANSPARENT,
        line_height: Some(height),
        ..Default::default()
    };
    let mut add = |range: Range<usize>, format: TextFormat, leading_space: f32, wrap_indent: f32| {
        if !range.is_empty() {
            let byte_range = egui::text::ByteIndex(range.start)..egui::text::ByteIndex(range.end);
            job.sections.push(LayoutSection { leading_space, wrap_indent, byte_range, format });
        }
    };
    let code =
        TextFormat { font_id: FontId::monospace(base * 0.88), color: p.command, line_height: Some(line(base)), ..Default::default() };
    for piece in parse(text, reveal) {
        let Piece { range, kind, indent, starts_line } = piece;
        let lead = if starts_line { indent } else { 0.0 };
        chars += text[counted..range.start].chars().count();
        counted = range.start;
        let drawing = match kind {
            Kind::Hidden => {
                add(range, hidden(0.5), lead, indent);
                continue;
            }
            Kind::Code => {
                add(range, code.clone(), lead, indent);
                continue;
            }
            Kind::Comment => {
                add(range, TextFormat { color: p.comment, ..code.clone() }, lead, indent);
                continue;
            }
            Kind::Text(style) => {
                let size = base * if style.size == 0 { 1.0 } else { style.size as f32 / 100.0 };
                let family = match (style.mono, style.bold) {
                    (true, _) => FontFamily::Monospace,
                    (_, true) => semibold_family(),
                    _ => FontFamily::Proportional,
                };
                let color = match style.look {
                    Look::Plain => p.text,
                    Look::Link => p.command,
                    Look::Tag => p.argument,
                    Look::Quiet => p.muted,
                };
                let mut format = TextFormat {
                    font_id: FontId::new(size, family),
                    color,
                    italics: style.italic,
                    line_height: Some(line(size)),
                    ..Default::default()
                };
                if style.look == Look::Link {
                    format.underline = Stroke::new(1.0, color.gamma_multiply(0.5));
                }
                if style.look == Look::Tag {
                    format.background = p.hover;
                    format.expand_bg = 1.0;
                }
                // Indentation inside a line was hidden before this text, so it has the space.
                add(range, format, lead, indent);
                continue;
            }
            Kind::Drawing(drawing) => drawing,
        };

        let room = (look.width - indent - 8.0).max(60.0);
        let caption_height = |caption: &str| if caption.is_empty() { 0.0 } else { line(base * 0.9) };
        // The size on the screen, the height of the line, and the space to leave in it.
        let mut shown = None;
        let (size, height, space) = match &drawing {
            Drawing::Formula { source, display } => {
                let result = formulas.get(source, *display);
                let Shown::Ready { size, depth, .. } = &result else {
                    let color = if matches!(result, Shown::Failed(_)) { p.error } else { p.math };
                    add(range, TextFormat { color, ..code.clone() }, lead, indent);
                    continue;
                };
                let scale = (base * 1.12 / 10.0).min(room / size.x);
                let (size, depth) = (*size * scale, depth * scale);
                shown = Some(result);
                if *display {
                    (size, size.y + 14.0, 0.0)
                } else {
                    // Text sits about a third of the line height above the bottom of the line.
                    (size, (size.y - depth + line(base) * 0.36).max(line(base)), size.x + 1.0)
                }
            }
            Drawing::Table { source, caption } => {
                let result = formulas.get(source, false);
                let Shown::Ready { size, .. } = &result else {
                    add(range, code.clone(), lead, indent);
                    continue;
                };
                let size = *size * (base * 1.05 / 10.0).min(room / size.x);
                shown = Some(result);
                (size, size.y + 24.0 + caption_height(caption), 0.0)
            }
            Drawing::Image { path, caption } => {
                let result = images.get(ctx, &look.folders, path);
                let size = match &result {
                    Shown::Ready { size, .. } => *size * (room * 0.8 / size.x).min(320.0 / size.y).min(1.0),
                    _ => vec2(room * 0.6, 90.0),
                };
                shown = Some(result);
                (size, size.y + 24.0 + caption_height(caption), 0.0)
            }
            Drawing::Mark(_) => (vec2(0.0, line(base)), line(base), 0.0),
            Drawing::Label(_) => (vec2(0.0, 24.0), 34.0, 0.0),
            Drawing::Title { author, .. } => {
                (vec2(0.0, 0.0), line(base * 1.9) + 20.0 + if author.is_empty() { 0.0 } else { line(base) }, 0.0)
            }
        };
        let first = range.start + text[range.clone()].chars().next().map_or(0, char::len_utf8);
        // A gap between two invisible characters makes room for the drawing. Lines of the source
        // after the first one take no space.
        let rest = text[first..range.end].find('\n').map_or(range.end, |n| first + n);
        add(range.start..first, hidden(height), lead, indent);
        add(first..rest, hidden(height), space, indent);
        add(rest..range.end, hidden(0.5), 0.0, indent);
        placed.push(Placed { at: chars, range, size, drawing, shown, indent });
    }
    if job.sections.is_empty() {
        let format = TextFormat { line_height: Some(line(base)), font_id: FontId::proportional(base), ..Default::default() };
        job.sections.push(LayoutSection {
            leading_space: 0.0,
            wrap_indent: 0.0,
            byte_range: egui::text::ByteIndex(0)..egui::text::ByteIndex(0),
            format,
        });
    }
    (job, placed)
}

/// Draws formulas, images and marks. Returns where the tables are, to open them with a click.
pub fn paint(ui: &egui::Ui, galley: &Galley, origin: Pos2, placed: &[Placed], look: &Setting) -> Vec<(Rect, usize)> {
    let p = look.palette;
    let base = look.font_size * 1.1;
    let clip = ui.clip_rect();
    let painter = ui.painter();
    let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    let mut tables = Vec::new();
    for item in placed {
        let cursor = egui::text::CCursor::new(item.at);
        let caret = galley.pos_from_cursor(cursor).translate(origin.to_vec2());
        let row = galley.rows.iter().find(|row| {
            let top = origin.y + row.pos.y;
            top <= caret.center().y && caret.center().y <= top + row.row.size.y
        });
        let Some(row) = row else {
            continue;
        };
        let top = origin.y + row.pos.y;
        let rect = Rect::from_min_max(pos2(origin.x + item.indent, top), pos2(origin.x + look.width, top + row.row.size.y));
        if !rect.expand(60.0).intersects(clip) {
            continue;
        }
        let quiet = |at: Pos2, text: &str| {
            let galley = painter.layout(text.to_owned(), FontId::proportional(base * 0.9), p.muted, rect.width());
            painter.galley(at - vec2(galley.size().x / 2.0, 0.0), galley, p.muted);
        };
        match &item.drawing {
            Drawing::Formula { display: false, .. } => {
                if let Some(Shown::Ready { texture, size, depth }) = &item.shown {
                    // Align with the baseline of normal text in the same row.
                    let text = row.glyphs.iter().find(|g| g.font_height > 4.0);
                    let baseline = text.map_or(rect.bottom() - rect.height() * 0.36, |g| top + g.pos.y);
                    let below = depth * item.size.y / size.y;
                    let at = pos2(caret.left(), baseline + below - item.size.y);
                    painter.image(texture.id(), Rect::from_min_size(at, item.size), whole, p.text);
                }
            }
            Drawing::Formula { .. } => {
                if let Some(Shown::Ready { texture, .. }) = &item.shown {
                    let at = Rect::from_center_size(rect.center(), item.size);
                    painter.image(texture.id(), at, whole, p.text);
                }
            }
            Drawing::Table { caption, .. } => {
                let at = Rect::from_center_size(pos2(rect.center().x, rect.top() + 12.0 + item.size.y / 2.0), item.size);
                let area = at.expand2(vec2(10.0, 6.0));
                let hover = ui.rect_contains_pointer(area);
                let hover = ui.ctx().animate_bool_responsive(egui::Id::unique(("table", item.at)), hover);
                painter.rect_filled(area, CornerRadius::same(5), p.hover.gamma_multiply(hover));
                if let Some(Shown::Ready { texture, .. }) = &item.shown {
                    painter.image(texture.id(), at, whole, p.text);
                }
                quiet(pos2(rect.center().x, at.bottom() + 8.0), caption);
                tables.push((area, item.range.start));
            }
            Drawing::Image { caption, path } => {
                let at = Rect::from_center_size(pos2(rect.center().x, rect.top() + 10.0 + item.size.y / 2.0), item.size);
                match &item.shown {
                    Some(Shown::Ready { texture, .. }) => {
                        painter.image(texture.id(), at, whole, Color32::WHITE);
                    }
                    other => {
                        painter.rect_filled(at, CornerRadius::same(5), p.hover);
                        let text = match other {
                            Some(Shown::Failed(message)) => format!("{message}: {path}"),
                            _ => path.clone(),
                        };
                        painter.text(at.center(), Align2::CENTER_CENTER, text, FontId::proportional(12.0), p.muted);
                    }
                }
                quiet(pos2(rect.center().x, at.bottom() + 8.0), caption);
            }
            Drawing::Mark(mark) => {
                let text = row.glyphs.iter().find(|g| g.font_height > 4.0);
                let y = text.map_or(rect.center().y, |g| top + g.pos.y + g.font_height / 2.0 - g.font_ascent);
                let at = pos2(origin.x + item.indent - 9.0, y);
                painter.text(at, Align2::RIGHT_CENTER, mark, FontId::proportional(base), p.muted);
            }
            Drawing::Label(label) => {
                let font = FontId::proportional(base * 0.85);
                let galley = painter.layout_no_wrap(label.clone(), font, p.muted);
                let size = galley.size() + vec2(18.0, 8.0);
                let at = Rect::from_min_size(pos2(rect.left(), rect.center().y - size.y / 2.0), size);
                painter.rect_filled(at, CornerRadius::same(5), p.hover);
                painter.galley(at.min + vec2(9.0, 4.0), galley, p.muted);
            }
            Drawing::Title { title, author } => {
                let font = FontId::new(base * 1.9, semibold_family());
                let galley = painter.layout(title.clone(), font, p.text, rect.width());
                let at = pos2(rect.center().x - galley.size().x / 2.0, rect.top() + 6.0);
                let bottom = at.y + galley.size().y;
                painter.galley(at, galley, p.text);
                quiet(pos2(rect.center().x, bottom + 4.0), author);
            }
        }
    }
    tables
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text a reader sees, with drawings in angle brackets.
    fn seen(text: &str, caret: Option<usize>) -> String {
        let pieces = parse(text, caret.map(|c| c..c));
        let joined: String = pieces.iter().map(|p| &text[p.range.clone()]).collect();
        assert_eq!(joined, text, "every character must be kept, in order");
        pieces
            .into_iter()
            .map(|p| match p.kind {
                Kind::Hidden => String::new(),
                Kind::Drawing(Drawing::Mark(mark)) => format!("<{mark}>"),
                Kind::Drawing(Drawing::Label(label)) => format!("<{label}>"),
                Kind::Drawing(Drawing::Formula { source, .. }) => format!("<{source}>"),
                Kind::Drawing(Drawing::Table { caption, .. }) => format!("<table {caption}>"),
                Kind::Drawing(Drawing::Image { path, caption }) => format!("<{path} {caption}>"),
                Kind::Drawing(Drawing::Title { title, author }) => format!("<{title} by {author}>"),
                _ => text[p.range].to_owned(),
            })
            .collect()
    }

    #[test]
    fn hides_markup_away_from_the_cursor() {
        let text = "\\section{One}\\label{s}\nA \\textbf{bold \\emph{word}} and $x^2$, 5\\% \\cite{knuth}.";
        assert_eq!(seen(text, None), "One\nA bold word and <x^2>, 5% knuth.");
        let caret = text.find("word").unwrap();
        assert_eq!(seen(text, Some(caret)), "One\nA \\textbf{bold \\emph{word}} and <x^2>, 5% knuth.");
        let caret = text.find("x^2").unwrap();
        assert_eq!(seen(text, Some(caret)), "One\nA bold word and $x^2$, 5% knuth.");
    }

    #[test]
    fn shows_program_code_as_it_is() {
        let text = "Use \\verb|\\section{x} $|, \\lstinline{a_b}.\n\\begin{lstlisting}\n$x$ % \\item\n\\end{lstlisting}\n";
        let shown = "Use \\section{x} $, a_b.\n\\begin{lstlisting}\n$x$ % \\item\n\\end{lstlisting}\n";
        assert_eq!(seen(text, None), shown);
        assert_eq!(seen(text, text.find("{x}")), shown.replace("\\section{x} $", "\\verb|\\section{x} $|"));
    }

    #[test]
    fn shows_lists_and_documents() {
        let text = "\\documentclass{article}\n\\title{My \\LaTeX{} Title}\\author{A \\and B}\n\\begin{document}\n\\maketitle\n\
            \\begin{enumerate}\n  \\item One\n  \\item Two\n  \\begin{itemize}\n    \\item Deep\n  \\end{itemize}\n\\end{enumerate}\nEnd\n\\end{document}\n";
        assert_eq!(seen(text, None), "<Document settings>\n<My Title by A , B>\n<1.>One\n<2.>Two\n<\u{2022}>Deep\nEnd\n");
        assert!(seen(text, Some(3)).starts_with("\\documentclass{article}"));
        // At the start of an item's text the mark stays.
        let caret = text.find("Two").unwrap();
        assert!(seen(text, Some(caret)).contains("<2.>Two"));
    }

    #[test]
    fn shows_figures_and_tables() {
        let text = "\\begin{figure}[ht]\n\\centering\n\\includegraphics[width=3cm]{a.png}\n\\caption{A \\emph{plot}}\n\\end{figure}\n\
            \\begin{table}\n\\caption{Data}\n\\begin{tabular}{ll}a & b\\end{tabular}\n\\end{table}\n";
        assert_eq!(seen(text, None), "<a.png A plot>\n<table Data>\n");
    }

    #[test]
    fn finds_pictures_like_latex() {
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-find-picture");
        std::fs::create_dir_all(dir.join("images")).unwrap();
        for name in ["plot.png", "images/plot.png", "images/roof.v2.jpg", "images/logo.pdf"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let folders = [dir.clone(), dir.join("images")];
        let found = |name: &str| find(&folders, name).map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/"));
        assert_eq!(found("plot").as_deref(), Some("plot.png"));
        assert_eq!(found("logo").as_deref(), Some("images/logo.pdf"));
        assert_eq!(found("roof.v2").as_deref(), Some("images/roof.v2.jpg"));
        assert_eq!(found("images/plot.png").as_deref(), Some("images/plot.png"));
        assert_eq!(found("nothing"), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn notices_new_and_changed_pictures() {
        let dir = crate::project::unique_dir(&std::env::temp_dir(), "rustytex-new-picture");
        std::fs::create_dir_all(&dir).unwrap();
        let (ctx, mut images) = (egui::Context::default(), Images::default());
        let width = |images: &mut Images| {
            let start = std::time::Instant::now();
            loop {
                images.update(&ctx);
                match images.get(&ctx, std::slice::from_ref(&dir), "plot") {
                    Shown::Waiting if start.elapsed().as_secs() < 30 => std::thread::sleep(std::time::Duration::from_millis(5)),
                    Shown::Ready { size, .. } => return Some(size.x),
                    _ => return None,
                }
            }
        };
        assert_eq!(width(&mut images), None);
        for (wide, changed) in [(4, false), (8, true)] {
            image::RgbaImage::new(wide, 2).save(dir.join("plot.png")).unwrap();
            assert_eq!(images.look_again(), changed);
            assert_eq!(width(&mut images), Some(wide as f32));
            assert!(!images.look_again());
        }
        std::fs::remove_file(dir.join("plot.png")).unwrap();
        assert!(images.look_again());
        assert_eq!(width(&mut images), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hidden_text_takes_no_space() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut width = f32::MAX;
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let setting = Setting { palette: crate::theme::palette(true), font_size: 14.0, width: 600.0, folders: Vec::new(), files: 0 };
            let text = "a\\label{a very long name for a label in this document}";
            let (job, _) = layout(ui.ctx(), text, None, &setting, &mut Formulas::default(), &mut Images::default());
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let letter = ui.painter().layout_no_wrap("a".into(), FontId::proportional(14.0 * 1.1), Color32::WHITE);
            width = galley.size().x - letter.size().x;
        });
        output.textures_delta.clear();
        assert!(width < 1.0, "{width}");
    }

    #[test]
    fn survives_unfinished_and_strange_text() {
        for text in [
            "\\",
            "\\textbf{",
            "\\section{a\n\nb",
            "$x",
            "\\begin{",
            "\\begin{itemize}",
            "\\item",
            "\\end{itemize}\\end{itemize}",
            "\\item[",
            "{}}{",
            "é\\é~é%é",
            "\\begin{figure}\\includegraphics{",
            "\\href{a}{b",
            "\\textbf{$a}$",
            "\\begin{tabular}{l}",
            "  \n\t\\item[é] x",
            "\\title{\\title",
            "\\maketitle",
            "\\begin{frame}{",
            "\\begin{document}\\begin{document}",
        ] {
            seen(text, None);
            for caret in (0..=text.len()).filter(|c| text.is_char_boundary(*c)) {
                seen(text, Some(caret));
            }
        }
        // Cut a real document at every position.
        let text = include_str!("../assets/templates/lab-report/main.tex");
        for end in (0..text.len()).filter(|c| text.is_char_boundary(*c)) {
            seen(&text[..end], Some(end));
        }
    }
}
