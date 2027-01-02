// The main window: menus, file tree, editor, PDF preview, problems and status bar.

mod files;
mod problems;
#[cfg(test)]
mod tests;
mod welcome;

pub use files::LONG_LIST;
pub use welcome::Gallery;

use std::time::Duration;

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, CornerRadius, FontId, Frame, Id, Layout, Margin, Order, Rect, RichText, Sense, Stroke,
};

use super::*;
use crate::spell::Language;
use crate::theme::{self, icon, icon_button, icon_font, primary_button, semibold, Palette, ACCENT};

pub const BAR_HEIGHT: f32 = 35.0;

const ROW_HEIGHT: f32 = 24.0;

pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

pub fn shortcut_label(shortcut: &str) -> String {
    if cfg!(target_os = "macos") {
        shortcut.replace("Ctrl+Shift+", "⇧⌘").replace("Ctrl+", "⌘")
    } else {
        shortcut.to_owned()
    }
}

pub fn menu_item(ui: &mut egui::Ui, text: &str, shortcut: &str) -> bool {
    let clicked = ui.add(egui::Button::new(text).shortcut_text(shortcut_label(shortcut))).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// Draws a picture as large as it fits, but not larger than it is. Returns its size in pixels.
pub fn picture_in(ui: &mut egui::Ui, p: &Palette, shown: crate::math::Shown, space: egui::Vec2) -> Option<egui::Vec2> {
    match shown {
        crate::math::Shown::Ready { texture, size, .. } => {
            let scale = (space.x / size.x).min(space.y / size.y).min(1.0);
            let (rect, _) = ui.allocate_exact_size(size * scale, Sense::hover());
            // Printed on paper, so transparent parts are white.
            ui.painter().rect_filled(rect, 0.0, egui::Color32::WHITE);
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(texture.id(), rect, whole, egui::Color32::WHITE);
            Some(size)
        }
        crate::math::Shown::Waiting => {
            ui.add(egui::Spinner::new().size(18.0));
            None
        }
        crate::math::Shown::Failed(message) => {
            ui.label(RichText::new(message).color(p.muted));
            None
        }
    }
}

impl App {
    pub fn colors(&self) -> Palette {
        theme::blend(self.darkness)
    }

    /// Moves the colors a step closer to the chosen theme.
    pub fn animate_theme(&mut self, ctx: &egui::Context) {
        let id = Id::unique("theme");
        let darkness = ctx.animate_bool_with_time_and_easing(id, self.cfg.dark, 0.5, |t| 0.5 - 0.5 * (t * std::f32::consts::PI).cos());
        if darkness != self.darkness {
            self.darkness = darkness;
            theme::apply(ctx, darkness);
        }
    }

    pub fn switch_theme(&mut self) {
        self.cfg.dark = !self.cfg.dark;
        save_config(&self.cfg);
    }

    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.presentation.is_some() {
            self.present(ui, ctx);
            return;
        }
        self.top_bar(ui, ctx);
        self.update_banner(ui);
        if self.project.is_none() {
            self.welcome(ui, ctx);
            self.show_toast(ctx);
            return;
        }
        self.status_bar(ui);
        self.file_panel(ui, ctx);
        self.pdf_panel(ui);
        self.bottom_panel(ui);
        self.editor(ui);
        self.show_toast(ctx);
    }

    pub fn top_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = &self.colors();
        let mut action = None;
        let mut compile = false;
        let frame = Frame::new().fill(p.chrome).inner_margin(Margin::symmetric(8, 0));
        let mut shown = !self.focus;
        egui::Panel::top("top_bar").exact_size(38.0).frame(frame).show_collapsible(ui, &mut shown, |ui| {
            let center = ui.max_rect().center();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(4.0);
                let busy = self.compile_rx.is_some();
                // Compiling after typing should not make the button flicker.
                let waiting = busy && !self.quiet;
                let text = if waiting { t!("Compiling…") } else { t!("Recompile") };
                if self.project.is_some() {
                    compile = primary_button(ui, !waiting, text).on_hover_text(shortcut_label("Ctrl+Enter")).clicked();
                }
                if theme::theme_switch(ui, self.cfg.dark, self.darkness).clicked() {
                    self.switch_theme();
                }
                if self.project.is_some() && self.people_button(ui) {
                    action = Some(TopAction::Share);
                }
                if self.project.is_some() && self.git_button(ui) {
                    action = Some(TopAction::Git);
                }
                if busy {
                    ui.add(egui::Spinner::new().size(14.0).color(p.muted));
                }
                let buttons = ui.max_rect().right().min(ui.cursor().right());
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if cfg!(target_os = "macos") {
                        // Leave room for the macOS window traffic lights in the unified titlebar.
                        ui.add_space(70.0);
                    }
                    let mut menus = ui.cursor().left();
                    if !cfg!(target_os = "macos") {
                        egui::MenuBar::new().ui(ui, |ui| {
                            ui.menu_button(t!("File"), |ui| {
                                ui.set_min_width(250.0);
                                let open = self.project.is_some();
                                if menu_item(ui, t!("New project…"), "") {
                                    action = Some(TopAction::NewProject);
                                }
                                if open && menu_item(ui, t!("New file…"), "Ctrl+N") {
                                    action = Some(TopAction::NewFile);
                                }
                                ui.separator();
                                if menu_item(ui, t!("Open folder…"), "Ctrl+O") {
                                    action = Some(TopAction::OpenFolder);
                                }
                                if !self.cfg.recent.is_empty() {
                                    ui.menu_button(t!("Open recent"), |ui| {
                                        ui.set_min_width(240.0);
                                        for path in &self.cfg.recent {
                                            let label = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
                                            if ui.button(label).on_hover_text(path.display().to_string()).clicked() {
                                                action = Some(TopAction::OpenRecent(path.clone()));
                                                ui.close();
                                            }
                                        }
                                    });
                                }
                                if menu_item(ui, t!("Import ZIP…"), "") {
                                    action = Some(TopAction::ImportZip);
                                }
                                if menu_item(ui, t!("Clone Git repository…"), "") {
                                    action = Some(TopAction::Clone);
                                }
                                ui.separator();
                                if open && menu_item(ui, t!("Open project folder"), "") {
                                    action = Some(TopAction::OpenProjectFolder);
                                }
                                if open && menu_item(ui, t!("Save"), "Ctrl+S") {
                                    action = Some(TopAction::Save);
                                }
                                if open && menu_item(ui, t!("Export PDF…"), "Ctrl+E") {
                                    action = Some(TopAction::ExportPdf);
                                }
                                if open && menu_item(ui, t!("Work together…"), "") {
                                    action = Some(TopAction::Share);
                                }
                                let sync_label = match self.git_host() {
                                    git::Host::GitHub => t!("Sync with GitHub…"),
                                    git::Host::GitLab => t!("Sync with GitLab…"),
                                    git::Host::Overleaf => t!("Sync with Overleaf…"),
                                    git::Host::Generic => t!("Sync with Git…"),
                                };
                                if open && menu_item(ui, sync_label, "") {
                                    action = Some(TopAction::Git);
                                }
                                if open && menu_item(ui, t!("Export project as ZIP…"), "") {
                                    action = Some(TopAction::ExportZip);
                                }
                                if open {
                                    ui.separator();
                                }
                                if open && menu_item(ui, t!("Close project"), "") {
                                    action = Some(TopAction::CloseProject);
                                }
                                if menu_item(ui, t!("Quit"), "") {
                                    action = Some(TopAction::Quit);
                                }
                            });
                            if self.project.is_some() {
                                ui.menu_button(t!("Edit"), |ui| {
                                    ui.set_min_width(230.0);
                                    for (label, key, run) in [
                                        (t!("Find"), "Ctrl+F", TopAction::Find),
                                        (t!("Find and replace"), "Ctrl+H", TopAction::Replace),
                                        (t!("Find in project"), "Ctrl+Shift+F", TopAction::FindInProject),
                                        (t!("Show in PDF"), "Ctrl+J", TopAction::ShowInPdf),
                                        (t!("Check before submitting"), "", TopAction::CheckBeforeSubmitting),
                                        (t!("Version history"), "", TopAction::History),
                                        (t!("Make slides from the report"), "", TopAction::MakeSlides),
                                    ] {
                                        if menu_item(ui, label, key) {
                                            action = Some(run);
                                        }
                                    }
                                });
                            }
                            if self.project.is_some() {
                                ui.menu_button(t!("Insert"), |ui| {
                                    ui.set_min_width(240.0);
                                    for (i, group) in tools::TOOLS.iter().enumerate() {
                                        if i > 0 {
                                            ui.separator();
                                        }
                                        for (name, shortcut, _, tool) in *group {
                                            if menu_item(ui, lang::text(name), shortcut) {
                                                action = Some(TopAction::Tool(*tool));
                                            }
                                        }
                                    }
                                });
                            }
                            ui.menu_button(t!("View"), |ui| {
                                ui.set_min_width(210.0);
                                let open = self.project.is_some();
                                if menu_item(ui, t!("Command palette…"), "Ctrl+Shift+P") {
                                    action = Some(TopAction::Palette);
                                }
                                ui.separator();
                                if open && menu_item(ui, if self.show_files { t!("Hide files") } else { t!("Show files") }, "Ctrl+Shift+E")
                                {
                                    self.show_files = !self.show_files;
                                }
                                if open && menu_item(ui, if self.show_log { t!("Hide log") } else { t!("Show log") }, "Ctrl+L") {
                                    self.toggle_log();
                                }
                                if open {
                                    for (label, key, run) in [
                                        (
                                            if self.show_outline { t!("Hide outline") } else { t!("Show outline") },
                                            "",
                                            TopAction::ToggleOutline,
                                        ),
                                        (if self.show_pdf { t!("Hide preview") } else { t!("Show preview") }, "", TopAction::TogglePdf),
                                        (t!("Focus mode"), "F11", TopAction::Focus),
                                        (t!("Present PDF"), "F5", TopAction::Present),
                                    ] {
                                        if menu_item(ui, label, key) {
                                            action = Some(run);
                                        }
                                    }
                                    ui.separator();
                                }
                                let mut live = self.cfg.live_preview;
                                if ui.checkbox(&mut live, t!("Live preview")).on_hover_text(t!("Compile by itself after typing")).changed()
                                {
                                    action = Some(TopAction::ToggleLive);
                                }
                                ui.menu_button(t!("Language"), |ui| {
                                    for language in &lang::ALL {
                                        if ui.radio(lang::code() == language.code, language.name).clicked() {
                                            self.cfg.language = language.code.to_owned();
                                            lang::choose(language.code);
                                            save_config(&self.cfg);
                                            ui.close();
                                        }
                                    }
                                });
                                ui.menu_button(t!("Spelling"), |ui| {
                                    for language in Language::ALL {
                                        if ui.radio(self.cfg.spelling == language, language.label()).clicked() {
                                            action = Some(TopAction::Spelling(language));
                                            ui.close();
                                        }
                                    }
                                });
                                ui.separator();
                                if menu_item(ui, t!("Larger editor text"), "") {
                                    self.change_font_size(1.0);
                                }
                                if menu_item(ui, t!("Smaller editor text"), "") {
                                    self.change_font_size(-1.0);
                                }
                                ui.separator();
                                if menu_item(ui, if self.cfg.dark { t!("Use light theme") } else { t!("Use dark theme") }, "") {
                                    self.switch_theme();
                                }
                            });
                            ui.menu_button(t!("Help"), |ui| {
                                ui.set_min_width(210.0);
                                if !crate::update::from_store() && menu_item(ui, t!("Check for updates"), "") {
                                    action = Some(TopAction::CheckUpdates);
                                }
                                if menu_item(ui, t!("Report a problem…"), "") {
                                    action = Some(TopAction::Report);
                                }
                                if menu_item(ui, t!("About rustyteX"), "") {
                                    action = Some(TopAction::About);
                                }
                            });
                            // The bar itself takes all the space.
                            menus = ui.cursor().left();
                        });
                    }
                    // The name of the project is in the middle, between the menus and the buttons.
                    let room = 2.0 * (center.x - menus).min(buttons - center.x) - 24.0;
                    let name = self.project.as_ref().map(ProjectState::name).filter(|_| room > 40.0).unwrap_or_default();
                    let mut job = egui::text::LayoutJob::simple_singleline(name, FontId::proportional(13.0), p.muted);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(0.0));
                    let name = ui.painter().layout_job(job);
                    ui.painter().galley(center - name.size() / 2.0, name, p.muted);
                });
            });
        });
        #[cfg(target_os = "macos")]
        {
            let state = crate::macos_menu::MenuState {
                project_open: self.project.is_some(),
                show_files: self.show_files,
                show_log: self.show_log,
                show_outline: self.show_outline,
                show_pdf: self.show_pdf,
                live_preview: self.cfg.live_preview,
                dark: self.cfg.dark,
                language: lang::code().to_owned(),
                spelling: self.cfg.spelling,
                recent: self.cfg.recent.clone(),
                git_host: self.git_host(),
            };
            crate::macos_menu::sync(ctx, &state);
            for event in crate::macos_menu::take_events() {
                match event {
                    crate::macos_menu::MenuEvent::Action(a) => action = Some(a),
                    crate::macos_menu::MenuEvent::ToggleFiles => self.show_files = !self.show_files,
                    crate::macos_menu::MenuEvent::ToggleLog => self.toggle_log(),
                    crate::macos_menu::MenuEvent::Language(code) => {
                        self.cfg.language = code.clone();
                        lang::choose(&code);
                        save_config(&self.cfg);
                    }
                    crate::macos_menu::MenuEvent::FontSize(delta) => self.change_font_size(delta),
                    crate::macos_menu::MenuEvent::SwitchTheme => self.switch_theme(),
                    crate::macos_menu::MenuEvent::Edit(ev) => {
                        let event = match ev {
                            crate::macos_menu::EditAction::Cut => Some(egui::Event::Cut),
                            crate::macos_menu::EditAction::Copy => Some(egui::Event::Copy),
                            crate::macos_menu::EditAction::Paste => None,
                            crate::macos_menu::EditAction::Undo => Some(egui::Event::Key {
                                key: egui::Key::Z,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::COMMAND,
                            }),
                            crate::macos_menu::EditAction::Redo => Some(egui::Event::Key {
                                key: egui::Key::Z,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                            }),
                            crate::macos_menu::EditAction::SelectAll => Some(egui::Event::Key {
                                key: egui::Key::A,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::COMMAND,
                            }),
                        };
                        if let Some(event) = event {
                            ctx.input_mut(|i| i.events.push(event));
                        } else {
                            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                        }
                    }
                }
            }
        }
        if let Some(action) = action {
            self.handle_action(action, ctx);
        }
        if compile {
            self.start_compile(ctx);
        }
    }

    pub fn toggle_log(&mut self) {
        self.show_log = !self.show_log;
        self.bottom_tab = if self.errors.is_empty() { BottomTab::Log } else { BottomTab::Problems };
    }

    pub fn change_font_size(&mut self, delta: f32) {
        self.cfg.font_size = (self.cfg.font_size + delta).clamp(10.0, 28.0);
        save_config(&self.cfg);
    }

    pub fn status_bar(&mut self, ui: &mut egui::Ui) {
        let p = &self.colors();
        let frame = Frame::new().fill(p.chrome).inner_margin(Margin::symmetric(12, 0));
        let mut shown = !self.focus;
        egui::Panel::bottom("status_bar").exact_size(24.0).frame(frame).show_collapsible(ui, &mut shown, |ui| {
            ui.horizontal_centered(|ui| {
                let small = |text: String, color| RichText::new(text).size(12.0).color(color);
                // A dot tells at a glance how the last compile went; a small spinner while it runs.
                let problems = self.errors.iter().filter(|e| !e.warning).count();
                let compiling = self.compile_rx.is_some() && !self.quiet;
                let dot = if compiling {
                    None
                } else if self.texbin.is_none() || problems > 0 {
                    Some(p.error)
                } else if !self.errors.is_empty() {
                    Some(p.argument)
                } else {
                    Some(p.math)
                };
                let (spot, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                match dot {
                    Some(color) => {
                        ui.painter().circle_filled(spot.center(), 3.5, color);
                    }
                    None => {
                        egui::Spinner::new().size(10.0).color(p.argument).paint_at(ui, spot);
                    }
                }
                if self.texbin.is_none() {
                    ui.label(small(t!("TeX is not installed").into(), p.error)).on_hover_text(no_tex_help());
                } else if self.errors.is_empty() {
                    ui.label(small(self.compile_msg.clone(), p.muted));
                } else {
                    let text = match self.errors.iter().filter(|e| !e.warning).count() {
                        0 => {
                            let warnings = tn!("{count} warning", "{count} warnings", self.errors.len());
                            small(format!("{}, {warnings}", self.compile_msg), p.muted)
                        }
                        problems => small(tn!("{count} problem", "{count} problems", problems), p.error),
                    };
                    if ui
                        .add(egui::Label::new(text).sense(Sense::click()))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(t!("Show problems"))
                        .clicked()
                    {
                        self.bottom_tab = BottomTab::Problems;
                        self.show_log = !self.show_log;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 18.0;
                    if self.project.as_ref().is_some_and(|p| p.active.is_some()) {
                        let (line, column) = self.cursor;
                        let words = self.word_count(ui);
                        ui.label(small(t!("Line {line}, column {column}", line, column), p.muted));
                        self.word_goal(ui, words);
                    }
                    // An update that goes on after its note was hidden.
                    if !self.show_update {
                        let progress = match &self.update_status {
                            update::Status::Downloading { downloaded, total, .. } => {
                                Some(total.map(|total| (*downloaded as f32 / total.max(1) as f32).clamp(0.0, 1.0)))
                            }
                            update::Status::Installing(_) => Some(None),
                            _ => None,
                        };
                        if let Some(done) = progress {
                            if update_chip(ui, p, done).clicked() {
                                self.show_update = true;
                            }
                        }
                    }
                });
            });
        });
    }

    pub fn show_toast(&mut self, ctx: &egui::Context) {
        let Some((message, error, since)) = self.toast.clone() else {
            return;
        };
        let retry = self.toast_retry.clone();
        let p = &self.colors();
        let age = since.elapsed().as_secs_f32();
        // A long message takes longer to read, and one with a button longer still.
        let mut life = if error { 6.0_f32 } else { 2.5 }.max(message.len() as f32 / 16.0);
        if retry.is_some() {
            life = life.max(8.0);
        }
        if age > life {
            self.toast = None;
            self.toast_retry = None;
            return;
        }
        // Rises into place, then fades out.
        let shown = ease_out(age / 0.25).min((life - age) / 0.25);
        if shown < 1.0 {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_secs_f32((life - 0.25 - age).max(0.01)));
        }
        let color = if error { p.error } else { p.math };
        let glyph = if error { theme::Glyph::Warning } else { theme::Glyph::Check };
        let mut clicked = false;
        let area = egui::Area::new(Id::unique("toast"))
            .anchor(Align2::CENTER_BOTTOM, [0.0, -44.0 + 10.0 * (1.0 - shown)])
            .order(Order::Foreground)
            .interactable(retry.is_some())
            .show(ctx, |ui| {
                ui.set_opacity(shown);
                let frame = Frame::popup(ui.style()).inner_margin(Margin { left: 14, right: 14, top: 9, bottom: 9 }).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (spot, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                        theme::draw_glyph(ui.painter(), glyph, spot.center(), 14.0, color);
                        let link = t!("Retry");
                        let button = if retry.is_some() {
                            ui.painter().layout_no_wrap(link.to_owned(), FontId::proportional(13.0), p.text).size().x + 16.0
                        } else {
                            0.0
                        };
                        ui.scope(|ui| {
                            ui.set_max_width(500.0 - button);
                            ui.add(egui::Label::new(RichText::new(&message).color(p.text)).wrap());
                        });
                        if retry.is_some() {
                            ui.add_space(8.0);
                            clicked = ui.link(RichText::new(link).strong()).clicked();
                        }
                    });
                });
                theme::edge_mark(ui.painter(), frame.response.rect, color, 6);
            });
        // A message with a button stays while the pointer is on it.
        if retry.is_some() && area.response.contains_pointer() && age > 0.25 {
            self.toast = Some((message, error, Instant::now().checked_sub(Duration::from_millis(250)).unwrap_or(since)));
        }
        if clicked {
            self.toast = None;
            if let Some(action) = self.toast_retry.take() {
                self.handle_action(action, ctx);
            }
        }
    }
}

