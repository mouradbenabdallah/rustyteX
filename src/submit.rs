// What to look at before a report is handed in.

use std::collections::{HashMap, HashSet};

use eframe::egui::{self, RichText};

use crate::app::App;
use crate::{editor, latex, project, theme};

/// Margins that are passed by less than this are hard to see.
const SMALLEST_OVERFLOW: f32 = 5.0;

#[derive(Debug, PartialEq)]
pub struct Finding {
    pub message: String,
    /// The file and line, where it is known.
    pub place: Option<(String, usize)>,
}

/// A figure or table that is not closed yet.
struct Float {
    table: bool,
    line: usize,
    captioned: bool,
    labels: Vec<String>,
}

/// The argument of a command, behind a star and everything in brackets.
fn argument(mut rest: &str) -> Option<&str> {
    rest = rest.strip_prefix('*').unwrap_or(rest).trim_start();
    while rest.starts_with('[') {
        rest = rest[rest.find(']')? + 1..].trim_start();
    }
    let inside = rest.strip_prefix('{')?;
    Some(&inside[..inside.find('}')?])
}

/// Text that the writer still has to replace.
fn unfilled(line: &str) -> Option<&str> {
    const STARTS: [&str; 7] = ["[...]", "[Nom ", "[Prénom", "[Titre", "[Spécialité]", "[Licence", "TODO"];
    let at = STARTS.iter().filter_map(|start| line.find(start)).min()?;
    let rest = &line[at..];
    let end = rest.find(']').map_or(4, |i| i + 1);
    Some(&rest[..end])
}

/// Looks through the sources of a project, given by name and text.
pub fn check(files: &[(String, String)]) -> Vec<Finding> {
    let mut found = Vec::new();
    let mut labels: HashMap<String, (String, usize)> = HashMap::new();
    let mut references = Vec::new();
    let mut cites = Vec::new();
    let mut sources = HashSet::new();
    let mut floats = Vec::new();
    for (name, text) in files {
        if name.to_ascii_lowercase().ends_with(".bib") {
            for line in text.lines().map(str::trim) {
                if let Some((_, key)) = line.strip_prefix('@').and_then(|l| l.split_once('{')) {
                    sources.insert(key.split([',', '}']).next().unwrap_or("").trim().to_owned());
                }
            }
            continue;
        }
        if !project::is_tex(name) {
            continue;
        }
        let mut open: Vec<Float> = Vec::new();
        let mut literal: Option<String> = None;
        for (index, line) in text.lines().enumerate() {
            let place = || (name.clone(), index + 1);
            if let Some(end) = &literal {
                if line.contains(end.as_str()) {
                    literal = None;
                }
                continue;
            }
            let line = latex::code(line);
            if let Some(text) = unfilled(line) {
                found.push(Finding { message: t!("Still to fill in: {text}", text), place: Some(place()) });
            }
            let mut rest = line;
            while let Some(at) = rest.find('\\') {
                rest = &rest[at + 1..];
                let length = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
                let (command, after) = rest.split_at(length);
                if length == 0 {
                    // A backslash before a sign, as in `\\` or `\%`.
                    let skip = after.chars().next().map_or(0, char::len_utf8);
                    rest = &after[skip..];
                    continue;
                }
                rest = after;
                let Some(value) = argument(after).filter(|v| !v.contains('#')) else {
                    continue;
                };
                let keys = || value.split(',').map(str::trim).filter(|k| !k.is_empty());
                match command {
                    "begin" => {
                        let kind = value.trim_end_matches('*');
                        if kind == "figure" || kind == "table" {
                            open.push(Float { table: kind == "table", line: index + 1, captioned: false, labels: Vec::new() });
                        } else if ["verbatim", "Verbatim", "lstlisting", "minted", "comment"].contains(&kind) {
                            literal = Some(format!("\\end{{{value}}}"));
                            break;
                        }
                    }
                    "end" => {
                        let kind = value.trim_end_matches('*');
                        if kind == "figure" || kind == "table" {
                            if let Some(float) = open.pop() {
                                floats.push((name.clone(), float));
                            }
                        }
                    }
                    "caption" | "captionof" => open.iter_mut().for_each(|float| float.captioned = true),
                    "label" => {
                        let label = value.trim().to_owned();
                        if let Some(float) = open.last_mut() {
                            float.labels.push(label.clone());
                        }
                        if labels.insert(label.clone(), place()).is_some() {
                            found.push(Finding { message: t!("The label {name} is used twice.", name = label), place: Some(place()) });
                        }
                    }
                    "bibitem" => {
                        sources.insert(value.trim().to_owned());
                    }
                    "ref" | "eqref" | "pageref" | "autoref" | "cref" | "Cref" | "nameref" | "vref" => {
                        references.extend(keys().map(|k| (k.to_owned(), place())));
                    }
                    _ if command.contains("cite") => cites.extend(keys().filter(|k| *k != "*").map(|k| (k.to_owned(), place()))),
                    _ => {}
                }
            }
        }
    }
    for (name, place) in &references {
        if !labels.contains_key(name) {
            found.push(Finding { message: t!("There is no label {name}.", name), place: Some(place.clone()) });
        }
    }
    for (name, place) in &cites {
        if !sources.contains(name) {
            found.push(Finding { message: t!("There is no source {name} in the bibliography.", name), place: Some(place.clone()) });
        }
    }
    let mentioned: HashSet<&String> = references.iter().map(|(name, _)| name).collect();
    for (file, float) in floats {
        let message = if !float.captioned {
            if float.table {
                t!("This table has no caption.")
            } else {
                t!("This figure has no caption.")
            }
        } else if !float.labels.iter().any(|label| mentioned.contains(label)) {
            if float.table {
                t!("This table is never mentioned in the text.")
            } else {
                t!("This figure is never mentioned in the text.")
            }
        } else {
            continue;
        };
        found.push(Finding { message: message.into(), place: Some((file, float.line)) });
    }
    found
}

