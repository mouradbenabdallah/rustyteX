// A first draft of the slides for a defence, made from the report.

use crate::app::App;
use crate::{latex, project, store};

/// Parts of a report that nobody presents.
const NOT_SHOWN: [&str; 10] = [
    "Dédicaces",
    "Remerciements",
    "Résumé",
    "Liste des abréviations",
    "Annexes",
    "Dedication",
    "Acknowledgments",
    "Abstract",
    "List of abbreviations",
    "Appendices",
];
/// Files that include each other must end somewhere.
const DEEPEST: usize = 8;

#[derive(Default)]
struct Slide {
    title: String,
    points: Vec<String>,
}

#[derive(Default)]
struct Chapter {
    title: String,
    slides: Vec<Slide>,
    /// Picture and caption.
    figures: Vec<(String, String)>,
}

#[derive(Default)]
struct Report {
    title: Option<String>,
    author: Option<String>,
    pictures: Option<String>,
    chapters: Vec<Chapter>,
    /// Inside a part that is not shown.
    skipping: bool,
    /// The picture of the figure that is open.
    picture: Option<String>,
}

/// The argument of a command, behind a star and brackets.
fn argument(mut rest: &str) -> Option<&str> {
    rest = rest.strip_prefix('*').unwrap_or(rest).trim_start();
    while rest.starts_with('[') {
        rest = rest[rest.find(']')? + 1..].trim_start();
    }
    latex::braced(rest)
}

