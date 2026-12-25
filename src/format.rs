// Changes to LaTeX source made by the toolbar: styles, headings, lists and inserted blocks.

use std::ops::Range;

/// Replaces a part of the text, then selects a part of the new text.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub range: Range<usize>,
    pub insert: String,
    /// Relative to the start of `insert`.
    pub select: Range<usize>,
}

impl Edit {
    /// Builds an edit from text where `\u{1}` marks the ends of the selection.
    fn marked(range: Range<usize>, text: &str) -> Self {
        let start = text.find('\u{1}').unwrap_or(text.len());
        let insert = text.replace('\u{1}', "");
        let end = text.rfind('\u{1}').map_or(start, |i| i.saturating_sub(1).max(start));
        Self { range, insert, select: start..end }
    }

    #[cfg(test)]
    fn apply(&self, text: &str) -> String {
        let mut out = text.to_owned();
        out.replace_range(self.range.clone(), &self.insert);
        out
    }
}

pub const HEADINGS: [(&str, &str); 6] = [
    (later!("Normal text"), ""),
    (later!("Chapter"), "chapter"),
    (later!("Section"), "section"),
    (later!("Subsection"), "subsection"),
    (later!("Subsubsection"), "subsubsection"),
    (later!("Paragraph"), "paragraph"),
];

fn line_at(text: &str, position: usize) -> Range<usize> {
    let start = text[..position].rfind('\n').map_or(0, |i| i + 1);
    let end = text[position..].find('\n').map_or(text.len(), |i| position + i);
    start..end
}

/// The selection, moved into the document if it is before or after it.
pub fn in_body(text: &str, selection: Range<usize>) -> Range<usize> {
    const BEGIN: &str = "\\begin{document}";
    let start = text.find(BEGIN).map_or(0, |i| i + BEGIN.len());
    let end = text.rfind("\\end{document}").unwrap_or(text.len()).max(start);
    if selection.start < start {
        start..start
    } else if selection.end > end {
        end..end
    } else {
        selection
    }
}

/// Wraps the selection in a command, or removes the command if it is already there.
pub fn wrap(text: &str, selection: Range<usize>, command: &str) -> Edit {
    let open = format!("\\{command}{{");
    let inner = &text[selection.clone()];
    if text[..selection.start].ends_with(&open) && text[selection.end..].starts_with('}') {
        let range = selection.start - open.len()..selection.end + 1;
        return Edit { range, insert: inner.to_owned(), select: 0..inner.len() };
    }
    if let Some(inside) = inner.strip_prefix(&open).and_then(|t| t.strip_suffix('}')) {
        if balanced(inside) {
            return Edit { range: selection, insert: inside.to_owned(), select: 0..inside.len() };
        }
    }
    Edit::marked(selection.clone(), &format!("{open}\u{1}{inner}\u{1}}}"))
}

fn balanced(text: &str) -> bool {
    let mut open = 0;
    for c in text.chars() {
        open += i32::from(c == '{') - i32::from(c == '}');
        if open < 0 {
            return false;
        }
    }
    open == 0
}

/// Splits a line such as `\section*{Title}\label{x}` into command, title and rest.
fn heading(line: &str) -> Option<(&'static str, &str, &str)> {
    let after = line.trim_start().strip_prefix('\\')?;
    let (_, command) =
        HEADINGS[1..].iter().find(|(_, command)| after.strip_prefix(command).is_some_and(|rest| rest.starts_with(['{', '*', '['])))?;
    let rest = &after[after.find('{')? + 1..];
    let mut open = 1;
    let end = rest.char_indices().find(|(_, c)| {
        open += i32::from(*c == '{') - i32::from(*c == '}');
        open == 0
    })?;
    Some((command, &rest[..end.0], &rest[end.0 + 1..]))
}

/// The heading command of the line at a position, or an empty string.
pub fn heading_at(text: &str, position: usize) -> &'static str {
    heading(&text[line_at(text, position)]).map_or("", |(command, ..)| command)
}

pub fn set_heading(text: &str, selection: Range<usize>, command: &str) -> Edit {
    let line = line_at(text, selection.start);
    let (title, rest) = match heading(&text[line.clone()]) {
        Some((_, title, rest)) => (title, rest),
        None => (text[line.clone()].trim(), ""),
    };
    if command.is_empty() {
        // The label of a heading has no use in normal text.
        let rest = if rest.trim_start().starts_with("\\label") { "" } else { rest };
        return Edit::marked(line, &format!("{title}{rest}\u{1}"));
    }
    Edit::marked(line, &format!("\\{command}{{{title}\u{1}}}{rest}"))
}

/// Puts a block on its own lines.
fn block(text: &str, selection: Range<usize>, content: &str) -> Edit {
    let before = &text[..selection.start];
    let after = &text[selection.end..];
    let line_start = before.rsplit('\n').next().is_none_or(|l| l.trim().is_empty());
    let line_end = after.split('\n').next().is_none_or(|l| l.trim().is_empty());
    let open = if line_start { "" } else { "\n" };
    let close = if line_end { "" } else { "\n" };
    Edit::marked(selection, &format!("{open}{content}{close}"))
}

