// Lightweight LaTeX syntax coloring for the editor.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{Color32, FontId};

use crate::latex::{literal, Literal};
use crate::math::ENVIRONMENTS;
use crate::theme::Palette;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Syntax {
    #[default]
    Plain,
    Latex,
    Typst,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Text,
    /// Settings in square brackets, such as `[width=3cm]`, and program code.
    Setting,
    Command,
    Argument,
    Math,
    Comment,
    Brace,
}

/// Commands whose arguments are names, files or settings rather than text.
const NAMED: &str = "begin end ref eqref pageref autoref cref Cref nameref vref label cite citep citet Citet citeauthor \
    citeyear autocite footcite fullcite supercite parencite textcite nocite bibitem gls Gls glspl url usepackage \
    RequirePackage documentclass input include subfile includegraphics includepdf graphicspath lstinputlisting inputminted \
    bibliography bibliographystyle addbibresource hypersetup geometry lstset lstdefinestyle lstdefinelanguage sisetup \
    captionsetup setlist tikzset usetikzlibrary pgfplotsset tcbset tcbuselibrary definecolor colorlet color pagecolor \
    setlength addtolength setcounter addtocounter newcounter numberwithin hspace vspace pagestyle thispagestyle \
    pagenumbering selectlanguage setmainlanguage setdefaultlanguage setotherlanguage setmainfont setsansfont setmonofont \
    usetheme usecolortheme usefonttheme useinnertheme useoutertheme setbeamertemplate setbeamercolor setbeamerfont \
    theoremstyle DeclareMathOperator cmidrule";

/// Commands where that is only true for the first argument, as in `\textcolor{red}{text}`.
const NAMED_ONCE: &str = "href hyperref textcolor colorbox newtheorem foreignlanguage newacronym resizebox adjustbox";

/// Drawings, in which most words are commands.
const DRAWINGS: [&str; 4] = ["tikzpicture", "circuitikz", "pgfpicture", "axis"];

/// Whether the arguments of the last command are names.
#[derive(Clone, Copy, PartialEq)]
enum Named {
    No,
    /// An argument may follow, and more behind it.
    Next(bool),
    /// Inside that many braces of an argument.
    Inside(usize, bool),
}

/// The name in the braces at the start of the text. Names are short.
fn argument(text: &str) -> &str {
    let end = text.bytes().take(40).position(|b| b == b'}');
    end.and_then(|end| text[..end].strip_prefix('{')).unwrap_or("")
}

