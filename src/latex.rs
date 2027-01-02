// Knowledge about LaTeX sources: the outline, names defined in the project, and completion.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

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
    /// What `\documentclass` names.
    class: Option<String>,
    /// Whether `\begin{document}` is here.
    begins: bool,
    /// The main document that this part names, as in `% !TeX root = ../main.tex`.
    root: Option<String>,
    /// The folders that `\graphicspath` names.
    pictures: Vec<String>,
    pub french: bool,
}

impl FileInfo {
    /// Whether this looks like a document, and not like a part of one.
    pub fn is_document(&self) -> bool {
        self.class.is_some() || self.begins
    }

    pub fn inputs(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().filter_map(|e| if let Entry::Input(file) = e { Some(file.as_str()) } else { None })
    }

    /// The main document, from the folder of this file.
    pub fn root(&self) -> Option<&str> {
        self.root.as_deref()
    }
}

/// The sources of a project, by their names from its folder.
pub type Files = BTreeMap<String, FileInfo>;

#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    pub level: u8,
    pub title: String,
    pub file: String,
    pub line: usize,
}

/// The text without its comment.
pub fn code(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut from = 0;
    while let Some(rel) = bytes[from..].iter().position(|&b| b == b'%') {
        let pos = from + rel;
        let mut slashes = 0;
        while pos > slashes && bytes[pos - 1 - slashes] == b'\\' {
            slashes += 1;
        }
        if slashes % 2 == 0 {
            return &line[..pos];
        }
        from = pos + 1;
    }
    line
}

/// Longest argument that is looked at, so that a missing brace in a very long line costs little.
const LONGEST: usize = 2000;

/// The text between the brace at the start of `text` and the one that closes it.
pub fn braced(text: &str) -> Option<&str> {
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
    if rest.starts_with('{') {
        braced(rest)
    } else {
        None
    }
}

/// The folders in `\graphicspath{{images/}{logos/}}`.
fn picture_path(text: &str) -> Vec<String> {
    const COMMAND: &str = "\\graphicspath";
    let mut found = Vec::new();
    for (at, _) in text.match_indices(COMMAND) {
        let line = &text[text[..at].rfind('\n').map_or(0, |i| i + 1)..at];
        let Some(list) = argument(&text[at + COMMAND.len()..]).filter(|_| code(line).len() == line.len()) else {
            continue;
        };
        let mut rest = list.trim_start();
        while let Some(folder) = braced(rest) {
            found.push(folder.trim().to_owned());
            rest = rest[folder.len() + 2..].trim_start();
        }
        // Many people forget the second braces.
        if !list.contains('{') && !list.trim().is_empty() {
            found.push(list.trim().to_owned());
        }
    }
    found
}

/// The options in `[…]`.
fn options(text: &str) -> Option<&str> {
    let text = text.trim_start().strip_prefix('[')?;
    Some(&text[..text.bytes().take(LONGEST).position(|b| b == b']')?])
}

/// The value of a line such as `% !TeX root = ../main.tex`, which other editors use as well.
fn named_root(line: &str) -> Option<&str> {
    let rest = line.trim_start().trim_start_matches('%').trim_start();
    let rest = rest.get(..4).filter(|start| start.eq_ignore_ascii_case("!tex")).map(|_| rest[4..].trim_start())?;
    let (name, value) = rest.split_once('=')?;
    name.trim().eq_ignore_ascii_case("root").then(|| value.trim()).filter(|v| !v.is_empty())
}

/// A name from the folder of the project, for one from `folder` inside it. None if it is outside.
pub fn joined(folder: &str, name: &str) -> Option<String> {
    let mut path: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => drop(path.pop()?),
            part => path.push(part),
        }
    }
    Some(path.join("/"))
}

/// The folder of a file. Empty for the folder of the project.
pub fn folder_of(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |(folder, _)| folder)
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

/// Blocks that print their text as it is.
const LITERAL: [&str; 8] = ["verbatim", "verbatim*", "Verbatim", "lstlisting", "minted", "comment", "filecontents", "filecontents*"];

/// Text that is printed as it is, such as program code. Commands, `$` and `%` mean nothing in it.
#[derive(Debug, PartialEq)]
pub struct Literal {
    pub code: Range<usize>,
    /// Behind the closing mark of `\verb|x|`, and before the `\end` of a block.
    pub end: usize,
}

