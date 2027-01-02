// Everything that menus, keys and the command palette can do.

use super::*;

#[derive(Clone)]
pub enum TopAction {
    NewProject,
    NewFile,
    OpenFolder,
    OpenProjectFolder,
    OpenRecent(PathBuf),
    OpenExample,
    CloseProject,
    ImportZip,
    ExportZip,
    Save,
    ExportPdf,
    About,
    CheckUpdates,
    Report,
    Quit,
    Compile,
    Palette,
    Find,
    Replace,
    FindInProject,
    CheckBeforeSubmitting,
    History,
    MakeSlides,
    ShowInPdf,
    Present,
    Focus,
    ToggleFiles,
    ToggleOutline,
    TogglePdf,
    ToggleThumbs,
    ToggleLog,
    ToggleLive,
    ToggleVisual,
    SwitchTheme,
    FontSize(f32),
    Spelling(Language),
    OpenFile(String),
    GoTo(String, usize),
    CloseTab,
    Tool(tools::Tool),
    Git,
    Clone,
    Share,
}

impl App {
    pub fn handle_action(&mut self, action: TopAction, ctx: &egui::Context) {
        match action {
            TopAction::NewProject => {
                self.dialog = Dialog::NewProject {
                    name: String::new(),
                    placement: crate::placement::PlacementPicker::new(&self.cfg, ""),
                    gallery: view::Gallery::new("article"),
                    error: None,
                    first: true,
                };
            }
            TopAction::NewFile => {
                if self.project.is_some() {
                    self.dialog = Dialog::NewFile { name: String::new(), error: None, first: true };
                } else {
                    self.handle_action(TopAction::NewProject, ctx);
                }
            }
            TopAction::OpenFolder => {
                let start = self
                    .project
                    .as_ref()
                    .map(|p| p.root.parent().map(|d| d.to_path_buf()).unwrap_or_else(|| p.root.clone()))
                    .unwrap_or_else(|| project::active_workspace(&self.cfg));
                if let Some(dir) = rfd::FileDialog::new().set_title(t!("Open LaTeX project folder")).set_directory(start).pick_folder() {
                    self.open_project(dir, ctx, true);
                }
            }
            TopAction::OpenProjectFolder => {
                if let Some(p) = &self.project {
                    if let Err(e) = store::show_folder(&p.root) {
                        self.toast(e, true);
                    }
                }
            }
            TopAction::OpenRecent(path) => {
                self.open_project(path, ctx, true);
            }
            TopAction::OpenExample => self.open_example(ctx),
            TopAction::CloseProject => self.close_project(),
            TopAction::ImportZip => {
                self.dialog = Dialog::ImportZip(ImportZipForm::new(&self.cfg, None));
            }
            TopAction::ExportZip => {
                let Some((root, name, start)) = self.project.as_ref().map(|p| {
                    (p.root.clone(), p.name(), p.root.parent().map(|d| d.to_path_buf()).unwrap_or_else(project::default_workspace))
                }) else {
                    self.toast(t!("No project open."), true);
                    return;
                };
                let default_name = format!("{name}.zip");
                if let Some(mut path) = rfd::FileDialog::new()
                    .set_title(t!("Export project as ZIP"))
                    .add_filter("ZIP archive", &["zip"])
                    .set_directory(&start)
                    .set_file_name(&default_name)
                    .save_file()
                {
                    if path.extension().is_none() {
                        path.set_extension("zip");
                    }
                    self.export_zip(root, path, ctx);
                }
            }
            TopAction::Save => {
                if self.project.is_some() && self.save_active() {
                    self.toast(t!("File saved"), false);
                }
            }
            TopAction::ExportPdf => self.export_pdf(),
            TopAction::About => self.show_about = true,
            TopAction::CheckUpdates => self.check_updates_manual(ctx),
            TopAction::Report => self.open_report(),
            TopAction::Compile => {
                self.start_compile(ctx);
            }
            TopAction::Palette => self.palette = Some(CommandPalette::new()),
            TopAction::Find => self.open_find(false, false),
            TopAction::Replace => self.open_find(true, false),
            TopAction::FindInProject => self.open_find(self.find.replacing, true),
            TopAction::CheckBeforeSubmitting => self.check_before_submitting(),
            TopAction::History => self.open_history(),
            TopAction::MakeSlides => self.make_slides(),
            TopAction::ShowInPdf => self.show_in_pdf(true),
            TopAction::Present => self.start_presentation(ctx),
            TopAction::Focus => {
                self.focus = !self.focus;
                if self.focus {
                    self.toast(t!("Press F11 or Esc to leave focus mode"), false);
                }
            }
            TopAction::ToggleFiles => self.show_files = !self.show_files,
            TopAction::ToggleOutline => self.show_outline = !self.show_outline,
            TopAction::TogglePdf => self.show_pdf = !self.show_pdf,
            TopAction::ToggleThumbs => self.show_thumbs = !self.show_thumbs,
            TopAction::ToggleLog => self.toggle_log(),
            TopAction::ToggleLive => {
                self.cfg.live_preview = !self.cfg.live_preview;
                save_config(&self.cfg);
            }
            TopAction::ToggleVisual => {
                self.cfg.visual = !self.cfg.visual;
                save_config(&self.cfg);
            }
            TopAction::SwitchTheme => self.switch_theme(),
            TopAction::FontSize(delta) => self.change_font_size(delta),
            TopAction::Spelling(language) => {
                self.cfg.spelling = language;
                save_config(&self.cfg);
            }
            TopAction::OpenFile(rel) => {
                self.select_file(&rel);
            }
            TopAction::GoTo(rel, line) => {
                if self.select_file(&rel) {
                    self.goto = Some(editor::Goto::Line(line));
                }
            }
            TopAction::CloseTab => match self.project.as_ref().and_then(|p| p.active.clone()) {
                Some(rel) => self.close_tab(&rel),
                None => self.close_project(),
            },
            TopAction::Tool(tool) => self.run_tool(tool, ctx),
            TopAction::Share => self.dialog = Dialog::Share(share::ShareForm::new(&self.cfg)),
            TopAction::Git => self.open_git(ctx),
            TopAction::Clone => self.dialog = Dialog::Clone(sync::CloneForm::new(&self.cfg)),
            TopAction::Quit => {
                save_config(&self.cfg);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    pub fn export_pdf(&mut self) {
        if self.drafted.is_some() {
            self.toast(t!("The rest of the document is still being compiled. Try again in a moment."), true);
            return;
        }
        let Some(pdf) = self.pdf.as_ref() else {
            self.toast(t!("Compile first to produce a PDF."), true);
            return;
        };
        let default_name = self.project.as_ref().map(|p| format!("{}.pdf", p.name())).unwrap_or_else(|| "document.pdf".into());
        let start = self.project.as_ref().map(|p| p.root.clone()).unwrap_or_else(project::default_workspace);
        if let Some(mut path) = rfd::FileDialog::new()
            .set_title(t!("Export PDF"))
            .add_filter("PDF document", &["pdf"])
            .set_directory(&start)
            .set_file_name(&default_name)
            .save_file()
        {
            if path.extension().is_none() {
                path.set_extension("pdf");
            }
            match store::write(&path, pdf.bytes.as_slice()) {
                Ok(()) => self.toast(t!("PDF saved to {path}", path = path.display()), false),
                Err(e) => self.toast(
                    t!(
                        "Could not save {name}: {reason}.",
                        name = path.file_name().unwrap_or_default().to_string_lossy(),
                        reason = store::reason(&e)
                    ),
                    true,
                ),
            }
        }
    }

    pub fn shortcuts(&mut self, ctx: &egui::Context) {
        if !matches!(self.dialog, Dialog::None) {
            return;
        }
        if self.palette.is_some() || self.presentation.is_some() {
            return;
        }
        use egui::{Key, Modifiers};
        let pressed = |modifiers, key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        let (ctrl, shift, none) = (Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT, Modifiers::NONE);
        if pressed(shift, Key::P) {
            self.handle_action(TopAction::Palette, ctx);
        }
        if pressed(ctrl, Key::O) {
            self.handle_action(TopAction::OpenFolder, ctx);
        }
        if pressed(ctrl, Key::N) {
            self.handle_action(TopAction::NewFile, ctx);
        }
        // The rest needs an open project.
        if self.project.is_none() {
            return;
        }
        // Keys with Shift come first, because Ctrl+F would also accept Ctrl+Shift+F.
        for (modifiers, key, action) in [
            (shift, Key::F, TopAction::FindInProject),
            (ctrl, Key::F, TopAction::Find),
            (ctrl, Key::H, TopAction::Replace),
            (ctrl, Key::J, TopAction::ShowInPdf),
            (ctrl, Key::S, TopAction::Save),
            (ctrl, Key::W, TopAction::CloseTab),
            (shift, Key::E, TopAction::ToggleFiles),
            (ctrl, Key::E, TopAction::ExportPdf),
            (ctrl, Key::B, TopAction::Tool(Tool::Style("textbf"))),
            (ctrl, Key::I, TopAction::Tool(Tool::Style("emph"))),
            (shift, Key::M, TopAction::Tool(Tool::Formula { display: true })),
            (ctrl, Key::M, TopAction::Tool(Tool::Formula { display: false })),
            (ctrl, Key::L, TopAction::ToggleLog),
            (ctrl, Key::Enter, TopAction::Compile),
            (none, Key::F5, TopAction::Present),
            (none, Key::F11, TopAction::Focus),
        ] {
            if pressed(modifiers, key) {
                self.handle_action(action, ctx);
            }
        }
        if let Some(name) = self.project.as_ref().and_then(|p| p.active.clone()).filter(|_| self.share.is_some()) {
            if ctx.memory(|m| m.has_focus(editor::editor_id(&name))) {
                if pressed(shift, Key::Z) || pressed(ctrl, Key::Y) {
                    self.undo_shared(ctx, true);
                }
                if pressed(ctrl, Key::Z) {
                    self.undo_shared(ctx, false);
                }
            }
        }
        if pressed(shift, Key::Tab) {
            self.next_tab(-1);
        }
        if pressed(ctrl, Key::Tab) {
            self.next_tab(1);
        }
        if self.focus && !self.find.open && self.completion.is_none() && pressed(none, Key::Escape) {
            self.focus = false;
        }
        // Pick up files added or removed by other programs.
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)))) {
            self.reload_from_disk();
            self.git.refresh = true;
        }
    }
}
