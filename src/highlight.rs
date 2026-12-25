// Lightweight LaTeX syntax coloring for the editor.

use std::ops::Range;

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{Color32, FontId};

use crate::math::ENVIRONMENTS;
use crate::theme::Palette;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Text,
    /// Settings in square brackets, such as `[width=3cm]`.
    Setting,
    Command,
    Argument,
    Math,
    Comment,
    Brace,
}

/// Commands whose argument is a name or file rather than text.
const NAMED: [&str; 22] = [
    "begin",
    "end",
    "ref",
    "eqref",
    "pageref",
    "autoref",
    "cref",
    "cite",
    "citep",
    "citet",
    "label",
    "usepackage",
    "documentclass",
    "input",
    "include",
    "includegraphics",
    "bibliography",
    "bibliographystyle",
    "addbibresource",
    "url",
    "parencite",
    "textcite",
];

/// The name in the braces at the start of the text. Names are short.
fn argument(text: &str) -> &str {
    let end = text.bytes().take(40).position(|b| b == b'}');
    end.and_then(|end| text[..end].strip_prefix('{')).unwrap_or("")
}

/// Splits the text into colored runs. The lengths always add up to the length of the text.
fn runs(text: &str) -> Vec<(usize, Kind)> {
    let bytes = text.as_bytes();
    let mut out: Vec<(usize, Kind)> = Vec::new();
    let mut push = |len: usize, kind: Kind| match out.last_mut() {
        Some(last) if last.1 == kind => last.0 += len,
        _ => out.push((len, kind)),
    };
    let mut i = 0;
    let mut math = false;
    // Some(true): inside the braces of a NAMED command. Some(false): such braces may follow.
    let mut named: Option<bool> = None;
    let mut setting = false;
    while i < bytes.len() {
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
                    named = NAMED.contains(&&text[i..i + letters]).then_some(false);
                    let name = &text[i..i + letters];
                    i += letters;
                    let environment = argument(&text[i..]);
                    if ENVIRONMENTS.contains(&environment.trim_end_matches('*')) {
                        math = match name {
                            "begin" => true,
                            "end" => false,
                            _ => math,
                        };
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
                let more = matches!(bytes.get(i + 1), Some(b'{' | b'['));
                setting = bytes[i] == b'[' && named == Some(false);
                named = match (bytes[i], named) {
                    (b'{', Some(_)) => Some(true),
                    (b'}' | b']', Some(_)) if more => Some(false),
                    (b'}' | b']', _) => None,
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
                        named = None;
                        setting = false;
                    }
                }
                match (named, math) {
                    (Some(true), _) => Kind::Argument,
                    _ if setting => Kind::Setting,
                    (_, true) => Kind::Math,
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
