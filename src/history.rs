// Older versions of the files of a project. They stay on this computer, outside the project.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::{self, RichText};
use sha2::{Digest, Sha256};

use crate::app::App;
use crate::{project, store, theme};

/// Not more than one version in this many seconds.
const APART: u64 = 600;
/// How many versions of a file are kept.
const MOST: usize = 50;

pub struct Versions {
    /// The file that they are of.
    file: String,
    /// When each was kept, the newest first.
    times: Vec<u64>,
    /// The one that is looked at, and its text.
    shown: Option<(u64, String)>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Where the versions of one file are.
fn folder(root: &Path, file: &str) -> Option<PathBuf> {
    let key = Sha256::digest(format!("{}\n{file}", root.display()).as_bytes());
    let key: String = key.iter().take(12).map(|byte| format!("{byte:02x}")).collect();
    Some(project::config_path()?.with_file_name("history").join(key))
}

/// The times of the versions in a folder, the newest first.
fn times(folder: &Path) -> Vec<u64> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut times: Vec<u64> = entries.filter_map(|entry| entry.file_name().to_string_lossy().parse().ok()).collect();
    times.sort_unstable_by(|a, b| b.cmp(a));
    times
}

/// Keeps a version, unless it is the same as the newest one or, without `at_once`, too soon after it.
fn keep_in(folder: &Path, text: &str, time: u64, at_once: bool) {
    let kept = times(folder);
    if let Some(&newest) = kept.first() {
        let same = fs::read(folder.join(newest.to_string())).is_ok_and(|old| old == text.as_bytes());
        if same || (!at_once && time < newest + APART) {
            return;
        }
    }
    // Two in the same second must not replace each other.
    let time = kept.first().map_or(time, |&newest| time.max(newest + 1));
    if fs::create_dir_all(folder).is_err() || store::write(&folder.join(time.to_string()), text.as_bytes()).is_err() {
        return;
    }
    for old in times(folder).into_iter().skip(MOST) {
        let _ = fs::remove_file(folder.join(old.to_string()));
    }
}

/// Keeps how a file was before it is saved again.
pub fn keep(root: &Path, file: &str, text: &str) {
    // Tests must not write into the settings of the person running them.
    if cfg!(test) || text.is_empty() {
        return;
    }
    if let Some(folder) = folder(root, file) {
        keep_in(&folder, text, now(), false);
    }
}

fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => t!("Just now").into(),
        60..3600 => tn!("{count} minute ago", "{count} minutes ago", (seconds / 60) as usize),
        3600..86400 => tn!("{count} hour ago", "{count} hours ago", (seconds / 3600) as usize),
        _ => tn!("{count} day ago", "{count} days ago", (seconds / 86400) as usize),
    }
}

impl App {
    pub fn open_history(&mut self) {
        let Some(project) = &self.project else {
            return;
        };
        let Some(file) = project.active.clone() else {
            return;
        };
        let times = folder(&project.root, &file).map(|folder| times(&folder)).unwrap_or_default();
        self.versions = Some(Versions { file, times, shown: None });
    }

    pub fn history_window(&mut self, ctx: &egui::Context) {
        let Some(project) = &self.project else {
            self.versions = None;
            return;
        };
        let root = project.root.clone();
        let active = project.active.clone();
        let Some(versions) = &mut self.versions else {
            return;
        };
        // Another file was opened.
        if active.as_ref() != Some(&versions.file) {
            self.versions = None;
            return;
        }
        let mut close = false;
        let mut restore = None;
        let response = theme::dialog(ctx, "VersionHistory").show(ctx, |ui| {
            theme::dialog_title(ui, t!("Version history"), 560.0);
            ui.label(RichText::new(versions.file.as_str()).weak());
            if versions.times.is_empty() {
                ui.label(t!("No older version yet. One is kept while you work and save."));
            }
            let time = now();
            egui::ScrollArea::vertical().id_salt("versions").max_height(160.0).auto_shrink([false, true]).show(ui, |ui| {
                for &version in &versions.times {
                    let chosen = versions.shown.as_ref().is_some_and(|(shown, _)| *shown == version);
                    if ui.selectable_label(chosen, ago(time.saturating_sub(version))).clicked() {
                        let path = folder(&root, &versions.file).map(|folder| folder.join(version.to_string()));
                        versions.shown = path.and_then(|path| fs::read_to_string(path).ok()).map(|text| (version, text));
                    }
                }
            });
            if let Some((_, text)) = &versions.shown {
                ui.separator();
                egui::ScrollArea::both().id_salt("version_text").max_height(220.0).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(text.as_str()).monospace().size(12.0)).extend());
                });
            }
            ui.add_space(12.0);
            theme::dialog_buttons(ui, |ui| {
                if let Some((_, text)) = &versions.shown {
                    if theme::primary_button(ui, true, t!("Restore this version")).clicked() {
                        restore = Some(text.clone());
                    }
                }
                close = ui.button(t!("Close")).clicked();
            });
        });
        if close || response.should_close() || restore.is_some() {
            self.versions = None;
        }
        if let Some(text) = restore {
            if let Some(project) = self.project.as_mut() {
                // The text of now is kept too, so that nothing is lost.
                if let Some(folder) = active.and_then(|file| folder(&root, &file)) {
                    keep_in(&folder, &project.buffer, now(), true);
                }
                project.buffer = text;
                self.text_changed();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_versions_that_differ_and_are_apart() {
        let folder = project::unique_dir(&std::env::temp_dir(), "rustytex-history");
        keep_in(&folder, "one", 1000, false);
        keep_in(&folder, "one", 5000, false);
        keep_in(&folder, "two", 1100, false);
        assert_eq!(times(&folder), [1000]);
        keep_in(&folder, "two", 1100, true);
        keep_in(&folder, "three", 2000, false);
        assert_eq!(times(&folder), [2000, 1100, 1000]);
        for n in 0..60 {
            keep_in(&folder, &n.to_string(), 3000 + n, true);
        }
        assert_eq!(times(&folder).len(), MOST);
        let _ = fs::remove_dir_all(folder);
    }
}