pub fn list(text: &str, selection: Range<usize>, environment: &str) -> Edit {
    // Whole lines become items.
    let selection = if selection.is_empty() { selection } else { line_at(text, selection.start).start..line_at(text, selection.end).end };
    let lines: Vec<&str> = text[selection.clone()].lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let mut items: String = lines.iter().map(|l| format!("  \\item {l}\n")).collect();
    if lines.is_empty() {
        items = "  \\item \n".into();
    }
    items.insert(items.len() - 1, '\u{1}');
    block(text, selection, &format!("\\begin{{{environment}}}\n{items}\\end{{{environment}}}"))
}

/// Continues a list when Enter is pressed in an item. An empty item ends the list instead.
pub fn next_item(text: &str, at: usize) -> Option<Edit> {
    let line = line_at(text, at);
    let content = &text[line.clone()];
    let indent = &content[..content.len() - content.trim_start().len()];
    let rest = content.trim_start().strip_prefix("\\item")?;
    if rest.starts_with(|c: char| c.is_ascii_alphabetic()) || at < line.start + indent.len() + 5 || !balanced(&text[line.start..at]) {
        return None;
    }
    if !rest.trim().is_empty() {
        return Some(Edit::marked(at..at, &format!("\n{indent}\\item \u{1}")));
    }
    // Go on after the end of the list.
    let after = &text[line.end..];
    let end = after.trim_start().strip_prefix("\\end{")?;
    let close = text.len() - end.len() + end.find('}')? + 1;
    let environment = text[line.end..close].trim();
    Some(Edit::marked(
        line.start..close,
        &format!(
            "{environment_indent}{environment}\n\u{1}",
            environment_indent = indent.char_indices().rev().nth(1).map_or("", |(i, _)| &indent[..i])
        ),
    ))
}

/// Inserts text such as `\cite{}` with the cursor at the mark `\u{1}`.
pub fn insert(selection: Range<usize>, content: &str) -> Edit {
    Edit::marked(selection, content)
}

pub fn formula(text: &str, selection: Range<usize>, display: bool) -> Edit {
    let inner = &text[selection.clone()];
    if display {
        block(text, selection.clone(), &format!("\\[\n  {inner}\u{1}\n\\]"))
    } else {
        Edit::marked(selection.clone(), &format!("${inner}\u{1}$"))
    }
}

pub fn link(text: &str, selection: Range<usize>) -> Edit {
    let inner = &text[selection.clone()];
    if inner.starts_with("http") {
        return Edit::marked(selection.clone(), &format!("\\href{{{inner}}}{{\u{1}link text\u{1}}}"));
    }
    let shown = if inner.is_empty() { t!("link text") } else { inner };
    Edit::marked(selection.clone(), &format!("\\href{{\u{1}https://\u{1}}}{{{shown}}}"))
}

pub fn figure(text: &str, selection: Range<usize>, path: &str) -> Edit {
    let name = path.rsplit('/').next().unwrap_or(path);
    let label = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let content = format!(
        "\\begin{{figure}}[htbp]\n  \\centering\n  \\includegraphics[width=0.8\\linewidth]{{{path}}}\n  \
         \\caption{{\u{1}Caption\u{1}}}\n  \\label{{fig:{label}}}\n\\end{{figure}}"
    );
    block(text, selection, &content)
}

pub fn table(text: &str, selection: Range<usize>, latex: &str) -> Edit {
    block(text, selection.end..selection.end, &format!("{latex}\u{1}"))
}

/// A symbol, in a formula of its own when the cursor is not in one.
pub fn symbol(selection: Range<usize>, command: &str, in_formula: bool) -> Edit {
    // Without the space, a letter typed next would become part of the command.
    let gap = if command.ends_with(|c: char| c.is_ascii_alphabetic()) { " " } else { "" };
    if in_formula {
        Edit::marked(selection, &format!("{command}{gap}\u{1}"))
    } else {
        Edit::marked(selection, &format!("${command}\u{1}$"))
    }
}