/// The program code that starts with the backslash at `at`: `\verb|x|`, `\lstinline{x}` or a block.
pub fn literal(text: &str, at: usize) -> Option<Literal> {
    let rest = &text[at..];
    if let Some(name) = rest.strip_prefix("\\begin{") {
        let name = &name[..name.bytes().take(20).position(|b| b == b'}')?];
        let start = at + "\\begin{}".len() + name.len();
        let end = LITERAL.contains(&name).then(|| text[start..].find(&format!("\\end{{{name}}}")).map_or(text.len(), |i| start + i))?;
        return Some(Literal { code: start..end, end });
    }
    let command = ["\\verb", "\\lstinline"].into_iter().find(|command| rest.starts_with(command))?;
    let mut start = at + command.len();
    start += usize::from(text[start..].starts_with('*'));
    if command == "\\lstinline" && text[start..].starts_with('[') {
        start += text[start..].find([']', '\n']).filter(|i| text[start + i..].starts_with(']'))? + 1;
    }
    let open = text[start..].chars().next().filter(|c| !c.is_alphanumeric() && !c.is_whitespace())?;
    let close = if open == '{' && command != "\\verb" { '}' } else { open };
    start += open.len_utf8();
    // It has to end in the same line.
    let end = start + text[start..].find([close, '\n']).unwrap_or(text.len() - start);
    let closed = text[end..].starts_with(close);
    Some(Literal { code: start..end, end: end + if closed { close.len_utf8() } else { 0 } })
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
    info.french = crate::spell::is_french(text);
    info.root = text.lines().take(10).find_map(named_root).map(str::to_owned);
    info.pictures = picture_path(text);
    // Printed as it is, so the commands inside mean nothing.
    let mut until: Option<String> = None;
    for (number, line) in text.lines().enumerate() {
        if let Some(end) = &until {
            if line.contains(end.as_str()) {
                until = None;
            }
            continue;
        }
        let line = code(line);
        let bytes = line.as_bytes();
        let mut at = 0;
        let mut done = 0;
        while let Some(rel) = bytes[at..].iter().position(|&b| b == b'\\') {
            let pos = at + rel;
            at = pos + 1;
            if pos < done {
                continue;
            }
            let rest = &line[pos + 1..];
            let len = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
            let (name, rest) = rest.split_at(len);
            match name {
                "part" | "chapter" | "section" | "subsection" | "subsubsection" | "frametitle" => {
                    let level = match name {
                        "part" => 0,
                        "chapter" => 1,
                        "section" => 2,
                        "subsection" | "frametitle" => 3,
                        _ => 4,
                    };
                    // A title may continue on the next line; show what is on this one.
                    let title = argument(rest).or_else(|| rest.trim_start_matches('*').strip_prefix('{').map(shortened));
                    if let Some(title) = title {
                        info.entries.push(Entry::Heading(level, plain(title), number + 1));
                    }
                }
                "input" | "include" | "subfile" | "subfileinclude" | "includestandalone" => {
                    // TeX also understands `\input file`.
                    let word = || rest.starts_with(' ').then(|| rest.split_whitespace().next()).flatten().filter(|_| name == "input");
                    if let Some(file) = argument(rest).or_else(word) {
                        info.entries.push(Entry::Input(file.trim().trim_matches('"').trim_start_matches("./").to_owned()));
                    }
                }
                "import" | "subimport" | "inputfrom" | "subinputfrom" | "includefrom" | "subincludefrom" => {
                    let rest = rest.trim_start_matches('*').trim_start();
                    if let Some(folder) = braced(rest) {
                        if let Some(file) = argument(&rest[folder.len() + 2..]) {
                            info.entries.push(Entry::Input(format!("{}/{}", folder.trim().trim_end_matches('/'), file.trim())));
                        }
                    }
                }
                "documentclass" | "documentstyle" if info.class.is_none() => {
                    info.class = argument(rest).map(|class| class.trim().to_owned());
                    if info.class.as_deref() == Some("subfiles") {
                        info.root = options(rest).map(|root| root.trim().to_owned());
                    }
                }
                "begin" => match argument(rest).unwrap_or("") {
                    "document" => info.begins = true,
                    block if LITERAL.contains(&block) => {
                        let end = format!("\\end{{{block}}}");
                        if !rest.contains(&end) {
                            until = Some(end);
                        }
                        break;
                    }
                    _ => {}
                },
                "verb" | "lstinline" => done = literal(line, pos).map_or(0, |literal| literal.end),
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

/// Where the document that starts at `root` has its pictures, besides its own folder.
pub fn picture_folders(files: &Files, root: &str) -> Vec<String> {
    let mut names: Vec<&str> = follow(files, root).0.into_iter().collect();
    names.sort_unstable();
    names.iter().filter_map(|name| files.get(*name)).flat_map(|info| info.pictures.clone()).collect()
}

/// The file that `input` means in the part `from` of a document in the folder `base`.
fn find<'a>(files: &'a Files, base: &str, from: &str, input: &str) -> Option<&'a str> {
    [base, folder_of(from)].iter().find_map(|folder| {
        let path = joined(folder, input)?;
        let (name, _) = files.get_key_value(&path).or_else(|| files.get_key_value(&format!("{path}.tex")))?;
        Some(name.as_str())
    })
}

/// All files of the document that starts at `root`, with its headings in their order.
fn follow<'a>(files: &'a Files, root: &'a str) -> (HashSet<&'a str>, Vec<Heading>) {
    /// TeX opens 15 files inside each other.
    const DEEPEST: usize = 15;
    fn walk<'a>(files: &'a Files, base: &str, name: &'a str, deep: usize, seen: &mut HashSet<&'a str>, out: &mut Vec<Heading>) {
        let Some(info) = files.get(name).filter(|_| deep < DEEPEST && seen.insert(name)) else {
            return;
        };
        for entry in &info.entries {
            match entry {
                Entry::Heading(level, title, line) => {
                    out.push(Heading { level: *level, title: title.clone(), file: name.to_owned(), line: *line });
                }
                Entry::Input(file) => {
                    if let Some(file) = find(files, base, name, file) {
                        walk(files, base, file, deep + 1, seen, out);
                    }
                }
            }
        }
    }
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    walk(files, folder_of(root), root, 0, &mut seen, &mut out);
    (seen, out)
}

