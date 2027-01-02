// The page goal of a project and how many words its files have.

use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText, Sense};

use crate::app::App;
use crate::highlight;
use crate::project::{self, save_config};

/// More pages than any report has.
const MOST_PAGES: usize = 2000;
/// How many projects remember their goal.
const MOST_GOALS: usize = 30;

/// Words that a reader sees: without commands, math and comments.
fn words(name: &str, text: &str) -> usize {
    let count = |part: &str| part.split_whitespace().filter(|word| word.chars().any(char::is_alphanumeric)).count();
    if !project::is_tex(name) {
        return count(text);
    }
    highlight::Cache::default()
        .prose_syntax(text, highlight::Syntax::Latex, &(0..text.len()))
        .into_iter()
        .map(|range| count(&text[range]))
        .sum()
}

/// The page goal of a project, from the goals in the settings.
pub fn of(goals: &[(PathBuf, usize)], root: &Path) -> Option<usize> {
    goals.iter().find(|(path, _)| path == root).map(|(_, pages)| *pages)
}

/// Sets the page goal of a project. Zero removes it.
fn set(goals: &mut Vec<(PathBuf, usize)>, root: &Path, pages: usize) {
    goals.retain(|(path, _)| path != root);
    if pages > 0 {
        goals.insert(0, (root.to_owned(), pages.min(MOST_PAGES)));
        goals.truncate(MOST_GOALS);
    }
}

impl App {
    /// The number of words in the status bar, which opens the page goal.
    pub fn word_goal(&mut self, ui: &mut egui::Ui, words_here: usize) {
        let Some(root) = self.project.as_ref().map(|p| p.root.clone()) else {
            return;
        };
        let colors = self.colors();
        let pages = self.pdf.as_ref().map(|pdf| pdf.pages.len());
        let mut goal = of(&self.cfg.goals, &root).unwrap_or(0);
        let mut text = t!("{count} words", count = words_here);
        if let Some(done) = pages.filter(|_| goal > 0) {
            text = format!("{text}  ·  {}", t!("{done} of {goal} pages", done, goal));
        }
        let color = if pages.is_some_and(|done| goal > 0 && done >= goal) { colors.math } else { colors.muted };
        let response = ui
            .add(egui::Label::new(RichText::new(text).size(12.0).color(color)).sense(Sense::click()))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(t!("Words and pages"));
        egui::Popup::from_toggle_button_response(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_min_width(240.0);
            ui.horizontal(|ui| {
                let label = ui.label(t!("Page goal")).id;
                let field = egui::DragValue::new(&mut goal).range(0..=MOST_PAGES).speed(0.25);
                if ui.add(field).labelled_by(label).changed() {
                    set(&mut self.cfg.goals, &root, goal);
                    save_config(&self.cfg);
                }
            });
            match pages {
                Some(done) if goal > 0 => {
                    ui.add(egui::ProgressBar::new((done as f32 / goal as f32).min(1.0)).desired_height(6.0));
                }
                None => {
                    ui.weak(t!("Compile to count the pages."));
                }
                _ => {}
            }
            ui.separator();
            ui.weak(t!("Words in each file"));
            // Counted again only after a change.
            let key = egui::Id::unique(("words_in_files", &root));
            let revision = self.revision;
            let known = ui.data(|d| d.get_temp::<(u64, Vec<(String, usize)>)>(key));
            let files = match known.filter(|(counted, _)| *counted == revision) {
                Some((_, files)) => files,
                None => {
                    let Some(project) = &self.project else { return };
                    let files: Vec<(String, usize)> = project
                        .texts(|name| project::is_tex(name) || project::is_typst(name))
                        .map(|(name, text)| {
                            let count = words(&name, &text);
                            (name, count)
                        })
                        .collect();
                    ui.data_mut(|d| d.insert_temp(key, (revision, files.clone())));
                    files
                }
            };
            egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                egui::Grid::new("words_grid").num_columns(2).spacing([24.0, 4.0]).show(ui, |ui| {
                    for (name, count) in &files {
                        ui.label(name);
                        ui.label(count.to_string());
                        ui.end_row();
                    }
                    ui.strong(t!("Total"));
                    ui.strong(files.iter().map(|(_, count)| count).sum::<usize>().to_string());
                    ui.end_row();
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_and_comments_are_not_words() {
        let text = "\\section{The results} % not this\nWe measured $x^2$ twice : done.\n";
        assert_eq!(words("main.tex", text), 6);
        assert_eq!(words("main.typ", "One two"), 2);
    }

    #[test]
    fn every_project_has_its_own_goal() {
        let mut goals = Vec::new();
        set(&mut goals, Path::new("a"), 40);
        set(&mut goals, Path::new("b"), 60);
        set(&mut goals, Path::new("a"), 50);
        assert_eq!((of(&goals, Path::new("a")), of(&goals, Path::new("b"))), (Some(50), Some(60)));
        set(&mut goals, Path::new("a"), 0);
        assert_eq!(goals, [(PathBuf::from("b"), 60)]);
        let cfg = project::Config { goals: goals.clone(), ..Default::default() };
        assert_eq!(project::parse_config(&project::format_config(&cfg)).goals, goals);
    }
}