/// Splits the text into colored runs. The lengths always add up to the length of the text.
fn runs(text: &str) -> Vec<(usize, Kind)> {
    static NAMES: LazyLock<HashMap<&str, bool>> = LazyLock::new(|| {
        let once = NAMED_ONCE.split_whitespace().map(|name| (name, false));
        NAMED.split_whitespace().map(|name| (name, true)).chain(once).collect()
    });
    let names = &*NAMES;
    let bytes = text.as_bytes();
    let mut out: Vec<(usize, Kind)> = Vec::new();
    let mut push = |len: usize, kind: Kind| match out.last_mut() {
        _ if len == 0 => {}
        Some(last) if last.1 == kind => last.0 += len,
        _ => out.push((len, kind)),
    };
    let mut i = 0;
    let mut math = false;
    let mut named = Named::No;
    let mut setting = false;
    let mut drawing = false;
    // A block of program code that starts after `\begin{…}`.
    let mut code: Option<Range<usize>> = None;
    while i < bytes.len() {
        if let Some(block) = code.take_if(|block| block.start <= i) {
            push(block.end.saturating_sub(i), Kind::Setting);
            i = block.end.max(i);
            (named, setting, math) = (Named::No, false, false);
            continue;
        }
        let start = i;
        let kind = match bytes[i] {
            b'%' => {
                i += text[i..].find('\n').unwrap_or(text.len() - i);
                Kind::Comment
            }
            b'\\' => {
                i += 1;
                let letters = bytes[i..].iter().take_while(|b| b.is_ascii_alphabetic() || **b == b'@').count();
                if letters > 0 {
                    let name = &text[i..i + letters];
                    match literal(text, start) {
                        Some(literal) if name == "begin" => code = Some(literal.code),
                        Some(Literal { code, end }) => {
                            push(code.start - start, Kind::Command);
                            push(code.len(), Kind::Setting);
                            push(end - code.end, Kind::Command);
                            i = end;
                            continue;
                        }
                        None => {}
                    }
                    // Commands inside an argument belong to it.
                    if !matches!(named, Named::Inside(..)) {
                        named = names.get(name).map_or(Named::No, |more| Named::Next(*more));
                    }
                    i += letters;
                    let environment = argument(&text[i..]).trim_end_matches('*');
                    if name == "begin" || name == "end" {
                        if ENVIRONMENTS.contains(&environment) {
                            math = name == "begin";
                        } else if DRAWINGS.contains(&environment) {
                            drawing = name == "begin";
                        }
                    }
                } else if let Some(c) = text[i..].chars().next() {
                    match c {
                        '[' | '(' => math = true,
                        ']' | ')' => math = false,
                        _ => {}
                    }
                    i += c.len_utf8();
                }
                Kind::Command
            }
            b'$' => {
                i += if bytes.get(i + 1) == Some(&b'$') { 2 } else { 1 };
                math = !math;
                Kind::Math
            }
            b'{' | b'}' | b'[' | b']' => {
                // More arguments may follow directly, as in \begin{tabular}[t]{rcc}.
                let next = matches!(bytes.get(i + 1), Some(b'{' | b'['));
                setting = bytes[i] == b'[' && matches!(named, Named::Next(_));
                named = match (bytes[i], named) {
                    (b'{', Named::Next(more)) => Named::Inside(1, more),
                    (b'{', Named::Inside(depth, more)) => Named::Inside(depth + 1, more),
                    (b'}', Named::Inside(depth, more)) if depth > 1 => Named::Inside(depth - 1, more),
                    (b'}', Named::Inside(_, true)) if next => Named::Next(true),
                    (b'}', _) => Named::No,
                    (b']', Named::Next(_)) if !next => Named::No,
                    (_, state) => state,
                };
                i += 1;
                Kind::Brace
            }
            _ => {
                i += bytes[i..].iter().take_while(|b| !b"%\\${}[]\n".contains(b)).count();
                if i == start {
                    i += 1; // a line break
                            // A blank line ends math, so one missing $ does not color the whole file.
                    if bytes.get(i) == Some(&b'\n') {
                        math = false;
                        named = Named::No;
                        setting = false;
                    }
                }
                match named {
                    Named::Inside(..) => Kind::Argument,
                    _ if setting => Kind::Setting,
                    _ if math => Kind::Math,
                    _ if drawing => Kind::Setting,
                    _ => Kind::Text,
                }
            }
        };
        push(i - start, kind);
    }
    out
}