/// The documents of a project, without files that are a part of another one. The best comes first.
pub fn documents(files: &Files) -> Vec<&str> {
    let sources = files.iter().filter(|(name, _)| crate::project::is_tex(name));
    let whole: Vec<(&str, HashSet<&str>)> = sources
        .filter_map(|(name, info)| {
            let (parts, _) = follow(files, name);
            // A main file may only consist of a preamble and a body.
            let has = |test: &dyn Fn(&FileInfo) -> bool| parts.iter().any(|p| test(&files[*p]));
            let is = info.is_document() || has(&|i| i.class.is_some() && !i.begins) && has(&|i| i.begins && i.class.is_none());
            is.then_some((name.as_str(), parts))
        })
        .collect();
    let mut inside = HashSet::new();
    for (name, parts) in &whole {
        // Files may include each other.
        inside.extend(
            whole
                .iter()
                .filter(|(other, others)| other != name && parts.contains(other) && !others.contains(name))
                .map(|(other, _)| *other),
        );
    }
    let mut found: Vec<_> = whole.iter().filter(|(name, _)| !inside.contains(name)).collect();
    const USUAL: [&str; 11] = ["main", "rapport", "report", "thes", "thès", "memoire", "mémoire", "pfe", "master", "document", "article"];
    found.sort_by_key(|(name, parts)| {
        let info = &files[*name];
        let stem = name.rsplit('/').next().unwrap_or(name).to_lowercase();
        let single = info.class.as_deref().is_some_and(|c| c == "standalone" || c == "subfiles");
        let usual = USUAL.iter().position(|u| stem.starts_with(u)).unwrap_or(USUAL.len());
        let begins = parts.iter().any(|p| files[*p].begins);
        (single || !begins, *name != "main.tex", name.matches('/').count(), usual, Reverse(parts.len()), *name)
    });
    found.into_iter().map(|(name, _)| *name).collect()
}

/// The document that the open file belongs to. For other files, `last` if it is still there, or
/// the most likely one. None if the project only has parts.
pub fn document_of(files: &Files, active: Option<&str>, last: Option<&str>) -> Option<String> {
    let all = documents(files);
    let named = || {
        let active = active?;
        let root = joined(folder_of(active), files.get(active)?.root.as_deref()?)?;
        [root.clone(), format!("{root}.tex")].into_iter().find(|root| files.contains_key(root))
    };
    if let Some(active) = active.filter(|a| all.contains(a)) {
        return Some(active.to_owned());
    }
    if let Some(root) = named() {
        return Some(root);
    }
    let with: Vec<&str> = active.map_or_else(Vec::new, |a| all.iter().copied().filter(|d| follow(files, d).0.contains(a)).collect());
    let from = if with.is_empty() { all } else { with };
    last.filter(|l| from.contains(l)).or_else(|| from.first().copied()).map(str::to_owned)
}