impl Report {
    fn read(&mut self, text: &str, find: &dyn Fn(&str) -> Option<String>, depth: usize) {
        for line in text.lines() {
            let line = latex::code(line);
            for (at, _) in line.match_indices('\\') {
                let rest = &line[at + 1..];
                let length = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
                let (command, after) = rest.split_at(length);
                let Some(value) = argument(after).filter(|v| !v.contains('#')) else {
                    continue;
                };
                let value = value.trim().to_owned();
                match command {
                    "input" | "include" if depth < DEEPEST => {
                        if let Some(text) = find(&value) {
                            self.read(&text, find, depth + 1);
                        }
                    }
                    "title" => self.title = Some(value),
                    "author" => self.author = Some(value),
                    "graphicspath" => self.pictures = Some(value),
                    "chapter" => {
                        self.skipping = NOT_SHOWN.contains(&value.as_str());
                        if !self.skipping {
                            self.chapters.push(Chapter { title: value, ..Default::default() });
                        }
                    }
                    "section" if !self.skipping => {
                        // An article has no chapters.
                        if self.chapters.is_empty() {
                            self.chapters.push(Chapter::default());
                        }
                        if let Some(chapter) = self.chapters.last_mut() {
                            chapter.slides.push(Slide { title: value, ..Default::default() });
                        }
                    }
                    "subsection" if !self.skipping => {
                        if let Some(slide) = self.chapters.last_mut().and_then(|c| c.slides.last_mut()) {
                            slide.points.push(value);
                        }
                    }
                    "includegraphics" => self.picture = Some(value),
                    "caption" if !self.skipping => {
                        if let (Some(picture), Some(chapter)) = (self.picture.take(), self.chapters.last_mut()) {
                            chapter.figures.push((picture, value));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

fn frame(out: &mut String, title: &str, points: &[String]) {
    out.push_str(&format!("\\begin{{frame}}{{{title}}}\n  \\begin{{itemize}}\n"));
    for point in points {
        out.push_str(&format!("    \\item {point}\n"));
    }
    if points.is_empty() {
        out.push_str("    \\item \\ldots\n");
    }
    out.push_str("  \\end{itemize}\n\\end{frame}\n\n");
}

/// The slides for a report. `find` gives the text of a file that it includes.
pub fn make(main: &str, name: &str, find: &dyn Fn(&str) -> Option<String>) -> String {
    let french = crate::spell::is_french(main);
    let mut report = Report::default();
    report.read(main, find, 0);
    let mut out = String::from(if french { "\\documentclass[french]{beamer}\n" } else { "\\documentclass{beamer}\n" });
    out.push_str("\\usepackage{graphicx}\n");
    if let Some(folders) = &report.pictures {
        out.push_str(&format!("\\graphicspath{{{folders}}}\n"));
    }
    let title = report.title.unwrap_or_else(|| project::latex_escape(name));
    out.push_str(&format!("\\title{{{title}}}\n"));
    if let Some(author) = &report.author {
        out.push_str(&format!("\\author{{{author}}}\n"));
    }
    out.push_str("\\date{\\today}\n\n\\begin{document}\n\n\\frame{\\titlepage}\n\n");
    if report.chapters.iter().any(|c| !c.title.is_empty()) {
        out.push_str("\\begin{frame}{Plan}\n  \\tableofcontents\n\\end{frame}\n\n");
    }
    for chapter in &report.chapters {
        if !chapter.title.is_empty() {
            out.push_str(&format!("\\section{{{}}}\n", chapter.title));
            if chapter.slides.is_empty() {
                frame(&mut out, &chapter.title, &[]);
            }
        }
        for slide in &chapter.slides {
            frame(&mut out, &slide.title, &slide.points);
        }
        for (picture, caption) in &chapter.figures {
            out.push_str(&format!(
                "\\begin{{frame}}{{{caption}}}\n  \\centering\n  \\includegraphics[width=0.9\\textwidth,height=0.7\\textheight,keepaspectratio]{{{picture}}}\n\\end{{frame}}\n\n"
            ));
        }
    }
    let thanks = if french { "Merci de votre attention" } else { "Thank you" };
    out.push_str(&format!("\\begin{{frame}}\n  \\centering\\Large {thanks}\n\\end{{frame}}\n\n\\end{{document}}\n"));
    out
}

impl App {
    pub fn make_slides(&mut self) {
        let Some(project) = &self.project else {
            return;
        };
        let files: Vec<(String, String)> = project.texts(project::is_tex).collect();
        let Some(document) = project.document().filter(|name| project::is_tex(name)) else {
            self.toast(t!("Slides can be made from a LaTeX report."), true);
            return;
        };
        // Included files are named from the folder of the main document.
        let folder = document.rfind('/').map_or("", |at| &document[..=at]).to_owned();
        let find = |wanted: &str| {
            let full = format!("{folder}{wanted}");
            let with_ending = format!("{full}.tex");
            files.iter().find(|(name, _)| *name == full || *name == with_ending).map(|(_, text)| text.clone())
        };
        let Some((_, main)) = files.iter().find(|(name, _)| *name == document) else {
            return;
        };
        let slides = make(main, &project.name(), &find);
        // Never over a file that is there already.
        let root = project.root.clone();
        let mut names = std::iter::once("presentation.tex".to_owned()).chain((2..).map(|n| format!("presentation-{n}.tex")));
        let Some(name) = names.find_map(|n| Some(format!("{folder}{n}")).filter(|n| !root.join(n).exists())) else {
            return;
        };
        if let Err(e) = store::write(&root.join(&name), slides.as_bytes()) {
            self.toast(t!("Could not create {path}: {reason}.", path = name, reason = store::reason(&e)), true);
            return;
        }
        if let Some(project) = self.project.as_mut() {
            project.refresh();
        }
        self.select_file(&name);
        self.toast(t!("The slides are in {name}. Change them as you like, then compile.", name), false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_slides_from_chapters_sections_and_figures() {
        let main = "\\documentclass[french]{report}\n\\begin{document}\n\\chapter*{Remerciements}\n\\section{Hidden}\n\\include{one}\n\\end{document}\n";
        let one = "\\chapter{Analyse}\n\\section{Besoins}\n\\subsection{Acteurs}\n\\begin{figure}\\includegraphics[width=3cm]{a.png}\n\\caption{Un \\textbf{schéma}}\n\\end{figure}\n";
        let slides = make(main, "R&D", &|name| (name == "one").then(|| one.to_owned()));
        for part in
            ["\\section{Analyse}", "\\begin{frame}{Besoins}", "\\item Acteurs", "{a.png}", "{Un \\textbf{schéma}}", "R\\&D", "Merci"]
        {
            assert!(slides.contains(part), "no {part} in {slides}");
        }
        assert!(!slides.contains("Hidden") && !slides.contains("Remerciements"), "{slides}");
    }
}