/// Lightweight Typst syntax coloring; lengths always sum to `text.len()`.
fn runs_typst(text: &str) -> Vec<(usize, Kind)> {
    let b = text.as_bytes();
    let mut out: Vec<(usize, Kind)> = Vec::new();
    let mut i = 0;
    let push = |out: &mut Vec<(usize, Kind)>, len: usize, kind: Kind| {
        if len == 0 {
            return;
        }
        if let Some((last_len, _)) = out.last_mut().filter(|(_, k)| *k == kind) {
            *last_len += len;
        } else {
            out.push((len, kind));
        }
    };
    while i < b.len() {
        // Line comment: // ...
        if b[i..].starts_with(b"//") {
            let end = b[i..].iter().position(|&c| c == b'\n').map_or(b.len(), |n| i + n);
            push(&mut out, end - i, Kind::Comment);
            i = end;
            continue;
        }
        // Block comment: /* ... */
        if b[i..].starts_with(b"/*") {
            let mut end = i + 2;
            while end + 1 < b.len() && &b[end..end + 2] != b"*/" {
                end += 1;
            }
            end = (end + 2).min(b.len());
            push(&mut out, end - i, Kind::Comment);
            i = end;
            continue;
        }
        // Headings at start of line: = Heading
        let at_line_start = i == 0 || b[i - 1] == b'\n';
        if at_line_start && b[i] == b'=' {
            let eqs = b[i..].iter().take_while(|&&c| c == b'=').count();
            if b.get(i + eqs) == Some(&b' ') {
                let end = b[i..].iter().position(|&c| c == b'\n').map_or(b.len(), |n| i + n);
                push(&mut out, eqs, Kind::Command);
                push(&mut out, end - (i + eqs), Kind::Argument);
                i = end;
                continue;
            }
        }
        // Escaped character: \x
        if b[i] == b'\\' && i + 1 < b.len() {
            let ch_len = text[i + 1..].chars().next().map_or(1, char::len_utf8);
            push(&mut out, 1 + ch_len, Kind::Command);
            i += 1 + ch_len;
            continue;
        }
        // Math: $...$
        if b[i] == b'$' {
            let mut end = i + 1;
            while end < b.len() {
                if b[end] == b'\\' && end + 1 < b.len() {
                    end += 2;
                } else if b[end] == b'$' {
                    end += 1;
                    break;
                } else {
                    end += 1;
                }
            }
            push(&mut out, end - i, Kind::Math);
            i = end;
            continue;
        }
        // Raw code: `...`
        if b[i] == b'`' {
            let mut end = i + 1;
            while end < b.len() && b[end] != b'`' {
                end += 1;
            }
            end = (end + 1).min(b.len());
            push(&mut out, end - i, Kind::Setting);
            i = end;
            continue;
        }
        // Code expression / keyword: #ident
        if b[i] == b'#' {
            let end = i + 1 + b[i + 1..].iter().take_while(|&&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-').count();
            push(&mut out, end - i, Kind::Command);
            i = end;
            continue;
        }
        if matches!(b[i], b'{' | b'}' | b'[' | b']' | b'(' | b')') {
            push(&mut out, 1, Kind::Brace);
            i += 1;
            continue;
        }
        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        push(&mut out, ch_len, Kind::Text);
        i += ch_len;
    }
    out
}

/// Byte ranges of normal text, without commands, math and comments.
#[cfg(test)]
pub fn prose(text: &str) -> Vec<Range<usize>> {
    Cache::default().prose(text, true, &(0..text.len()))
}

/// How many lines above and below the visible ones are colored too.
const AROUND: usize = 250;

/// The colored text of the last frame, which is usually still right.
///
/// Colors do not move any letters. So in long files only the lines around the visible ones have
/// them, because every color is one more piece to go through for each key.
#[derive(Default)]
pub struct Cache {
    text: String,
    syntax: Syntax,
    runs: Vec<(usize, Kind)>,
    key: Option<(FontId, [Color32; 6], f32)>,
    /// The visible lines of the last frame, and those with colors.
    visible: Range<usize>,
    colored: Range<usize>,
    job: LayoutJob,
}

impl Cache {
    #[cfg(test)]
    pub fn layout(&mut self, text: &str, latex: bool, font: FontId, p: &Palette, wrap_width: f32) -> LayoutJob {
        self.layout_syntax(text, if latex { Syntax::Latex } else { Syntax::Plain }, font, p, wrap_width)
    }

    pub fn layout_syntax(&mut self, text: &str, syntax: Syntax, font: FontId, p: &Palette, wrap_width: f32) -> LayoutJob {
        let key = Some((font.clone(), [p.text, p.command, p.argument, p.math, p.comment, p.muted], wrap_width));
        if self.read(text, syntax) {
            self.key = None;
        }
        // Colored again before the end of the colored lines comes into view.
        let near = self.visible.start.saturating_sub(AROUND / 4)..self.visible.end + AROUND / 4;
        let enough = self.colored.start <= near.start && self.colored.end >= near.end;
        if !enough {
            self.colored = self.visible.start.saturating_sub(AROUND)..self.visible.end + AROUND;
        }
        if !enough || self.key != key {
            self.job = layout(text, &self.runs, lines(text, &self.colored), font, p, wrap_width);
            self.key = key;
        }
        self.job.clone()
    }

    /// Remembers which lines are visible, counted from 0. Returns whether all of them have colors.
    pub fn show(&mut self, visible: Range<usize>) -> bool {
        self.visible = visible;
        self.colored.start <= self.visible.start && self.visible.end <= self.colored.end
    }

    /// Normal text in a part of the text, without commands, math and comments.
    #[cfg(test)]
    pub fn prose(&mut self, text: &str, latex: bool, part: &Range<usize>) -> Vec<Range<usize>> {
        self.prose_syntax(text, if latex { Syntax::Latex } else { Syntax::Plain }, part)
    }

    pub fn prose_syntax(&mut self, text: &str, syntax: Syntax, part: &Range<usize>) -> Vec<Range<usize>> {
        self.read(text, syntax);
        let mut start = 0;
        let mut out = Vec::new();
        for (len, kind) in &self.runs {
            let range = part.start.max(start)..part.end.min(start + len);
            if *kind == Kind::Text && !range.is_empty() {
                out.push(range);
            }
            start += len;
        }
        out
    }

    /// Reads the text again if it changed.
    fn read(&mut self, text: &str, syntax: Syntax) -> bool {
        let changed = self.text != text || self.syntax != syntax || self.runs.is_empty();
        if changed {
            self.runs = match syntax {
                Syntax::Latex => runs(text),
                Syntax::Typst => runs_typst(text),
                Syntax::Plain => vec![(text.len(), Kind::Text)],
            };
            self.text.clear();
            self.text.push_str(text);
            self.syntax = syntax;
        }
        changed
    }
}

/// The byte range of some lines, counted from 0.
pub fn lines(text: &str, lines: &Range<usize>) -> Range<usize> {
    let mut starts = std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1));
    let start = starts.by_ref().nth(lines.start).unwrap_or(text.len());
    let end = if lines.is_empty() { Some(start) } else { starts.nth(lines.len() - 1) };
    start..end.unwrap_or(text.len())
}