/// Where and what to insert so that a document loads a package. None if it already does.
pub fn need_package(document: &str, package: &str) -> Option<Edit> {
    let head = document.split("\\begin{document}").next().unwrap_or("");
    let mut at = None;
    let mut start = 0;
    for line in head.split_inclusive('\n') {
        let code = line.trim_start();
        let loads = code.starts_with("\\usepackage") || code.starts_with("\\RequirePackage");
        if loads {
            let names = code.rsplit_once('}').and_then(|(before, _)| before.rsplit_once('{')).map_or("", |(_, n)| n);
            if names.split(',').any(|n| n.trim() == package) {
                return None;
            }
        }
        start += line.len();
        // A command that continues on the next line must not be split.
        if (loads || code.starts_with("\\documentclass")) && balanced(code) && code.contains('}') {
            at = Some(start);
        }
    }
    let at = at?;
    let gap = if head[..at].ends_with('\n') { "" } else { "\n" };
    Some(Edit { range: at..at, insert: format!("{gap}\\usepackage{{{package}}}\n"), select: 0..0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_toggle() {
        let edit = wrap("a word b", 2..6, "textbf");
        let text = edit.apply("a word b");
        assert_eq!(text, "a \\textbf{word} b");
        let selected = edit.range.start + edit.select.start..edit.range.start + edit.select.end;
        assert_eq!(&text[selected.clone()], "word");
        assert_eq!(wrap(&text, selected, "textbf").apply(&text), "a word b");
        assert_eq!(wrap(&text, 2..15, "textbf").apply(&text), "a word b");
        assert_eq!(wrap("", 0..0, "emph"), Edit { range: 0..0, insert: "\\emph{}".into(), select: 6..6 });
    }

    #[test]
    fn headings_change_level_and_keep_labels() {
        let text = "x\n\\section*{A \\emph{b}}\\label{s}\ny";
        assert_eq!(heading_at(text, 5), "section");
        assert_eq!(heading_at(text, 0), "");
        assert_eq!(set_heading(text, 5..5, "subsection").apply(text), "x\n\\subsection{A \\emph{b}}\\label{s}\ny");
        assert_eq!(set_heading(text, 5..5, "").apply(text), "x\nA \\emph{b}\ny");
        assert_eq!(set_heading(text, 0..0, "chapter").apply(text), "\\chapter{x}\n\\section*{A \\emph{b}}\\label{s}\ny");
    }

    #[test]
    fn lines_become_list_items() {
        let text = "one\ntwo\n";
        assert_eq!(list(text, 1..5, "itemize").apply(text), "\\begin{itemize}\n  \\item one\n  \\item two\n\\end{itemize}\n");
        let edit = list("ab", 1..1, "enumerate");
        assert_eq!(edit.apply("ab"), "a\n\\begin{enumerate}\n  \\item \n\\end{enumerate}\nb");
        assert!(edit.insert[..edit.select.start].ends_with("\\item "));
    }

    #[test]
    fn enter_continues_and_ends_lists() {
        let text = "\\begin{itemize}\n  \\item one\n\\end{itemize}\n";
        let at = text.find("one").unwrap() + 3;
        let edit = next_item(text, at).unwrap();
        let text = edit.apply(text);
        assert_eq!(text, "\\begin{itemize}\n  \\item one\n  \\item \n\\end{itemize}\n");
        let edit = next_item(&text, at + 9).unwrap();
        assert_eq!(edit.apply(&text), "\\begin{itemize}\n  \\item one\n\\end{itemize}\n\n");
        // Spaces copied from web pages take two bytes.
        let copied = "\u{a0} \\item \n\\end{itemize}";
        assert!(next_item(copied, 9).is_some());
        assert!(next_item("plain", 2).is_none() && next_item("\\itemsep x", 9).is_none());
        assert!(next_item("\\item \\ref{a}", 12).is_none(), "not inside braces");
    }

    #[test]
    fn inserts_stay_inside_the_document() {
        let text = "\\documentclass{article}\n\\begin{document}\nHi\n\\end{document}\n";
        let start = text.find("\nHi").unwrap();
        assert_eq!(in_body(text, 0..0), start..start);
        assert_eq!(in_body(text, text.len()..text.len()).start, text.find("\\end").unwrap());
        assert_eq!(in_body(text, start + 1..start + 3), start + 1..start + 3);
        assert_eq!(in_body("chapter file", 3..3), 3..3);
    }

    #[test]
    fn packages_are_added_once() {
        let text = "\\documentclass[12pt]{article}\n\\usepackage[a4paper]{geometry}\n\\usepackage{amsmath, graphicx}\n\\title{x}\n\\begin{document}\n";
        assert!(need_package(text, "graphicx").is_none());
        let with = need_package(text, "booktabs").unwrap().apply(text);
        assert!(with.contains("graphicx}\n\\usepackage{booktabs}\n\\title"), "{with}");
        assert!(need_package("no document here", "x").is_none());
        let split = "\\documentclass{a}\n\\usepackage[\n  x=1\n]{geometry}\n";
        let with = need_package(split, "b").unwrap().apply(split);
        assert!(with.starts_with("\\documentclass{a}\n\\usepackage{b}\n\\usepackage[\n"), "{with}");
    }

    #[test]
    fn symbols_and_figures() {
        assert_eq!(symbol(0..0, "\\alpha", true).insert, "\\alpha ");
        assert_eq!(symbol(0..0, "\\alpha", false).insert, "$\\alpha$");
        let edit = figure("", 0..0, "images/plot.png");
        assert_eq!(&edit.insert[edit.select], "Caption");
        assert!(edit.insert.contains("{images/plot.png}") && edit.insert.contains("\\label{fig:plot}"));
    }
}
