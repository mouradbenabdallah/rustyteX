// The window for saving a project to GitHub and getting changes from it.

use std::sync::mpsc::{self, Receiver};

use eframe::egui::{self, vec2, Margin, RichText, Sense, Stroke};

use super::*;
use crate::git::{self, State, Status};
use crate::theme::{icon, icon_font, primary_button, semibold};

#[derive(Default)]
pub struct GitPanel {
    state: Option<State>,
    /// Look at the folder again, because files may have changed.
    pub refresh: bool,
    looking: Option<Receiver<State>>,
    /// When the window last checked whether Git was installed in the meantime.
    looked: Option<Instant>,
    working: Option<Receiver<Result<&'static str, String>>>,
    /// What is happening right now.
    step: &'static str,
    error: Option<String>,
    message: String,
    address: String,
    name: String,
    email: String,
    /// Git does not know the user yet, so ask before committing.
    ask_identity: bool,
}

pub struct CloneForm {
    address: String,
    location: String,
    error: Option<String>,
    working: Option<Receiver<Result<PathBuf, String>>>,
    first: bool,
    git: bool,
    looked: Instant,
    installing: Option<Receiver<Result<(), String>>>,
}

impl CloneForm {
    pub fn new() -> Self {
        let location = project::default_workspace().display().to_string();
        Self {
            address: String::new(),
            location,
            error: None,
            working: None,
            first: true,
            git: git::installed(),
            looked: Instant::now(),
            installing: None,
        }
    }
}

fn labeled(ui: &mut egui::Ui, label: &str, hint: &str, text: &mut String) -> egui::Response {
    let name = ui.label(RichText::new(label).weak()).id;
    let edit = egui::TextEdit::singleline(text).hint_text(hint).desired_width(f32::INFINITY);
    let response = ui.add(edit).labelled_by(name);
    ui.add_space(6.0);
    response
}

/// Explains how to get Git. Returns whether the user wants to install it from here.
fn get_git(ui: &mut egui::Ui, idle: bool) -> bool {
    ui.label(t!("Syncing with GitHub needs the free program Git, which is not installed yet."));
    ui.add_space(10.0);
    if packages::has_system() {
        let install = primary_button(ui, idle, t!("Install Git")).clicked();
        ui.add_space(6.0);
        ui.label(RichText::new(t!("Your system may ask for your password.")).weak());
        return install;
    }
    if cfg!(windows) {
        if primary_button(ui, true, t!("Download Git")).clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab("https://git-scm.com/download/win"));
        }
        ui.add_space(6.0);
        ui.label(
            RichText::new(t!("Run the installer and keep its suggested settings. This window continues by itself afterwards.")).weak(),
        );
    } else {
        ui.label(t!("Install it with the package manager of your system. This window continues by itself afterwards."));
    }
    false
}

impl App {
    /// Reads files again that another program or git changed.
    pub fn reload_from_disk(&mut self) {
        self.pictures.look_again();
        self.small_pictures.look_again();
        if self.tools.images.look_again() {
            self.tools.visual.generation += 1;
        }
        let Some(project) = self.project.as_mut() else {
            return;
        };
        if let Some(rel) = project.active.clone().filter(|_| !project.dirty()) {
            if let Ok(text) = fs::read_to_string(project.root.join(&rel)) {
                if text != project.saved {
                    project.buffer = text.clone();
                    project.saved = text;
                    self.revision += 1;
                    self.recompile = self.cfg.live_preview;
                }
            }
        }
        project.refresh();
    }

    pub fn open_git(&mut self, ctx: &egui::Context) {
        if self.project.is_none() || !self.save_active() {
            return;
        }
        self.git.error = None;
        self.git.refresh = true;
        self.dialog = Dialog::Git;
        // Ask the server too, so the window can say whether there is something to pull.
        if matches!(&self.git.state, Some(State::Ready(s)) if s.remote.is_some()) {
            self.git_work(ctx, t!("Checking GitHub…"), |folder| git::fetch(folder).map(|_| ""));
        }
    }

