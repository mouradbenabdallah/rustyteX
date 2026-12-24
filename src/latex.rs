// Knowledge about LaTeX sources: the outline, names defined in the project, and completion.

use std::collections::{BTreeMap, HashSet};

use crate::search::fuzzy;

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// A heading: level (0 is a part, 1 a chapter, 2 a section), title and line.
    Heading(u8, String, usize),
    /// Another file included at this place.
    Input(String),
}

/// What one source file defines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileInfo {
    pub entries: Vec<Entry>,
    labels: Vec<String>,
    /// Citation keys with the title of the work.
    cites: Vec<(String, String)>,
    commands: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    pub level: u8,
    pub title: String,
    pub file: String,
    pub line: usize,
}

const HEADINGS: [(&str, u8); 6] =
    [("part", 0), ("chapter", 1), ("section", 2), ("subsection", 3), ("subsubsection", 4), ("frametitle", 3)];

/// The text without its comment.
fn code(line: &str) -> &str {
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        match c {
            '%' if !escaped => return &line[..i],
            '\\' => escaped = !escaped,
            _ => escaped = false,
        }
    }
    line
}

/// Longest argument that is looked at, so that a missing brace in a very long line costs little.
const LONGEST: usize = 2000;

/// The text between the brace at the start of `text` and the one that closes it.
fn braced(text: &str) -> Option<&str> {
    let mut depth = 0;
    for (i, c) in text.char_indices().take(LONGEST) {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ if depth == 0 => return None,
            _ => {}
        }
        if depth == 0 {
            return Some(&text[1..i]);
        }
    }
    None
}

fn shortened(text: &str) -> &str {
    text.char_indices().nth(200).map_or(text, |(i, _)| &text[..i])
}

/// The first `{…}` argument, after an optional star and `[…]`.
fn argument(text: &str) -> Option<&str> {
    let mut rest = text.strip_prefix('*').unwrap_or(text).trim_start();
    if rest.starts_with('[') {
        rest = rest[rest.bytes().take(LONGEST).position(|b| b == b']')? + 1..].trim_start();
    }
    if rest.starts_with('{') { braced(rest) } else { None }
}

/// A heading as plain text: `\emph{Big} \& small` becomes `Big & small`.
fn plain(title: &str) -> String {
    let mut out = String::new();
    let mut chars = title.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek().is_some_and(|c| c.is_ascii_alphabetic()) => {
                while chars.next_if(|c| c.is_ascii_alphabetic()).is_some() {}
                chars.next_if_eq(&' ');
            }
            '\\' => out.extend(chars.next()),
            '{' | '}' | '$' => {}
            '~' => out.push(' '),
            c => out.push(c),
        }
    }
    out.trim().to_owned()
}