/// A small chip in the status bar with the progress of an update whose note was hidden.
fn update_chip(ui: &mut egui::Ui, p: &Palette, done: Option<f32>) -> egui::Response {
    let text = match done {
        Some(done) => t!("Update {percent}%", percent = (done * 100.0).floor() as u32),
        None => t!("Installing update…").to_owned(),
    };
    let galley = ui.painter().layout_no_wrap(text.clone(), FontId::proportional(11.5), p.muted);
    let bar = 44.0;
    let (rect, response) = ui.allocate_exact_size(vec2(10.0 + bar + 8.0 + galley.size().x + 10.0, 17.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &text));
    let hover = ui.ctx().animate_bool_responsive(response.id, response.hovered() || response.has_focus());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(8), p.raised.lerp_to_gamma(p.selected, hover));
    let track = Rect::from_min_size(pos2(rect.left() + 10.0, rect.center().y - 2.0), vec2(bar, 4.0));
    painter.rect_filled(track, 2.0, p.selected);
    let filled = match done {
        Some(done) => Rect::from_min_size(track.min, vec2((bar * done).max(4.0), 4.0)),
        None => {
            let time = ui.input(|i| i.time) as f32;
            ui.ctx().request_repaint();
            let left = track.left() - 14.0 + (time * 0.7).fract() * (bar + 14.0);
            Rect::from_min_size(pos2(left, track.top()), vec2(14.0, 4.0)).intersect(track)
        }
    };
    painter.rect_filled(filled, 2.0, p.accent_fg);
    painter.galley(pos2(track.right() + 8.0, rect.center().y - galley.size().y / 2.0), galley, p.muted);
    response.on_hover_text(t!("Show the update")).on_hover_cursor(egui::CursorIcon::PointingHand)
}