/// Lines that TeX could not fit between the margins, from what it wrote.
pub fn overflows(log: &str) -> Vec<Finding> {
    let overflow = |line: &str| {
        let rest = line.strip_prefix("Overfull \\hbox (")?;
        let points: f32 = rest.split("pt too wide").next()?.parse().ok()?;
        let lines = rest.split("at lines ").nth(1)?.trim();
        (points >= SMALLEST_OVERFLOW).then(|| t!("Text goes beyond the margin by {points} pt, at lines {lines}.", points, lines))
    };
    log.lines().filter_map(overflow).map(|message| Finding { message, place: None }).collect()
}

impl App {
    pub fn check_before_submitting(&mut self) {
        let Some(project) = &self.project else {
            return;
        };
        let files: Vec<(String, String)> = project.texts(project::is_source).collect();
        let mut findings = check(&files);
        findings.extend(overflows(&self.log));
        self.findings = Some(findings);
    }

    pub fn findings_window(&mut self, ctx: &egui::Context) {
        let Some(findings) = &self.findings else {
            return;
        };
        let mut close = false;
        let mut goto = None;
        let response = theme::dialog(ctx, "BeforeSubmitting").show(ctx, |ui| {
            theme::dialog_title(ui, t!("Check before submitting"), 520.0);
            if findings.is_empty() {
                ui.label(t!("Nothing to fix was found."));
            }
            egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
                for finding in findings {
                    match &finding.place {
                        Some((file, line)) => {
                            if ui.link(finding.message.as_str()).clicked() {
                                goto = Some((file.clone(), *line));
                            }
                            ui.label(RichText::new(format!("{file}:{line}")).size(11.0).weak());
                        }
                        None => {
                            ui.label(finding.message.as_str());
                        }
                    }
                    ui.add_space(4.0);
                }
            });
            ui.add_space(12.0);
            theme::dialog_buttons(ui, |ui| close = ui.button(t!("Close")).clicked());
        });
        if close || response.should_close() || goto.is_some() {
            self.findings = None;
        }
        if let Some((file, line)) = goto {
            if self.select_file(&file) {
                self.goto = Some(editor::Goto::Line(line));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn messages(text: &str) -> Vec<(String, usize)> {
        let files = [("main.tex".to_owned(), text.to_owned()), ("refs.bib".to_owned(), "@book{known,\n}".to_owned())];
        check(&files).into_iter().map(|f| (f.message, f.place.map_or(0, |(_, line)| line))).collect()
    }

    #[test]
    fn finds_what_is_missing() {
        let text = "\\ref{nowhere} \\cite[p. 2]{known,unknown}\n\\begin{figure}\n\\end{figure}\n% TODO \\ref{no}\n[Nom de l'institut]\n";
        let found = messages(text);
        assert_eq!(found.iter().map(|(_, line)| *line).collect::<Vec<_>>(), [5, 1, 1, 2], "{found:?}");
    }

    #[test]
    fn a_complete_report_has_nothing_to_fix() {
        let text = "See~\\ref{fig:a}. \\cite{known}\n\\begin{figure}\n\\caption{A}\\label{fig:a}\n\\end{figure}\n\\begin{verbatim}\n\\ref{x}\n\\end{verbatim}\n";
        assert_eq!(messages(text), []);
    }

    #[test]
    fn reads_the_margins_from_the_log() {
        let log =
            "Overfull \\hbox (12.5pt too wide) in paragraph at lines 3--4\nOverfull \\hbox (0.4pt too wide) in paragraph at lines 9--9\n";
        assert_eq!(overflows(log).len(), 1);
    }
}
