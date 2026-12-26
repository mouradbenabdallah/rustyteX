// The open project: its files, tabs, text and outline.

use super::*;
use crate::project::is_typst;

pub struct ProjectState {
    pub root: PathBuf,
    pub items: Vec<TreeItem>,
    pub collapsed: HashSet<String>,
    pub active: Option<String>,
    /// The document that was compiled last.
    pub last: Option<String>,
    pub buffer: String,
    pub saved: String,
    pub last_edit: Option<Instant>,
    pub tabs: Vec<editor::Tab>,
    /// What the text files define, by project-relative name.
    pub index: latex::Files,
    pub outline: Vec<Heading>,
    /// The index does not include the latest changes to the open file.
    pub stale: bool,
}

impl ProjectState {
    pub fn dirty(&self) -> bool {
        self.active.is_some() && self.buffer != self.saved
    }

    pub fn refresh(&mut self) {
        self.items = list_tree(&self.root);
        self.index = self
            .texts(project::is_source)
            .map(|(rel, text)| {
                let info = latex::scan(&text, rel.to_ascii_lowercase().ends_with(".bib"));
                (rel, info)
            })
            .collect();
        self.update_outline();
    }

    /// The names and contents of all text files with such a name, with unsaved changes.
    pub fn texts(&self, wanted: fn(&str) -> bool) -> impl Iterator<Item = (String, String)> {
        let active = self.active.clone().map(|rel| (rel, self.buffer.clone()));
        let names: Vec<String> = self.items.iter().filter(|i| !i.is_dir && wanted(&i.rel)).map(|i| i.rel.clone()).collect();
        let root = self.root.clone();
        names.into_iter().filter_map(move |rel| {
            if let Some((_, text)) = active.as_ref().filter(|(name, _)| *name == rel) {
                return Some((rel, text.clone()));
            }
            let path = root.join(&rel);
            let small = fs::metadata(&path).is_ok_and(|m| m.len() <= project::LARGEST_SOURCE);
            let text = small.then(|| read_text(&path).ok()).flatten()?;
            Some((rel, text))
        })
    }

    /// The document that the open file belongs to, relative to the project folder.
    pub fn document(&self) -> Option<String> {
        let sources = || self.items.iter().filter(|i| !i.is_dir && is_tex(&i.rel)).map(|i| &i.rel);
        let typst_sources = || self.items.iter().filter(|i| !i.is_dir && is_typst(&i.rel)).map(|i| &i.rel);
        if self.active.as_deref().is_some_and(is_typst) {
            return typst_sources().find(|name| *name == "main.typ").or(self.active.as_ref()).cloned();
        }
        // Without a complete document, there may be a file that will become one.
        let part = || {
            sources()
                .find(|name| *name == "main.tex")
                .or(self.active.as_ref().filter(|a| is_tex(a)))
                .or_else(|| sources().next())
                .or_else(|| typst_sources().find(|name| *name == "main.typ"))
                .or_else(|| typst_sources().next())
                .cloned()
        };
        latex::document_of(&self.index, self.active.as_deref(), self.last.as_deref()).or_else(part)
    }

    pub fn update_index(&mut self) {
        self.stale = false;
        if let Some(rel) = self.active.clone() {
            let info = latex::scan(&self.buffer, rel.to_ascii_lowercase().ends_with(".bib"));
            self.index.insert(rel, info);
        }
        self.update_outline();
    }

    pub fn update_outline(&mut self) {
        if let Some(active) = self.active.as_ref().filter(|a| is_typst(a)) {
            self.outline = typst_outline(&self.buffer, active);
            return;
        }
        let document = self.document();
        self.outline = document.as_deref().map(|d| latex::outline(&self.index, d)).unwrap_or_default();
        // A file that the document does not include has its own outline.
        if let Some(active) = self.active.as_ref().filter(|a| is_tex(a) && Some(*a) != document.as_ref()) {
            let own = latex::outline(&self.index, active);
            if !own.is_empty() && !self.outline.iter().any(|h| h.file == *active) {
                self.outline = own;
            }
        }
    }

    pub fn name(&self) -> String {
        self.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| self.root.display().to_string())
    }
}

fn typst_outline(text: &str, file: &str) -> Vec<Heading> {
    let mut out = Vec::new();
    let mut in_block_comment = false;
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if in_block_comment {
            if line.contains("*/") {
                in_block_comment = false;
            }
            continue;
        }
        if line.starts_with("/*") {
            if !line.contains("*/") {
                in_block_comment = true;
            }
            continue;
        }
        let eqs = line.bytes().take_while(|&b| b == b'=').count();
        if eqs > 0 && line.as_bytes().get(eqs) == Some(&b' ') {
            let title = line[eqs + 1..].trim();
            if !title.is_empty() {
                out.push(Heading { level: eqs.min(4) as u8, title: title.to_owned(), file: file.to_owned(), line: idx + 1 });
            }
        }
    }
    out
}