pub fn scan(text: &str, bibliography: bool) -> FileInfo {
    let mut info = FileInfo::default();
    if bibliography {
        for line in text.lines().map(str::trim) {
            if let Some((kind, key)) = line.strip_prefix('@').and_then(|l| l.split_once('{')) {
                let kind = kind.trim().to_ascii_lowercase();
                let (key, rest) = key.split_once(',').unwrap_or((key.trim_end_matches('}'), ""));
                if !["string", "comment", "preamble"].contains(&kind.as_str()) && !key.trim().is_empty() {
                    let title = rest.split_once('=').filter(|(name, _)| name.trim().eq_ignore_ascii_case("title"));
                    let title = title.map(|(_, value)| plain(value.split("\",").next().unwrap_or("").trim().trim_matches(['"', '}'])));
                    info.cites.push((key.trim().to_owned(), title.unwrap_or_default()));
                }
            } else if let (Some((name, value)), Some(cite)) = (line.split_once('='), info.cites.last_mut()) {
                if name.trim().eq_ignore_ascii_case("title") && cite.1.is_empty() {
                    cite.1 = plain(value.trim().trim_end_matches(',').trim_matches('"'));
                }
            }
        }
        return info;
    }
    for (number, line) in text.lines().enumerate() {
        let line = code(line);
        for (at, _) in line.match_indices('\\') {
            let rest = &line[at + 1..];
            let len = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
            let (name, rest) = rest.split_at(len);
            if let Some((_, level)) = HEADINGS.iter().find(|(h, _)| *h == name) {
                // A title may continue on the next line; show what is on this one.
                let title = argument(rest).or_else(|| rest.trim_start_matches('*').strip_prefix('{').map(shortened));
                if let Some(title) = title {
                    info.entries.push(Entry::Heading(*level, plain(title), number + 1));
                }
                continue;
            }
            match name {
                "input" | "include" | "subfile" => {
                    if let Some(file) = argument(rest) {
                        info.entries.push(Entry::Input(file.trim().trim_start_matches("./").to_owned()));
                    }
                }
                "label" => info.labels.extend(argument(rest).map(str::to_owned)),
                "bibitem" => info.cites.extend(argument(rest).map(|key| (key.to_owned(), String::new()))),
                "newcommand" | "renewcommand" | "DeclareMathOperator" | "newcommandx" | "NewDocumentCommand" => {
                    let rest = rest.trim_start_matches('*');
                    let name = argument(rest).unwrap_or(rest).trim_start_matches('\\');
                    let len = name.bytes().take_while(u8::is_ascii_alphabetic).count();
                    if len > 0 {
                        info.commands.push(name[..len].to_owned());
                    }
                }
                _ => {}
            }
        }
    }
    info
}

/// All headings of the document that starts at `root`, following included files.
pub fn outline(files: &BTreeMap<String, FileInfo>, root: &str) -> Vec<Heading> {
    fn walk(files: &BTreeMap<String, FileInfo>, name: &str, seen: &mut HashSet<String>, out: &mut Vec<Heading>) {
        let with_extension = format!("{name}.tex");
        let Some((name, info)) = files.get_key_value(name).or_else(|| files.get_key_value(&with_extension)) else {
            return;
        };
        if !seen.insert(name.clone()) {
            return;
        }
        for entry in &info.entries {
            match entry {
                Entry::Heading(level, title, line) => {
                    out.push(Heading { level: *level, title: title.clone(), file: name.clone(), line: *line });
                }
                Entry::Input(file) => walk(files, file, seen, out),
            }
        }
    }
    let mut out = Vec::new();
    walk(files, root, &mut HashSet::new(), &mut out);
    // Indent from the highest level that is used.
    let top = out.iter().map(|h| h.level).min().unwrap_or(0);
    for heading in &mut out {
        heading.level -= top;
    }
    out
}

/// What the text before the cursor asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wanted {
    Command,
    Begin,
    End,
    Label,
    Cite,
    Source,
    Image,
    Bibliography,
    Package,
    Class,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub label: String,
    pub detail: String,
    /// Text to insert. The cursor goes to the `\u{0}` mark, or to the end.
    pub insert: String,
}

pub const COMMANDS: &str = "\\section{} \\subsection{} \\subsubsection{} \\chapter{} \\part{} \\paragraph{} \\textbf{} \
    \\textit{} \\emph{} \\underline{} \\texttt{} \\textsc{} \\text{} \\begin{} \\end{} \\label{} \\ref{} \\eqref{} \
    \\pageref{} \\autoref{} \\cref{} \\cite{} \\citep{} \\citet{} \\footnote{} \\caption{} \\includegraphics{} \
    \\input{} \\include{} \\usepackage{} \\documentclass{} \\title{} \\author{} \\date{} \\url{} \\href{}{} \\item \
    \\maketitle \\tableofcontents \\listoffigures \\listoftables \\newpage \\clearpage \\centering \\noindent \
    \\bibliography{} \\bibliographystyle{} \\addbibresource{} \\printbibliography \\appendix \\today \\hline \\toprule \
    \\midrule \\bottomrule \\multicolumn{}{}{} \\hspace{} \\vspace{} \\linewidth \\textwidth \\newcommand{}{} \
    \\renewcommand{}{} \\frac{}{} \\sqrt{} \\sum \\prod \\int \\lim \\infty \\partial \\nabla \\cdot \\times \\leq \
    \\geq \\neq \\approx \\equiv \\sim \\in \\notin \\subset \\subseteq \\cup \\cap \\forall \\exists \\to \
    \\rightarrow \\Rightarrow \\leftarrow \\Leftarrow \\Leftrightarrow \\mapsto \\ldots \\cdots \\quad \\qquad \
    \\left( \\right) \\mathbb{} \\mathbf{} \\mathcal{} \\mathrm{} \\operatorname{} \\overline{} \\hat{} \\bar{} \
    \\vec{} \\dot{} \\tilde{} \\alpha \\beta \\gamma \\delta \\epsilon \\varepsilon \\zeta \\eta \\theta \\iota \
    \\kappa \\lambda \\mu \\nu \\xi \\pi \\rho \\sigma \\tau \\phi \\varphi \\chi \\psi \\omega \\Gamma \\Delta \
    \\Theta \\Lambda \\Xi \\Pi \\Sigma \\Phi \\Psi \\Omega \\small \\large \\Large \\tiny \\color{} \\textcolor{}{} \
    \\frametitle{} \\pause \\sin \\cos \\tan \\log \\ln \\exp \\min \\max";

