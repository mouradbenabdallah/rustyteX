// Lightweight LaTeX syntax coloring for the editor.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{Color32, FontId};

use crate::latex::{literal, Literal};
use crate::math::ENVIRONMENTS;
use crate::theme::Palette;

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

/// Byte ranges of normal text, without commands, math and comments.
pub fn prose(text: &str) -> Vec<Range<usize>> {
    let mut start = 0;
    let mut out = Vec::new();
    for (len, kind) in runs(text) {
        if kind == Kind::Text {
            out.push(start..start + len);
        }
        start += len;
    }
    out
}

/// The colored text of the last frame, which is usually still right.
#[derive(Default)]
pub struct Cache {
    key: Option<(bool, FontId, [Color32; 6], f32)>,
    job: LayoutJob,
}

impl Cache {
    pub fn layout(&mut self, text: &str, latex: bool, font: FontId, p: &Palette, wrap_width: f32) -> LayoutJob {
        let key = Some((latex, font.clone(), [p.text, p.command, p.argument, p.math, p.comment, p.muted], wrap_width));
        if self.key != key || self.job.text != text {
            self.job = layout(text, latex, font, p, wrap_width);
            self.key = key;
        }
        self.job.clone()
    }
}

pub fn layout(text: &str, latex: bool, font: FontId, p: &Palette, wrap_width: f32) -> LayoutJob {
    let line_height = Some((font.size * 1.55).round());
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    let runs = if latex && !text.is_empty() { runs(text) } else { vec![(text.len(), Kind::Text)] };
    let mut start = 0;
    for (len, kind) in runs {
        let color = match kind {
            Kind::Text | Kind::Setting => p.text,
            Kind::Command => p.command,
            Kind::Argument => p.argument,
            Kind::Math => p.math,
            Kind::Comment => p.comment,
            Kind::Brace => p.muted,
        };
        let format = TextFormat { font_id: font.clone(), color, line_height, ..Default::default() };
        job.append(&text[start..start + len], 0.0, format);
        start += len;
    }
    job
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
}