/// The text with colors in a part of it.
fn layout(text: &str, runs: &[(usize, Kind)], colored: Range<usize>, font: FontId, p: &Palette, wrap_width: f32) -> LayoutJob {
    let line_height = Some((font.size * 1.55).round());
    let mut job = LayoutJob { text: String::with_capacity(text.len()), ..Default::default() };
    job.wrap.max_width = wrap_width;
    let mut add = |range: Range<usize>, color: Color32| {
        if !range.is_empty() {
            let format = TextFormat { font_id: font.clone(), color, line_height, ..Default::default() };
            job.append(&text[range], 0.0, format);
        }
    };
    add(0..colored.start, p.text);
    let mut start = 0;
    for (len, kind) in runs {
        let end = start + len;
        let color = match kind {
            Kind::Text | Kind::Setting => p.text,
            Kind::Command => p.command,
            Kind::Argument => p.argument,
            Kind::Math => p.math,
            Kind::Comment => p.comment,
            Kind::Brace => p.muted,
        };
        add(start.max(colored.start)..end.min(colored.end), color);
        start = end;
    }
    add(colored.end..text.len(), p.text);
    job
}

/// Tests that the visible lines look the same as with colors everywhere.
#[cfg(test)]
pub fn check(text: &str, visible: Range<usize>) {
    let p = crate::theme::palette(false);
    let color = |job: &LayoutJob, at: usize| job.sections.iter().find(|s| at < s.byte_range.end.0).map(|s| s.format.color);
    let everything = layout(text, &runs(text), 0..text.len(), FontId::monospace(14.0), p, 700.0);
    let mut cache = Cache::default();
    cache.show(visible.clone());
    let job = cache.layout(text, true, FontId::monospace(14.0), p, 700.0);
    assert!(cache.show(visible.clone()));
    assert_eq!(job.text, text);
    assert_eq!(job.sections.last().map_or(0, |s| s.byte_range.end.0), text.len());
    assert!(job.sections.windows(2).all(|s| s[0].byte_range.end == s[1].byte_range.start));
    for at in lines(text, &visible).step_by(7) {
        assert_eq!(color(&job, at), color(&everything, at), "at {at} of {text:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colored(text: &str) -> Vec<(&str, Kind)> {
        let mut start = 0;
        runs(text)
            .into_iter()
            .map(|(len, kind)| {
                start += len;
                (&text[start - len..start], kind)
            })
            .collect()
    }

    #[test]
    fn colors_latex() {
        assert_eq!(
            colored("\\cite{key} is 5\\% % note\n$x$"),
            [
                ("\\cite", Kind::Command),
                ("{", Kind::Brace),
                ("key", Kind::Argument),
                ("}", Kind::Brace),
                (" is 5", Kind::Text),
                ("\\%", Kind::Command),
                (" ", Kind::Text),
                ("% note", Kind::Comment),
                ("\n", Kind::Text),
                ("$x$", Kind::Math),
            ]
        );
    }

    #[test]
    fn program_code_is_not_latex() {
        assert_eq!(
            colored("\\verb|\\a $x%|, $x$"),
            [("\\verb|", Kind::Command), ("\\a $x%", Kind::Setting), ("|", Kind::Command), (", ", Kind::Text), ("$x$", Kind::Math)]
        );
        let block = "\\begin{lstlisting}[language=C]\nint x = 5 % 2; // {$\n\\end{lstlisting}";
        let shown = colored(block);
        assert_eq!(shown[4], ("[language=C]\nint x = 5 % 2; // {$\n", Kind::Setting));
        assert_eq!(shown[5], ("\\end", Kind::Command));
        // Being written, or with a mistake.
        for text in ["\\verb", "\\verb|", "\\verb|x\ny", "\\begin{verbatim}", "\\lstinline[a", "\\lstinline{$}", "\\verbatiminput{x}"] {
            assert_eq!(colored(text).iter().map(|r| r.0.len()).sum::<usize>(), text.len(), "{text}");
        }
        assert_eq!(colored("\\verb|x\ny").last(), Some(&("\ny", Kind::Text)));
    }

    #[test]
    fn settings_are_not_text() {
        let words = |text| prose(text).into_iter().map(|r| &text[r]).collect::<String>();
        assert_eq!(words("\\hypersetup{pdftitle={A \\b c}, linkcolor=blue}Yes"), "Yes");
        assert_eq!(words("\\textcolor{red}{Yes}\\href{https://a.b}{and}\\setlength{\\parindent}{2 cm}"), "Yesand");
        assert_eq!(words("\\cite[page 5]{key} a \\begin{tikzpicture}\\draw (0,0) node {x};\\end{tikzpicture}b"), " a b");
        assert_eq!(words("\\caption{\\label{fig:a} Yes}"), " Yes");
    }

    #[test]
    fn unfinished_math_ends_at_a_blank_line() {
        assert_eq!(colored("$x\n\ny").last(), Some(&("\n\ny", Kind::Text)));
    }

    #[test]
    fn covers_any_text_exactly() {
        for text in ["", "\\", "é\\é%é", "{[$$", "\\begin", "\\begin{", "a\r\n\r\nb", "\\[ü\\]\n"] {
            assert_eq!(runs(text).iter().map(|r| r.0).sum::<usize>(), text.len(), "{text:?}");
            assert!(colored(text).iter().all(|r| !r.0.is_empty()));
        }
    }

    #[test]
    fn finds_the_place_of_lines() {
        let text = "é\n\nthree\n";
        let part = |from, to| &text[lines(text, &(from..to))];
        assert_eq!((part(0, 1), part(0, 2), part(1, 2), part(2, 3)), ("é\n", "é\n\n", "\n", "three\n"));
        assert_eq!((part(0, 9), part(3, 9), part(7, 9), part(1, 1)), (text, "", "", ""));
        assert_eq!((lines("", &(0..5)), lines("one", &(0..1)), lines("one", &(1..2))), (0..0, 0..3, 3..3));
    }

    #[test]
    fn long_files_have_colors_where_they_are_visible() {
        let text = "Some \\textbf{text}, $x$ and more. % note\n".repeat(2000);
        for visible in [0..40, 900..940, 1980..2001] {
            check(&text, visible);
        }
        let p = crate::theme::palette(false);
        let mut cache = Cache::default();
        let shown = |cache: &mut Cache, text: &str, visible: Range<usize>| {
            let before = cache.show(visible);
            let count = cache.layout(text, true, FontId::monospace(14.0), p, 700.0).sections.len();
            (before, count < 8000)
        };
        assert_eq!(shown(&mut cache, &text, 0..40), (false, true), "the first time");
        assert_eq!(shown(&mut cache, &text, 100..140), (true, true), "scrolling has no gaps");
        assert_eq!(shown(&mut cache, &text, 240..280), (true, true), "scrolling has no gaps");
        assert_eq!(shown(&mut cache, &text, 1500..1540), (false, true), "a jump needs new colors");
        assert_eq!(shown(&mut cache, &text.replace("Some", "Any"), 1500..1540), (true, true), "after writing");
        // Colors do not change the size of the text.
        let lines = |colored| layout(&text, &runs(&text), colored, FontId::monospace(14.0), p, 200.0);
        let mut heights = Vec::new();
        let _ = eframe::egui::Context::default().run_ui(Default::default(), |ui| {
            heights = [0..0, 0..text.len()].map(|c| ui.fonts_mut(|f| f.layout_job(lines(c))).rect).to_vec();
        });
        assert_eq!(heights[0], heights[1]);
    }
}