pub const ENVIRONMENTS: &str = "document itemize enumerate description figure table tabular tabularx equation equation* \
    align align* gather gather* cases matrix pmatrix bmatrix center flushleft flushright quote quotation abstract \
    verbatim lstlisting minipage theorem lemma proof definition frame block columns tikzpicture thebibliography";

pub const PACKAGES: &str = "amsmath amssymb amsthm babel biblatex booktabs caption cleveref enumitem fancyhdr float \
    fontspec geometry graphicx hyperref listings mathtools microtype multirow natbib polyglossia setspace siunitx \
    subcaption tabularx tikz titlesec tocloft todonotes xcolor";

pub const CLASSES: &str = "article report book beamer letter memoir";

/// Where the word before the cursor starts, and what it should be.
fn wanted(text: &str, cursor: usize) -> Option<(usize, Wanted)> {
    let line_start = text[..cursor].rfind('\n').map_or(0, |i| i + 1);
    let line = &text[line_start..cursor];
    if code(line).len() < line.len() {
        return None;
    }
    let word = line.bytes().rev().take_while(u8::is_ascii_alphabetic).count();
    let before = &line[..line.len() - word];
    if before.ends_with('\\') {
        // An odd number of backslashes: `\\` is a line break, not the start of a command.
        if before.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1 {
            return Some((cursor - word - 1, Wanted::Command));
        }
        return None;
    }
    let brace = line.rfind('{')?;
    let typed = &line[brace + 1..];
    if typed.contains(['}', '\\']) {
        return None;
    }
    let mut command = line[..brace].trim_end();
    if command.ends_with(']') {
        command = &command[..command.rfind('[')?];
    }
    let name = &command[command.rfind('\\')? + 1..];
    let wanted = match name.trim_end_matches('*') {
        "begin" => Wanted::Begin,
        "end" => Wanted::End,
        "ref" | "eqref" | "pageref" | "autoref" | "cref" | "Cref" | "nameref" => Wanted::Label,
        n if n.contains("cite") => Wanted::Cite,
        "input" | "include" | "subfile" => Wanted::Source,
        "includegraphics" => Wanted::Image,
        "bibliography" | "addbibresource" => Wanted::Bibliography,
        "usepackage" | "RequirePackage" => Wanted::Package,
        "documentclass" => Wanted::Class,
        _ => return None,
    };
    let item = typed.rfind(',').map_or(0, |i| i + 1);
    let spaces = typed[item..].len() - typed[item..].trim_start().len();
    Some((line_start + brace + 1 + item + spaces, wanted))
}

/// The environment that is still open at the end of `text`.
fn open_environment(text: &str) -> Option<&str> {
    let mut open = Vec::new();
    for line in text.lines().map(code) {
        for (at, _) in line.match_indices('\\') {
            let rest = &line[at + 1..];
            if let Some(name) = rest.strip_prefix("begin").and_then(braced) {
                open.push(name);
            } else if rest.strip_prefix("end").and_then(braced).is_some() {
                open.pop();
            }
        }
    }
    open.pop()
}

