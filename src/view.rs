// The main window: menus, file tree, editor, PDF preview, problems and status bar.

mod files;
mod problems;
#[cfg(test)]
mod tests;
mod welcome;

pub use files::LONG_LIST;
pub use welcome::template_gallery;

use std::time::Duration;

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, CornerRadius, FontId, Frame, Id, Layout, Margin, Order, Rect, RichText, Sense, Stroke,
};

use super::*;
use crate::spell::Language;
use crate::theme::{self, icon, icon_button, icon_font, primary_button, semibold, Palette, ACCENT};

pub const BAR_HEIGHT: f32 = 38.0;

const ROW_HEIGHT: f32 = 25.0;

pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

pub fn menu_item(ui: &mut egui::Ui, text: &str, shortcut: &str) -> bool {
    let clicked = ui.add(egui::Button::new(text).shortcut_text(shortcut)).clicked();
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
        egui::Panel::top("top_bar").exact_size(42.0).frame(frame).show_collapsible(ui, &mut shown, |ui| {
            let title = self.project.as_ref().map(ProjectState::name).unwrap_or_default();
            ui.painter().text(ui.max_rect().center(), Align2::CENTER_CENTER, title, FontId::proportional(13.0), p.muted);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(4.0);
                let busy = self.compile_rx.is_some();
                // Compiling after typing should not make the button flicker.
                let waiting = busy && !self.quiet;
                let text = if waiting { "Compiling…" } else { "Recompile" };
                if self.project.is_some() {
                    compile = primary_button(ui, !waiting, text).on_hover_text("Ctrl+Enter").clicked();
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
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    egui::MenuBar::new().ui(ui, |ui| {
                        ui.menu_button("File", |ui| {
                            ui.set_min_width(250.0);
                            let open = self.project.is_some();
                            if menu_item(ui, "New project…", "") {
                                action = Some(TopAction::NewProject);
                            }
                            if open && menu_item(ui, "New file…", "Ctrl+N") {
                                action = Some(TopAction::NewFile);
                            }
                            ui.separator();
                            if menu_item(ui, "Open folder…", "Ctrl+O") {
                                action = Some(TopAction::OpenFolder);
                            }
                            if !self.cfg.recent.is_empty() {
                                ui.menu_button("Open recent", |ui| {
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
                            if menu_item(ui, "Import ZIP…", "") {
                                action = Some(TopAction::ImportZip);
                            }
                            if menu_item(ui, "Clone from GitHub…", "") {
                                action = Some(TopAction::Clone);
                            }
                            ui.separator();
                            if open && menu_item(ui, "Save", "Ctrl+S") {
                                action = Some(TopAction::Save);
                            }
                            if open && menu_item(ui, "Export PDF…", "Ctrl+E") {
                                action = Some(TopAction::ExportPdf);
                            }
                            if open && menu_item(ui, "Work together…", "") {
                                action = Some(TopAction::Share);
                            }
                            if open && menu_item(ui, "Sync with GitHub…", "") {
                                action = Some(TopAction::Git);
                            }
                            if open && menu_item(ui, "Export project as ZIP…", "") {
                                action = Some(TopAction::ExportZip);
                            }
                            if open {
                                ui.separator();
                            }
                            if open && menu_item(ui, "Close project", "") {
                                action = Some(TopAction::CloseProject);
                            }
                            if menu_item(ui, "Quit", "") {
                                action = Some(TopAction::Quit);
                            }
                        });
                        if self.project.is_some() {
                            ui.menu_button("Edit", |ui| {
                                ui.set_min_width(230.0);
                                for (label, key, run) in [
                                    ("Find", "Ctrl+F", TopAction::Find),
                                    ("Find and replace", "Ctrl+H", TopAction::Replace),
                                    ("Find in project", "Ctrl+Shift+F", TopAction::FindInProject),
                                    ("Show in PDF", "Ctrl+J", TopAction::ShowInPdf),
                                ] {
                                    if menu_item(ui, label, key) {
                                        action = Some(run);
                                    }
                                }
                            });
                        }
                        if self.project.is_some() {
                            ui.menu_button("Insert", |ui| {
                                ui.set_min_width(240.0);
                                for (i, group) in tools::TOOLS.iter().enumerate() {
                                    if i > 0 {
                                        ui.separator();
                                    }
                                    for (name, shortcut, _, tool) in *group {
                                        if menu_item(ui, name, shortcut) {
                                            action = Some(TopAction::Tool(*tool));
                                        }
                                    }
                                }
                            });
                        }
                        ui.menu_button("View", |ui| {
                            ui.set_min_width(210.0);
                            let open = self.project.is_some();
                            if menu_item(ui, "Command palette…", "Ctrl+Shift+P") {
                                action = Some(TopAction::Palette);
                            }
                            ui.separator();
                            if open && menu_item(ui, if self.show_files { "Hide files" } else { "Show files" }, "Ctrl+Shift+E") {
                                self.show_files = !self.show_files;
                            }
                            if open && menu_item(ui, if self.show_log { "Hide log" } else { "Show log" }, "Ctrl+L") {
                                self.toggle_log();
                            }
                            if open {
                                for (label, key, on, run) in [
                                    ("Hide outline", "", self.show_outline, TopAction::ToggleOutline),
                                    ("Hide preview", "", self.show_pdf, TopAction::TogglePdf),
                                    ("Focus mode", "F11", true, TopAction::Focus),
                                    ("Present PDF", "F5", true, TopAction::Present),
                                ] {
                                    if menu_item(ui, &if on { label.to_owned() } else { label.replace("Hide", "Show") }, key) {
                                        action = Some(run);
                                    }
                                }
                                ui.separator();
                            }
                            let mut live = self.cfg.live_preview;
                            if ui.checkbox(&mut live, "Live preview").on_hover_text("Compile by itself after typing").changed() {
                                action = Some(TopAction::ToggleLive);
                            }
                            ui.menu_button("Spelling", |ui| {
                                for language in Language::ALL {
                                    if ui.radio(self.cfg.spelling == language, language.label()).clicked() {
                                        action = Some(TopAction::Spelling(language));
                                        ui.close();
                                    }
                                }
                            });
                            ui.separator();
                            if menu_item(ui, "Larger editor text", "") {
                                self.change_font_size(1.0);
                            }
                            if menu_item(ui, "Smaller editor text", "") {
                                self.change_font_size(-1.0);
                            }
                            ui.separator();
                            if menu_item(ui, if self.cfg.dark { "Use light theme" } else { "Use dark theme" }, "") {
                                self.switch_theme();
                            }
                        });
                        ui.menu_button("Help", |ui| {
                            ui.set_min_width(170.0);
                            if menu_item(ui, "Report a problem…", "") {
                                action = Some(TopAction::Report);
                            }
                            if menu_item(ui, "About rustyteX", "") {
                                action = Some(TopAction::About);
                            }
                        });
                    });
                });
            });
        });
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
        egui::Panel::bottom("status_bar").exact_size(26.0).frame(frame).show_collapsible(ui, &mut shown, |ui| {
            ui.horizontal_centered(|ui| {
                let small = |text: String, color| RichText::new(text).size(12.0).color(color);
                if self.texbin.is_none() {
                    ui.label(small("TeX is not installed".into(), p.error)).on_hover_text(NO_TEX_HELP);
                } else if self.errors.is_empty() {
                    ui.label(small(self.compile_msg.clone(), p.muted));
                } else {
                    let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
                    let text = match self.errors.iter().filter(|e| !e.warning).count() {
                        0 => small(format!("{}, {}", self.compile_msg, count(self.errors.len(), "warning")), p.muted),
                        n => small(count(n, "problem"), p.error),
                    };
                    if ui.add(egui::Label::new(text).sense(Sense::click())).clicked() {
                        self.bottom_tab = BottomTab::Problems;
                        self.show_log = !self.show_log;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 18.0;
                    if let Some(project) = self.project.as_ref().filter(|p| p.active.is_some()) {
                        let (line, column) = self.cursor;
                        ui.label(small(format!("Line {line}, column {column}"), p.muted));
                        ui.label(small(format!("{} words", project.buffer.split_whitespace().count()), p.muted));
                    }
                });
            });
        });
    }

    pub fn show_toast(&mut self, ctx: &egui::Context) {
        let Some((message, error, since)) = self.toast.as_ref() else {
            return;
        };
        let p = &self.colors();
        let age = since.elapsed().as_secs_f32();
        // A long message takes longer to read.
        let life = if *error { 6.0_f32 } else { 2.5 }.max(message.len() as f32 / 16.0);
        if age > life {
            self.toast = None;
            return;
        }
        // Rises into place, then fades out.
        let shown = ease_out(age / 0.25).min((life - age) / 0.25);
        if shown < 1.0 {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_secs_f32((life - 0.25 - age).max(0.01)));
        }
        egui::Area::new(Id::unique("toast"))
            .anchor(Align2::CENTER_BOTTOM, [0.0, -44.0 + 10.0 * (1.0 - shown)])
            .order(Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                ui.set_opacity(shown);
                Frame::popup(ui.style()).inner_margin(Margin::symmetric(14, 9)).show(ui, |ui| {
                    ui.set_max_width(520.0);
                    ui.label(RichText::new(message).color(if *error { p.error } else { p.text }));
                });
            });
    }
}