/// Whether the document that starts at `root` is in French.
pub fn is_french(files: &Files, root: &str) -> bool {
    follow(files, root).0.iter().any(|name| files[*name].french)
}

/// All headings of the document that starts at `root`, following included files.
pub fn outline(files: &Files, root: &str) -> Vec<Heading> {
    let (_, mut out) = follow(files, root);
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
pub fn complete(text: &str, cursor: usize, files: &BTreeMap<String, FileInfo>, names: &[String]) -> Option<(usize, Vec<Suggestion>)> {
    let (start, wanted) = wanted(text, cursor)?;
    let typed = &text[start..cursor];
    let closed = text[cursor..].starts_with('}');
    let close = if closed { "" } else { "}" };
    let simple =
        |label: &str, detail: &str| Suggestion { label: label.to_owned(), detail: detail.to_owned(), insert: format!("{label}{close}") };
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
                detail: t!("your command").into(),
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

    fn files(sources: &[(&str, &str)]) -> Files {
        sources.iter().map(|(name, text)| ((*name).to_owned(), scan(text, false))).collect()
    }

    #[test]
    fn finds_the_folders_of_pictures() {
        let report = files(&[
            ("report.tex", "\\documentclass{report}\n% \\graphicspath{{old/}}\n\\graphicspath{{images/}{ ../logos/ }}\n\\input{more}\\begin{document}\\end{document}"),
            ("more.tex", "\\graphicspath{\n  {figures/}\n}"),
            ("other.tex", "\\graphicspath{photos}\\documentclass{article}\\begin{document}\\end{document}"),
        ]);
        assert_eq!(picture_folders(&report, "report.tex"), ["figures/", "images/", "../logos/"]);
        assert_eq!(picture_folders(&report, "other.tex"), ["photos"]);
        assert!(
            picture_path("\\graphicspath").is_empty()
                && picture_path("\\graphicspath{{a").is_empty()
                && picture_path("\\graphicspath{}").is_empty()
        );
    }

    #[test]
    fn program_code_is_not_part_of_the_document() {
        let found = |text: &str| literal(text, 0).map(|found| (text[found.code].to_owned(), text[found.end..].to_owned()));
        for (text, code, rest) in [
            ("\\verb|\\a{%|b", "\\a{%", "b"),
            ("\\verb*+é+", "é", ""),
            ("\\verb{x{b", "x", "b"),
            ("\\lstinline[language=C]{int x}b", "int x", "b"),
            ("\\lstinline!x!b", "x", "b"),
            ("\\begin{verbatim}\n$\\end{verbatim}b", "\n$", "\\end{verbatim}b"),
            // Without an end.
            ("\\verb|x\ny", "x", "\ny"),
            ("\\verb|x", "x", ""),
            ("\\begin{lstlisting}x", "x", ""),
        ] {
            assert_eq!(found(text), Some((code.to_owned(), rest.to_owned())), "{text}");
        }
        for text in ["\\verb", "\\verb x", "\\verbatiminput{a}", "\\begin{center}|x|", "\\begin{", "\\lstinline[a", "\\lstinline[a\n]|x|"] {
            assert!(found(text).is_none(), "{text}");
        }
        let guide = files(&[("a.tex", "Use \\verb|\\section{...}| or \\verb+\\label{no}+.\n\\section{One}\\verb|\\cite|\\label{yes}")]);
        assert_eq!(outline(&guide, "a.tex").iter().map(|heading| heading.title.as_str()).collect::<Vec<_>>(), ["One"]);
        assert_eq!(guide["a.tex"].labels, ["yes"]);
    }

    #[test]
    fn finds_the_document_of_a_file() {
        let (chapter, whole) = ("\\chapter{One}\nText", "\\documentclass{article}\\begin{document}x\\end{document}");
        let report = files(&[
            ("rapport.tex", "\\documentclass{report}\n\\input{reglages}\n\\begin{document}\n\\include{chapitres/un}\n\\input chapitres/deux \n\\end{document}"),
            ("reglages.tex", "\\usepackage[french]{babel}"),
            ("chapitres/un.tex", chapter),
            ("chapitres/deux.tex", "\\begin{verbatim}\n\\documentclass{article}\n\\begin{document}\n\\section{No}\n\\end{verbatim}\n\\section{Yes}"),
            ("chapitres/trois.tex", chapter),
            ("annexe.tex", whole),
        ]);
        assert_eq!(documents(&report), ["rapport.tex", "annexe.tex"]);
        for (active, last, expected) in [
            (None, None, "rapport.tex"),
            (Some("chapitres/un.tex"), None, "rapport.tex"),
            (Some("chapitres/deux.tex"), Some("annexe.tex"), "rapport.tex"),
            // Not included yet.
            (Some("chapitres/trois.tex"), None, "rapport.tex"),
            (Some("annexe.tex"), Some("rapport.tex"), "annexe.tex"),
            (Some("refs.bib"), Some("annexe.tex"), "annexe.tex"),
            (Some("refs.bib"), Some("gone.tex"), "rapport.tex"),
        ] {
            assert_eq!(document_of(&report, active, last).as_deref(), Some(expected), "{active:?} {last:?}");
        }
        assert!(is_french(&report, "rapport.tex") && !is_french(&report, "annexe.tex"));
        let titles: Vec<_> = outline(&report, "rapport.tex").into_iter().map(|h| h.title).collect();
        assert_eq!(titles, ["One", "Yes"]);

        // main.tex is the main document, even if others come first in the alphabet.
        let several = files(&[("a.tex", whole), ("main.tex", whole), ("old/main.tex", whole)]);
        assert_eq!(documents(&several), ["main.tex", "a.tex", "old/main.tex"]);
        // The preamble and the text may be in other files.
        let split = files(&[
            ("all.tex", "\\input{a}\\input{b}"),
            ("a.tex", "\\documentclass{book}"),
            ("b.tex", "\\begin{document}x\\end{document}"),
        ]);
        assert_eq!(documents(&split), ["all.tex"]);
        assert_eq!(document_of(&split, Some("a.tex"), None).as_deref(), Some("all.tex"));
        // Names in a document start in its folder.
        let deep = files(&[
            (
                "PFE/Rapport/pfe.tex",
                "\\documentclass{report}\\begin{document}\\input{ch/un}\\import{ch/}{deux}\\input{../commun/fin}\\end{document}",
            ),
            ("PFE/Rapport/ch/un.tex", chapter),
            ("PFE/Rapport/ch/deux.tex", chapter),
            ("PFE/commun/fin.tex", chapter),
        ]);
        for name in ["PFE/Rapport/ch/un.tex", "PFE/Rapport/ch/deux.tex", "PFE/commun/fin.tex"] {
            assert_eq!(document_of(&deep, Some(name), None).as_deref(), Some("PFE/Rapport/pfe.tex"));
        }
        assert_eq!(outline(&deep, "PFE/Rapport/pfe.tex").len(), 3);
        // A part can name its document.
        let named = files(&[
            ("these.tex", "\\documentclass{book}\\begin{document}\\subfile{parts/one}\\end{document}"),
            ("other.tex", whole),
            ("parts/one.tex", "\\documentclass[../these.tex]{subfiles}\\begin{document}x\\end{document}"),
            ("parts/two.tex", "% !TeX root = ../these\n\\chapter{Two}"),
            ("parts/three.tex", "%!TEX ROOT=../../outside.tex\n"),
        ]);
        for name in ["parts/one.tex", "parts/two.tex"] {
            assert_eq!(document_of(&named, Some(name), Some("other.tex")).as_deref(), Some("these.tex"));
        }
        assert_eq!(document_of(&named, Some("parts/three.tex"), None).as_deref(), Some("these.tex"));
        // Nothing to compile, and files that include each other.
        assert_eq!(document_of(&files(&[("a.tex", chapter)]), Some("a.tex"), None), None);
        let circle = files(&[("a.tex", "\\documentclass{a}\\input{b}"), ("b.tex", "\\documentclass{a}\\input{a}")]);
        assert_eq!(documents(&circle), ["a.tex", "b.tex"]);
    }

    fn project() -> BTreeMap<String, FileInfo> {
        let main =
            "\\newcommand{\\R}{x}\n\\section{One \\& \\emph{two}}\\label{sec:one}\n\\input{parts/a}\n% \\section{No}\n\\section*{Last}";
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