    /// Runs git in the background, so the window stays responsive.
    fn git_work(
        &mut self,
        ctx: &egui::Context,
        step: &'static str,
        work: impl FnOnce(&Path) -> Result<&'static str, String> + Send + 'static,
    ) {
        let Some(folder) = self.project.as_ref().map(|p| p.root.clone()).filter(|_| self.git.working.is_none()) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.git.step = step;
        self.git.error = None;
        self.git.working = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(work(&folder));
            ctx.request_repaint();
        });
    }

    pub fn update_git(&mut self, ctx: &egui::Context) {
        let Some(folder) = self.project.as_ref().map(|p| p.root.clone()) else {
            return;
        };
        if let Some(result) = self.git.working.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.git.working = None;
            self.git.refresh = true;
            match result {
                Ok(done) => {
                    if !done.is_empty() {
                        self.toast(done, false);
                    }
                }
                Err(e) => self.git.error = Some(e),
            }
            self.reload_from_disk();
        }
        if let Some(state) = self.git.looking.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.git.looking = None;
            self.git.state = Some(state);
        }
        // Tests set the state themselves.
        if self.git.refresh && self.git.looking.is_none() && self.git.working.is_none() && !cfg!(test) {
            self.git.refresh = false;
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(git::state(&folder));
                ctx.request_repaint();
            });
            self.git.looking = Some(rx);
        }
    }

    /// The button in the top bar, with a dot while there is something to commit, push or pull.
    pub fn git_button(&mut self, ui: &mut egui::Ui) -> bool {
        let status = match &self.git.state {
            Some(State::Ready(status)) => Some(status),
            _ => None,
        };
        let label = match status {
            Some(s) if !s.changes.is_empty() => {
                tn!("GitHub: {count} file not committed", "GitHub: {count} files not committed", s.changes.len())
            }
            Some(s) if s.behind > 0 => t!("GitHub: there are new changes to pull").to_owned(),
            Some(s) if s.ahead > 0 => tn!("GitHub: {count} commit not pushed", "GitHub: {count} commits not pushed", s.ahead),
            Some(_) => t!("GitHub: everything is saved").to_owned(),
            None => t!("Sync with GitHub").to_owned(),
        };
        let news = status.is_some_and(|s| !s.changes.is_empty() || s.behind > 0 || s.ahead > 0);
        let response = theme::icon_button(ui, icon::BRANCH, &label, true);
        let shown = ui.ctx().animate_bool_responsive(response.id.with("news"), news);
        ui.painter().circle_filled(response.rect.right_top() + vec2(-6.0, 6.0), 3.0 * shown, theme::ACCENT);
        response.clicked()
    }

    /// Returns whether the window should stay open.
    pub fn git_dialog(&mut self, ctx: &egui::Context) -> bool {
        let mut close = false;
        let state = self.git.state.clone();
        let response = theme::dialog(ctx, "Git").show(ctx, |ui| {
            theme::dialog_title(ui, "GitHub", 460.0);
            match state {
                None => {
                    ui.add(egui::Spinner::new().size(16.0));
                }
                Some(State::NoGit) => {
                    let idle = self.git.working.is_none();
                    if get_git(ui, idle) {
                        self.git_work(ui.ctx(), t!("Installing Git…"), |_| packages::install_git().map(|_| t!("Git is installed")));
                    }
                    // Continue by itself once Git is there.
                    if idle && self.git.looked.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
                        self.git.looked = Some(Instant::now());
                        self.git.refresh = true;
                    }
                    ui.ctx().request_repaint_after(Duration::from_secs(2));
                }
                Some(State::Unsafe(reason)) => {
                    ui.label(reason);
                }
                Some(State::NoRepository) => self.connect_form(ui, true),
                Some(State::Ready(status)) => self.git_status(ui, &status),
            }
            if let Some(error) = &self.git.error {
                ui.add_space(10.0);
                egui::ScrollArea::vertical().id_salt("git_error").max_height(120.0).show(ui, |ui| {
                    ui.label(RichText::new(error).color(ui.visuals().error_fg_color));
                });
            }
            ui.add_space(14.0);
            theme::dialog_buttons(ui, |ui| {
                close = ui.button(t!("Close")).clicked();
                if self.git.working.is_some() {
                    ui.label(RichText::new(self.git.step).weak());
                    ui.add(egui::Spinner::new().size(14.0));
                }
            });
        });
        !close && !response.should_close()
    }

    /// Asks for the address of an empty repository.
    fn connect_form(&mut self, ui: &mut egui::Ui, new: bool) {
        let idle = self.git.working.is_none();
        ui.label(t!("Keep this project on GitHub to have a backup and to work on it with others."));
        ui.add_space(12.0);
        ui.label(semibold(t!("1. Create an empty repository")));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(t!("Open"));
            ui.hyperlink_to("github.com/new", "https://github.com/new");
            ui.label(t!("and choose Private if only you should see it."));
        });
        ui.add_space(10.0);
        ui.label(semibold(t!("2. Paste its address here")));
        ui.add_space(2.0);
        labeled(ui, t!("Address"), "https://github.com/name/project", &mut self.git.address);
        if let Some(project) = self.project.as_ref() {
            let what = t!("Everything in the folder {folder} is uploaded.", folder = project::short_path(&project.root));
            ui.label(RichText::new(what).weak());
        }
        let identified = self.identity_fields(ui);
        ui.horizontal(|ui| {
            if primary_button(ui, idle && identified, t!("Connect and upload")).clicked() {
                match git::check_address(&self.git.address) {
                    Err(e) => self.git.error = Some(e),
                    Ok(address) => self.git_commit(ui.ctx(), t!("Uploading…"), new, Some(address), true, t!("First version").into()),
                }
            }
            if new && ui.add_enabled(idle && identified, egui::Button::new(t!("Only on this computer"))).clicked() {
                self.git_commit(ui.ctx(), t!("Saving…"), true, None, false, t!("First version").into());
            }
        });
    }

    /// Fields for name and email, if git needs them. Returns whether it is fine to commit.
    fn identity_fields(&mut self, ui: &mut egui::Ui) -> bool {
        if !self.git.ask_identity {
            return true;
        }
        ui.add_space(4.0);
        ui.label(RichText::new(t!("Git writes your name and email into every version you save.")).weak());
        ui.add_space(4.0);
        labeled(ui, t!("Your name"), "", &mut self.git.name);
        labeled(ui, t!("Your email"), "", &mut self.git.email);
        !self.git.name.trim().is_empty() && self.git.email.contains('@')
    }

    fn git_commit(&mut self, ctx: &egui::Context, step: &'static str, init: bool, address: Option<String>, push: bool, message: String) {
        if !self.save_active() {
            return;
        }
        let Some(folder) = self.project.as_ref().map(|p| p.root.clone()) else {
            return;
        };
        if !self.git.ask_identity && !git::has_identity(&folder) {
            self.git.ask_identity = true;
            self.git.error = None;
            return;
        }
        let identity = self.git.ask_identity.then(|| (self.git.name.clone(), self.git.email.clone()));
        self.git.message.clear();
        self.git_work(ctx, step, move |folder| {
            if init {
                git::init(folder)?;
            }
            if let Some((name, email)) = identity {
                git::set_identity(folder, &name, &email)?;
            }
            if let Some(address) = address {
                git::set_remote(folder, &address)?;
            }
            let clean = matches!(git::state(folder), State::Ready(s) if s.changes.is_empty() && !s.merging);
            if !clean {
                git::commit(folder, &message)?;
            }
            if push {
                git::push(folder)?;
                return Ok(t!("Pushed to GitHub"));
            }
            Ok(t!("Changes committed"))
        });
    }

    fn git_status(&mut self, ui: &mut egui::Ui, status: &Status) {
        let p = &self.colors();
        let idle = self.git.working.is_none();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(icon::BRANCH).font(icon_font(15.0)).color(p.muted));
            ui.label(semibold(&status.branch));
            if let Some(remote) = &status.remote {
                let shown = remote.trim_start_matches("https://").trim_end_matches(".git");
                if remote.starts_with("https://") {
                    ui.hyperlink_to(shown, remote);
                } else {
                    ui.label(RichText::new(shown).color(p.muted));
                }
            }
        });
        let server = match (status.ahead, status.behind) {
            _ if status.remote.is_none() => t!("Saved only on this computer.").to_owned(),
            _ if !status.published => t!("This branch is not on GitHub yet.").to_owned(),
            (0, 0) => t!("Up to date with GitHub.").to_owned(),
            (own, 0) => tn!("{count} commit not pushed yet.", "{count} commits not pushed yet.", own),
            (0, new) => tn!("{count} new commit to pull from GitHub.", "{count} new commits to pull from GitHub.", new),
            (own, new) => {
                let new = tn!("{count} new commit to pull from GitHub.", "{count} new commits to pull from GitHub.", new);
                format!("{new} {}", tn!("{count} commit not pushed yet.", "{count} commits not pushed yet.", own))
            }
        };
        ui.label(RichText::new(server).color(p.muted));
        ui.add_space(10.0);

        if status.changes.is_empty() {
            ui.label(t!("No changes since the last commit."));
        } else {
            ui.label(semibold(tn!("{count} file changed", "{count} files changed", status.changes.len())));
            ui.add_space(4.0);
            let frame = egui::Frame::new().stroke(Stroke::new(1.0, p.border)).corner_radius(4.0).inner_margin(Margin::symmetric(10, 6));
            frame.show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("git_changes").max_height(150.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for change in &status.changes {
                        ui.horizontal(|ui| {
                            let color = if change.kind == "Conflict" { p.error } else { p.muted };
                            let (rect, _) = ui.allocate_exact_size(vec2(62.0, 18.0), Sense::hover());
                            ui.painter().text(
                                rect.left_center(),
                                egui::Align2::LEFT_CENTER,
                                lang::text(change.kind),
                                egui::FontId::proportional(12.0),
                                color,
                            );
                            ui.add(egui::Label::new(&change.path).truncate());
                        });
                    }
                });
            });
            ui.add_space(10.0);
            labeled(ui, t!("What did you change?"), t!("For example: rewrite the introduction"), &mut self.git.message);
        }
        let identified = self.identity_fields(ui);
        let message = self.git.message.trim().to_owned();
        let conflict = status.changes.iter().any(|c| c.kind == "Conflict") && self.has_conflict_marks(status);
        let ready = idle && identified && !message.is_empty() && !conflict;
        ui.horizontal(|ui| {
            let remote = status.remote.is_some();
            if !status.changes.is_empty() {
                if remote && primary_button(ui, ready, t!("Commit and push")).clicked() {
                    self.git_commit(ui.ctx(), t!("Pushing…"), false, None, true, message.clone());
                }
                if ui.add_enabled(ready, egui::Button::new(t!("Commit"))).clicked() {
                    self.git_commit(ui.ctx(), t!("Saving…"), false, None, false, message.clone());
                }
            } else if remote && (status.ahead > 0 || !status.published) && primary_button(ui, idle, t!("Push")).clicked() {
                self.git_work(ui.ctx(), t!("Pushing…"), |folder| git::push(folder).map(|_| t!("Pushed to GitHub")));
            }
            if status.merging {
                if ui.add_enabled(idle, egui::Button::new(t!("Cancel pull"))).clicked() {
                    self.git_work(ui.ctx(), t!("Cancelling…"), |folder| git::cancel_merge(folder).map(|_| t!("Pull cancelled")));
                }
            } else if remote && ui.add_enabled(idle, egui::Button::new(t!("Pull"))).clicked() {
                self.git_work(ui.ctx(), t!("Pulling…"), |folder| git::pull(folder).map(|_| t!("Up to date with GitHub")));
            }
        });
        if conflict {
            ui.add_space(8.0);
            let help =
                "Open the files marked as conflict. Keep the right version between the lines <<<<<<< and >>>>>>>, and delete those lines.";
            ui.label(RichText::new(help).color(p.muted));
        }
        if status.remote.is_none() {
            ui.add_space(14.0);
            ui.separator();
            ui.add_space(8.0);
            self.connect_form(ui, false);
        }
    }

    /// Whether a file still contains the marks that git puts around conflicts.
    fn has_conflict_marks(&self, status: &Status) -> bool {
        let Some(project) = self.project.as_ref() else {
            return false;
        };
        let conflicts = status.changes.iter().filter(|c| c.kind == "Conflict");
        conflicts.filter_map(|c| fs::read_to_string(project.root.join(&c.path)).ok()).any(|t| t.lines().any(|l| l.starts_with("<<<<<<< ")))
    }

    /// Returns whether the window should stay open.
    pub fn clone_dialog(&mut self, ctx: &egui::Context, form: &mut CloneForm) -> bool {
        if let Some(result) = form.working.as_ref().and_then(|rx| rx.try_recv().ok()) {
            form.working = None;
            match result {
                Ok(folder) => {
                    self.open_project(folder, ctx, true);
                    return false;
                }
                Err(e) => form.error = Some(e),
            }
        }
        let mut close = false;
        let mut start = false;
        if !form.git {
            return self.clone_without_git(ctx, form);
        }
        theme::dialog(ctx, "Clone").show(ctx, |ui| {
            theme::dialog_title(ui, t!("Clone from GitHub"), 460.0);
            let address = labeled(ui, t!("Address"), "https://github.com/name/project", &mut form.address);
            if std::mem::take(&mut form.first) {
                address.request_focus();
            }
            start = address.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            labeled(ui, t!("Folder for the copy"), "", &mut form.location);
            if let Some(error) = &form.error {
                ui.label(RichText::new(error).color(ui.visuals().error_fg_color));
            }
            ui.add_space(10.0);
            theme::dialog_buttons(ui, |ui| {
                let idle = form.working.is_none();
                start |= primary_button(ui, idle, t!("Clone")).clicked();
                close = ui.button(t!("Cancel")).clicked();
                if !idle {
                    ui.label(RichText::new(t!("Downloading…")).weak());
                    ui.add(egui::Spinner::new().size(14.0));
                }
            });
        });
        if start && form.working.is_none() {
            form.error = None;
            match git::check_address(&form.address) {
                Err(e) => form.error = Some(e),
                Ok(address) => {
                    let folder = PathBuf::from(form.location.trim()).join(git::name_of(&address));
                    if folder.exists() {
                        form.error = Some(t!("This folder already exists: {folder}", folder = folder.display()));
                        return true;
                    }
                    let (tx, rx) = mpsc::channel();
                    let ctx = ctx.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(git::clone(&address, &folder).map(|_| folder));
                        ctx.request_repaint();
                    });
                    form.working = Some(rx);
                }
            }
        }
        !close
    }

    /// Shown instead of the form until Git is installed.
    fn clone_without_git(&mut self, ctx: &egui::Context, form: &mut CloneForm) -> bool {
        if let Some(result) = form.installing.as_ref().and_then(|rx| rx.try_recv().ok()) {
            form.installing = None;
            form.error = result.err();
        }
        if form.installing.is_none() && form.looked.elapsed() > Duration::from_secs(2) {
            form.looked = Instant::now();
            form.git = git::installed();
        }
        ctx.request_repaint_after(Duration::from_secs(2));
        let mut close = false;
        theme::dialog(ctx, "Clone").show(ctx, |ui| {
            theme::dialog_title(ui, t!("Clone from GitHub"), 460.0);
            if get_git(ui, form.installing.is_none()) {
                let (tx, rx) = mpsc::channel();
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let _ = tx.send(packages::install_git());
                    ctx.request_repaint();
                });
                form.error = None;
                form.installing = Some(rx);
            }
            if let Some(error) = &form.error {
                ui.label(RichText::new(error).color(ui.visuals().error_fg_color));
            }
            ui.add_space(14.0);
            theme::dialog_buttons(ui, |ui| close = ui.button(t!("Cancel")).clicked());
        });
        !close
    }

    #[cfg(test)]
    pub fn look_at_git(&mut self) {
        self.git.state = self.project.as_ref().map(|p| git::state(&p.root));
    }
}