/// Suggestions for the word at `cursor` (a byte position), and where that word starts.
pub fn complete(
    text: &str,
    cursor: usize,
    files: &BTreeMap<String, FileInfo>,
    names: &[String],
) -> Option<(usize, Vec<Suggestion>)> {
    let (start, wanted) = wanted(text, cursor)?;
    let typed = &text[start..cursor];
    let closed = text[cursor..].starts_with('}');
    let close = if closed { "" } else { "}" };
    let simple = |label: &str, detail: &str| Suggestion {
        label: label.to_owned(),
        detail: detail.to_owned(),
        insert: format!("{label}{close}"),
    };
    let by_extension = |extensions: &[&str], keep: bool| -> Vec<Suggestion> {
        let matching = names.iter().filter_map(|name| {
            let (stem, extension) = name.rsplit_once('.')?;
            extensions.contains(&extension.to_ascii_lowercase().as_str()).then(|| if keep { name } else { stem })
        });
        matching.map(|name| simple(name, "")).collect()
    };
    let mut all: Vec<Suggestion> = match wanted {
        Wanted::Command => {
            let known = COMMANDS.split_whitespace().map(|command| {
                let label = command.split(['{', '(']).next().unwrap_or(command);
                let label = if command.ends_with(['(', ')']) { command } else { label };
                Suggestion {
                    label: label.to_owned(),
                    detail: command[label.len()..].to_owned(),
                    insert: command.replacen("{}", "{\u{0}}", 1),
                }
            });
            let own = files.values().flat_map(|f| &f.commands).map(|name| Suggestion {
                label: format!("\\{name}"),
                detail: "your command".into(),
                insert: format!("\\{name}"),
            });
            own.chain(known).collect()
        }
        Wanted::Begin => {
            let indent: String = text[..start].rsplit('\n').next().unwrap_or("").chars().take_while(|c| c.is_whitespace()).collect();
            let fill = |name: &str| {
                let item = if ["itemize", "enumerate"].contains(&name) { "\\item " } else { "" };
                format!("{name}}}\n{indent}  {item}\u{0}\n{indent}\\end{{{name}}}")
            };
            // Renaming an environment that already has its \end needs only the name.
            let unfinished = text.matches("\\begin{").count() > text.matches("\\end{").count();
            let make = |name: &str| Suggestion {
                label: name.to_owned(),
                detail: String::new(),
                insert: if unfinished { fill(name) } else { format!("{name}{close}") },
            };
            ENVIRONMENTS.split_whitespace().map(make).collect()
        }
        Wanted::End => open_environment(&text[..start]).map(|name| simple(name, "")).into_iter().collect(),
        Wanted::Label => files.values().flat_map(|f| &f.labels).map(|l| simple(l, "")).collect(),
        Wanted::Cite => files.values().flat_map(|f| &f.cites).map(|(key, title)| simple(key, title)).collect(),
        Wanted::Source => by_extension(&["tex"], false),
        Wanted::Image => by_extension(&["png", "jpg", "jpeg", "pdf", "eps"], true),
        Wanted::Bibliography => by_extension(&["bib"], text[..start].ends_with("\\addbibresource{")),
        Wanted::Package => PACKAGES.split_whitespace().map(|n| simple(n, "")).collect(),
        Wanted::Class => CLASSES.split_whitespace().map(|n| simple(n, "")).collect(),
    };
    let mut seen = HashSet::new();
    all.retain(|s| seen.insert(s.label.clone()));
    let mut scored: Vec<(usize, Suggestion)> = all
        .into_iter()
        .filter_map(|s| {
            // Commands must start as typed; names may match anywhere, also in the title of a work.
            let score = if wanted == Wanted::Command {
                let same = s.label.get(..typed.len()).is_some_and(|l| l.eq_ignore_ascii_case(typed));
                same.then(|| s.label.len() + if s.label.starts_with(typed) { 0 } else { 100 })
            } else if s.label.to_lowercase().starts_with(&typed.to_lowercase()) {
                Some(0)
            } else {
                fuzzy(&s.label, typed).or_else(|| s.detail.to_lowercase().contains(&typed.to_lowercase()).then_some(100_000))
            };
            score.map(|score| (score, s))
        })
        .collect();
    scored.sort_by_key(|(score, _)| *score);
    let list: Vec<Suggestion> = scored.into_iter().map(|(_, s)| s).collect();
    // Nothing to offer when the word is already complete.
    let done = list.is_empty() || (list.len() == 1 && list[0].insert == typed);
    (!done).then_some((start, list))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> BTreeMap<String, FileInfo> {
        let main = "\\newcommand{\\R}{x}\n\\section{One \\& \\emph{two}}\\label{sec:one}\n\\input{parts/a}\n% \\section{No}\n\\section*{Last}";
        let bib = "@book{knuth84,\n  title = {The {TeX}book},\n}\n@string{x = 1}\n@article{lamport, title=\"LaTeX\"}";
        BTreeMap::from([
            ("main.tex".into(), scan(main, false)),
            ("parts/a.tex".into(), scan("\\subsection{Inner}\n\\label{sec:in}\n\\input{main}", false)),
            ("refs.bib".into(), scan(bib, true)),
        ])
    }

    fn labels(text: &str) -> Vec<String> {
        let names = ["main.tex", "parts/a.tex", "img/plot.png", "refs.bib"].map(String::from);
        let found = complete(text, text.len(), &project(), &names);
        found.map(|(_, list)| list.into_iter().map(|s| s.label).collect()).unwrap_or_default()
    }

    #[test]
    fn outline_follows_included_files() {
        let headings: Vec<_> = outline(&project(), "main.tex").into_iter().map(|h| (h.level, h.title, h.file, h.line)).collect();
        let expect = |level, title: &str, file: &str, line| (level, title.to_owned(), file.to_owned(), line);
        assert_eq!(
            headings,
            [expect(0, "One & two", "main.tex", 2), expect(1, "Inner", "parts/a.tex", 1), expect(0, "Last", "main.tex", 5)]
        );
    }

    #[test]
    fn completes_names_from_the_project() {
        assert_eq!(labels("\\ref{sec:"), ["sec:one", "sec:in"]);
        assert_eq!(labels("\\cite{"), ["knuth84", "lamport"]);
        assert_eq!(labels("\\citep[p.~2]{lamport, texb"), ["knuth84"]);
        assert_eq!(labels("\\input{par"), ["parts/a"]);
        assert_eq!(labels("\\includegraphics[width=1cm]{"), ["img/plot.png"]);
        assert_eq!(labels("\\R")[0], "\\R");
        assert_eq!(labels("\\begin{center}\\begin{table}\\end{table}\\end{"), ["center"]);
    }

    #[test]
    fn suggests_commands_only_where_they_belong() {
        assert_eq!(labels("text \\sec")[0], "\\section");
        for text in ["text", "% \\sec", "line \\\\sec", "\\textbf{abc", "\\ref{a} b", ""] {
            assert!(labels(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn inserted_text_closes_braces_and_environments() {
        let insert = |text: &str, cursor: usize| complete(text, cursor, &project(), &[]).unwrap().1[0].insert.clone();
        assert_eq!(insert("\\sectio", 7), "\\section{\u{0}}");
        assert_eq!(insert("  \\begin{itemi", 14), "itemize}\n    \\item \u{0}\n  \\end{itemize}");
        assert_eq!(insert("\\begin{itemi}\\end{itemize}", 12), "itemize");
        assert_eq!(insert("\\cite{knu", 9), "knuth84}");
        assert_eq!(insert("\\cite{knu}", 9), "knuth84");
    }

    #[test]
    fn accepts_any_text() {
        for text in ["\\section{é", "\\section[", "\\", "{", "}\\label{", "\\newcommand", "é\\é{"] {
            scan(text, false);
            scan(text, true);
            for (i, _) in text.char_indices() {
                complete(text, i, &BTreeMap::new(), &[]);
            }
        }
    }
}
