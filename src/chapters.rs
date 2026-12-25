// Compiles only the chapter that is being written, and shows its pages between those of the last
// complete document. In a long report that takes a fraction of the time. The complete document is
// always compiled afterwards, so numbers that moved are only out of date for a moment.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use crate::pdf::Document;
use crate::synctex::SyncTex;

/// Where a run notes at which page every file begins and ends.
pub const RECORD: &str = "rustytex-parts.log";
/// Read by the saved preamble if it exists.
pub const DRAFT: &str = "rustytex-draft.tex";

/// Part of the saved preamble: writes the record. It changes nothing on the pages.
pub const RECORDER: &str = r"\ifdefined\ReadonlyShipoutCounter
\newwrite\rustytex@parts
\def\rustytex@place{\the\ReadonlyShipoutCounter|\ifdim\pagegoal=\maxdimen\ifhmode1\else0\fi\else\the\pagetotal/\the\pagegoal\fi}
\def\rustytex@look{\thepage/\ifdefined\thechapter\thechapter\fi/\ifdefined\thesection\thesection\fi/\the\baselineskip/\the\parindent/\the\parskip/\the\textwidth/\the\textheight/\ifdefined\languagename\languagename\fi}
\def\rustytex@begins{\begingroup\def\@elt##1{##1=\the\value{##1};}\immediate\write\rustytex@parts{B|\ifx\CurrentFilePath\@empty\else\CurrentFilePath/\fi\CurrentFile|\rustytex@place|\cl@@ckpt|\rustytex@look}\endgroup}
\def\rustytex@ends{\immediate\write\rustytex@parts{E|\rustytex@place}}
\AddToHook{begindocument/end}{\immediate\openout\rustytex@parts=rustytex-parts.log \AddToHook{file/before}{\rustytex@begins}\AddToHook{file/after}{\rustytex@ends}}
\fi";

/// For the start of a run with the saved preamble.
pub const START: &str = r"\openin15=rustytex-draft.tex \ifeof15 \else\closein15 \csname @@input\endcsname rustytex-draft.tex \fi";

/// In the draft, `\input` and `\include` ask what to do with a file. Unknown files are read as usual.
const CODE: &str = r"\makeatletter
\let\rustytex@input\@iinput
\let\rustytex@starttoc\@starttoc
\let\@starttoc\@gobble
\let\rustytex@include\include
\def\rustytex@ask#1{\expandafter\let\expandafter\rustytex@what\csname rustytex@do@\detokenize\expandafter{\expanded{#1}}\endcsname}
\def\@iinput#1{\rustytex@ask{#1}\ifx\rustytex@what\rustytex@leave\expandafter\@gobble\else\ifx\rustytex@what\relax\else\rustytex@what\fi\expandafter\@firstofone\fi{\rustytex@input{#1}}}
\def\include#1{\rustytex@ask{#1}\ifx\rustytex@what\rustytex@leave\clearpage\expandafter\@gobble\else\ifx\rustytex@what\relax\else\rustytex@what\fi\expandafter\@firstofone\fi{\rustytex@include{#1}}}
\def\rustytex@leave{\rustytex@leave@}
\def\rustytex@stop{\clearpage\csname @@end\endcsname}
";

/// The pages of the last complete compilation, and what they were made from.
pub struct Base {
    pub document: Document,
    pub sync: Arc<SyncTex>,
    pub files: Files,
    pub record: Option<String>,
    /// How long the complete compilation took.
    pub took: u128,
}

pub type Files = HashMap<String, (u64, Option<SystemTime>)>;

/// The files of the project, to notice later which ones changed.
pub fn files(project: &Path) -> Files {
    let items = crate::project::list_tree(project).into_iter().filter(|i| !i.is_dir);
    let stamp = |rel: &str| fs::metadata(project.join(rel)).map_or((0, None), |m| (m.len(), m.modified().ok()));
    items.map(|i| (i.rel.clone(), stamp(&i.rel))).collect()
}

/// A file that the main file reads.
#[derive(Debug, PartialEq)]
struct Part {
    name: String,
    /// This file and those that it reads.
    files: HashSet<String>,
    /// The number of finished pages when it began.
    pages: usize,
    /// Whether there was already something on the next page.
    filled: bool,
    /// Whether that was more than fits, so that it is on several pages in the end.
    overfull: bool,
    counters: String,
    look: String,
}

impl Part {
    /// The page where it begins. None if that page has also something of the file before.
    fn first_page(&self, before: Option<&Part>, sync: &SyncTex) -> Option<usize> {
        if !self.filled {
            return Some(self.pages);
        }
        // The pages that a new chapter ends have their header and footer from the chapter's first line.
        let begins = |page: usize| sync.lines_on(page, |file| self.files.contains(file)) > 1;
        if begins(self.pages) {
            return None;
        }
        let page = if self.overfull { (self.pages + 1..self.pages + 10).find(|p| begins(*p))? } else { self.pages + 1 };
        let shared = before.is_some_and(|b| sync.lines_on(page, |file| b.files.contains(file)) > 0);
        (!shared).then_some(page)
    }
}

/// Reads `total/goal`, the height of what is waiting for the next page and the height of a page.
fn overfull(place: &str) -> bool {
    let number = |text: &str| text.trim_end_matches("pt").parse::<f32>().ok();
    place.split_once('/').is_some_and(|(total, goal)| number(total) > number(goal))
}

/// Files that print nothing, for example with definitions, are left out.
fn parts(record: &str) -> Option<Vec<Part>> {
    let mut found = Vec::new();
    let mut open: Option<(Part, (usize, String))> = None;
    let mut depth = 0;
    for line in record.lines() {
        let fields: Vec<&str> = line.split('|').collect();
        match fields[..] {
            ["B", name, pages, place, counters, look] => {
                let name = name.trim_matches('"').replace('\\', "/");
                let name = name.strip_prefix("./").unwrap_or(&name).to_owned();
                depth += 1;
                if let Some((part, _)) = &mut open {
                    part.files.insert(name);
                } else {
                    let pages = pages.parse().ok()?;
                    let part = Part {
                        files: HashSet::from([name.clone()]),
                        name,
                        pages,
                        filled: place != "0",
                        overfull: overfull(place),
                        counters: counters.to_owned(),
                        look: look.to_owned(),
                    };
                    open = Some((part, (pages, place.to_owned())));
                }
            }
            ["E", pages, place] => {
                depth -= 1;
                if depth == 0 {
                    let (part, before) = open.take()?;
                    if before != (pages.parse().ok()?, place.to_owned()) && part.name.ends_with(".tex") {
                        found.push(part);
                    }
                }
            }
            _ => {}
        }
    }
    (depth == 0).then_some(found)
}

/// What to compile for a change.
pub struct Plan {
    /// The pages it replaces.
    pub pages: Range<usize>,
    /// Whether the first page of the draft stands for the end of what comes before.
    filled: bool,
    look: String,
    /// The start of the run.
    pub code: String,
}

impl Base {
    /// None if the complete document has to be compiled.
    pub fn plan(&self, now: &Files) -> Option<Plan> {
        if now.len() != self.files.len() {
            return None;
        }
        let changed: Vec<&String> = now.iter().filter(|(name, stamp)| self.files.get(*name) != Some(stamp)).map(|(name, _)| name).collect();
        let parts = parts(self.record.as_ref()?)?;
        let names: HashSet<&String> = parts.iter().map(|p| &p.name).collect();
        if changed.is_empty() || names.len() != parts.len() {
            return None;
        }
        let places: Option<Vec<usize>> = changed.iter().map(|name| parts.iter().position(|p| p.files.contains(*name))).collect();
        let places = places?;
        let (mut first, mut next) = (*places.iter().min()?, places.iter().max()? + 1);
        // Go on to where a page begins on both sides.
        let begin = |i: usize| parts[i].first_page(i.checked_sub(1).map(|i| &parts[i]), &self.sync);
        let from = loop {
            match begin(first) {
                Some(page) => break page,
                None => first = first.checked_sub(1)?,
            }
        };
        let to = loop {
            match parts.get(next).map(|_| begin(next)) {
                Some(Some(page)) => break Some(page),
                Some(None) => next += 1,
                None => break None,
            }
        };
        let total = self.document.pages.len();
        let start = &parts[first];
        let pages = from..to.unwrap_or(total);
        if pages.is_empty() || pages.end > total || pages.len() * 2 > total {
            return None;
        }
        let mut code = CODE.to_owned();
        let mut rule = |part: &Part, what: &str| {
            let name = part.name.as_str();
            for name in [name, name.trim_end_matches(".tex")] {
                for before in ["", "./"] {
                    code += &format!("\\expandafter\\let\\csname rustytex@do@\\detokenize{{{before}{name}}}\\endcsname\\{what}\n");
                }
            }
        };
        // These would need to be written differently.
        if parts.iter().any(|p| p.name.contains(['%', '#', '\\', '{', '}', '~', '^', '$', '&'])) {
            return None;
        }
        parts[..first].iter().for_each(|p| rule(p, "rustytex@leave"));
        rule(start, "rustytex@enter");
        if let Some(part) = parts.get(next) {
            rule(part, "rustytex@stop");
        }
        let mut enter = if start.filled { "\\ifdim\\pagegoal=\\maxdimen\\null\\fi".to_owned() } else { "\\clearpage".to_owned() };
        for (counter, value) in start.counters.split(';').filter_map(|c| c.split_once('=')) {
            enter += &format!("\\@ifundefined{{c@{counter}}}{{}}{{\\setcounter{{{counter}}}{{{value}}}}}");
        }
        enter += "\\immediate\\write\\rustytex@parts{D|\\the\\ReadonlyShipoutCounter|\\rustytex@look}";
        if start.filled {
            // The draft has only the last of the pages before.
            enter += &format!("\\addtocounter{{page}}{{{}}}", from - start.pages - 1);
        }
        // A table of contents before the chapter is left out, because nobody sees it.
        enter += "\\let\\@starttoc\\rustytex@starttoc";
        // Before the rules, which copy it.
        code = code.replacen("\\def\\rustytex@stop", &format!("\\def\\rustytex@enter{{{enter}}}\n\\def\\rustytex@stop"), 1);
        code += "\\makeatother\n";
        Some(Plan { pages, filled: start.filled, look: start.look.clone(), code })
    }

    /// The complete document with the new pages of a draft.
    pub fn with(&self, plan: &Plan, draft: Document, sync: Option<SyncTex>, skipped: usize) -> (Document, SyncTex) {
        let count = draft.pages.len();
        let sync = self.sync.with_pages(&plan.pages, sync.unwrap_or_default(), skipped, count);
        (self.document.with_pages(&plan.pages, draft), sync)
    }
}

impl Plan {
    /// How many pages of the draft come before the chapter. None if the chapter did not begin the
    /// way it does in the complete document.
    pub fn skipped(&self, record: &str) -> Option<usize> {
        let line = record.lines().find_map(|l| l.strip_prefix("D|"))?;
        let (pages, look) = line.split_once('|')?;
        (look == self.look).then_some(pages.parse::<usize>().ok()? + usize::from(self.filled))
    }
}

/// The folder for drafts next to the one with the complete document.
pub fn folder(built: &Path) -> PathBuf {
    built.with_extension("draft")
}
