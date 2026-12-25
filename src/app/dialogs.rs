// The windows that ask for something, such as the name of a new project.

use super::*;

pub enum Dialog {
    None,
    NewProject {
        name: String,
        location: String,
        gallery: view::Gallery,
        error: Option<String>,
        first: bool,
    },
    NewFile {
        name: String,
        error: Option<String>,
        first: bool,
    },
    Table(tools::TableEditor),
    Git,
    Clone(sync::CloneForm),
    Share(share::ShareForm),
    /// Confirms replacing in all files.
    ReplaceAll,
    /// The text of a report, which the user can change.
    Report(String),
}

impl App {
    pub fn dialogs(&mut self, ctx: &egui::Context) {
        let mut dlg = std::mem::replace(&mut self.dialog, Dialog::None);
        match &mut dlg {
            Dialog::None => {}
            Dialog::Table(editor) => {
                if self.table_dialog(ctx, editor) {
                    self.dialog = dlg;
                }
            }
            Dialog::Git => {
                if self.git_dialog(ctx) {
                    self.dialog = Dialog::Git;
                }
            }
            Dialog::Share(form) => {
                if self.share_dialog(ctx, form) {
                    self.dialog = dlg;
                }
            }
            Dialog::Clone(form) => {
                if self.clone_dialog(ctx, form) {
                    self.dialog = dlg;
                }
            }
            Dialog::Report(text) => {
                if self.report_dialog(ctx, text) {
                    self.dialog = Dialog::Report(std::mem::take(text));
                }
            }
            Dialog::ReplaceAll => {
                let files = self.find.hits.iter().map(|h| &h.file).collect::<HashSet<_>>().len();
                let mut replace = false;
                let mut keep = true;
                let response = theme::dialog(ctx, "Replace").show(ctx, |ui| {
                    theme::dialog_title(ui, t!("Replace in all files?"), 400.0);
                    let (query, with) = (&self.find.query, &self.find.with);
                    ui.label(t!("\"{query}\" becomes \"{with}\" in {files} files. This cannot be undone.", query, with, files));
                    ui.add_space(14.0);
                    theme::dialog_buttons(ui, |ui| {
                        replace = theme::primary_button(ui, true, t!("Replace all")).clicked();
                        keep = !ui.button(t!("Cancel")).clicked();
                    });
                });
                if replace {
                    self.replace_in_project();
                } else if keep && !response.should_close() {
                    self.dialog = Dialog::ReplaceAll;
                }
            }
            Dialog::NewProject { name, location, gallery, error, first } => {
                let mut keep = true;
                let mut create = false;
                theme::dialog(ctx, "New project").show(ctx, |ui| {
                    let screen = ctx.content_rect().size();
                    theme::dialog_title(ui, t!("New project"), (screen.x - 80.0).min(700.0));
                    if let Err(e) = gallery.show(ui, (screen.y - 380.0).clamp(150.0, 380.0)) {
                        *error = Some(e);
                    }
                    ui.add_space(10.0);
                    let label = ui.label(RichText::new(t!("Project name")).weak()).id;
                    let resp =
                        ui.add(egui::TextEdit::singleline(name).hint_text(t!("My thesis")).desired_width(f32::INFINITY)).labelled_by(label);
                    if *first {
                        resp.request_focus();
                        *first = false;
                    }
                    ui.add_space(8.0);
                    let label = ui.label(RichText::new(t!("Location")).weak()).id;
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(location).desired_width(ui.available_width() - 90.0)).labelled_by(label);
                        if ui.button(t!("Browse…")).clicked() {
                            let start = PathBuf::from(location.trim());
                            if let Some(dir) = rfd::FileDialog::new()
                                .set_title(t!("Choose parent folder"))
                                .set_directory(if start.is_dir() { start } else { project::default_workspace() })
                                .pick_folder()
                            {
                                *location = dir.display().to_string();
                            }
                        }
                    });
                    if let Some(err) = error {
                        ui.add_space(8.0);
                        ui.label(RichText::new(err.as_str()).color(ui.visuals().error_fg_color));
                    }
                    ui.add_space(14.0);
                    let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
                    theme::dialog_buttons(ui, |ui| {
                        create = theme::primary_button(ui, true, t!("Create project")).clicked() || enter;
                        keep = !(ui.button(t!("Cancel")).clicked() || escape);
                    });
                });
                if create {
                    let parent = PathBuf::from(location.trim());
                    match create_project(&parent, name, gallery.chosen()) {
                        Ok(dir) => {
                            keep = false;
                            self.open_project(dir, ctx, true);
                        }
                        Err(e) => *error = Some(e),
                    }
                }
                if keep {
                    self.dialog = dlg;
                }
            }
            Dialog::NewFile { name, error, first } => {
                let mut keep = true;
                let mut create = false;
                theme::dialog(ctx, "New file").show(ctx, |ui| {
                    theme::dialog_title(ui, t!("New file"), 420.0);
                    let label = ui.label(RichText::new(t!("Name, with a folder if needed")).weak()).id;
                    let resp =
                        ui.add(egui::TextEdit::singleline(name).hint_text("chapter1.tex").desired_width(f32::INFINITY)).labelled_by(label);
                    if *first {
                        resp.request_focus();
                        *first = false;
                    }
                    if let Some(err) = error {
                        ui.add_space(8.0);
                        ui.label(RichText::new(err.as_str()).color(ui.visuals().error_fg_color));
                    }
                    ui.add_space(14.0);
                    let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
                    theme::dialog_buttons(ui, |ui| {
                        create = theme::primary_button(ui, true, t!("Create file")).clicked() || enter;
                        keep = !(ui.button(t!("Cancel")).clicked() || escape);
                    });
                });
                if create {
                    let rel = name.trim().replace('\\', "/");
                    let valid = !rel.is_empty()
                        && !rel.starts_with('/')
                        && !rel.contains(':')
                        && rel.split('/').all(|part| !part.is_empty() && part != "." && part != "..");
                    if !valid {
                        *error = Some(t!("Enter a valid relative path such as chapter1.tex or sections/intro.tex.").into());
                    } else if let Some(problem) = rel.split('/').find_map(project::wrong_name) {
                        *error = Some(problem);
                    } else if !is_text(&rel) {
                        *error = Some(t!("Use a text/LaTeX extension: .tex, .bib, .sty, .cls, .txt or .md.").into());
                    } else if let Some(p) = self.project.as_ref() {
                        let path = p.root.join(&rel);
                        if path.exists() {
                            *error = Some(t!("A file with this name already exists.").into());
                        } else {
                            let res = path.parent().map(fs::create_dir_all).transpose().and_then(|_| fs::write(&path, b""));
                            match res {
                                Ok(()) => {
                                    keep = false;
                                    let rel2 = rel.clone();
                                    if let Some(p) = self.project.as_mut() {
                                        p.refresh();
                                    }
                                    self.select_file(&rel2);
                                }
                                Err(e) => *error = Some(t!("Could not create the file: {reason}.", reason = store::reason(&e))),
                            }
                        }
                    }
                }
                if keep {
                    self.dialog = dlg;
                }
            }
        }
    }

    pub fn about_window(&mut self, ctx: &egui::Context) {
        if !self.show_about {
            return;
        }
        let mut close = false;
        let response = theme::dialog(ctx, "About").show(ctx, |ui| {
            theme::dialog_title(ui, "rustyteX", 380.0);
            ui.label(t!("Version {version}", version = env!("CARGO_PKG_VERSION")));
            ui.label(t!("An offline LaTeX reader and editor for Windows and Fedora."));
            ui.hyperlink_to(t!("Project page"), env!("CARGO_PKG_REPOSITORY"));
            ui.add_space(8.0);
            if ui.checkbox(&mut self.cfg.check_updates, t!("Check for updates at startup")).changed() {
                save_config(&self.cfg);
            }
            ui.add_space(8.0);
            ui.separator();
            if let Some(bin) = &self.texbin {
                ui.label(self.tex_version.get().map_or(t!("Looking for the version…"), String::as_str));
                ui.label(RichText::new(bin.display().to_string()).weak());
            } else {
                ui.label(t!("TeX is not installed."));
                ui.label(RichText::new(no_tex_help()).weak());
            }
            ui.add_space(12.0);
            theme::dialog_buttons(ui, |ui| close = ui.button(t!("Close")).clicked());
        });
        if close || response.should_close() {
            self.show_about = false;
        }
    }
}
