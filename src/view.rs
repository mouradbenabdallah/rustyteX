// The main window: menus, file tree, editor, PDF preview, problems and status bar.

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

/// With more files than this, only the rows in view are drawn and folders are closed at first.
pub const LONG_LIST: usize = 300;

/// One full-width row of the file tree.
fn tree_row(ui: &mut egui::Ui, p: &Palette, item: &TreeItem, collapsed: bool, selected: bool, height: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, &item.name));
    let usable = item.is_dir || is_text(&item.name) || project::is_picture(&item.name);
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let hover = ui.ctx().animate_bool_responsive(response.id.with("hover"), response.hovered() && usable);
    let row = rect.shrink2(vec2(6.0, 0.0));
    let fill = if selected { p.selected } else { p.hover.gamma_multiply(hover) };
    painter.rect_filled(row, CornerRadius::same(4), fill);

    let color = if usable { p.text } else { p.faint };
    let y = rect.top() + ROW_HEIGHT / 2.0;
    let x = row.left() + 6.0 + item.depth as f32 * 14.0;
    if item.is_dir {
        let arrow = if collapsed { icon::RIGHT } else { icon::DOWN };
        painter.text(pos2(x + 5.0, y), Align2::CENTER_CENTER, arrow, icon_font(11.0), p.muted);
    }
    let lower = item.name.to_ascii_lowercase();
    let glyph = if item.is_dir {
        if collapsed {
            icon::FOLDER
        } else {
            icon::FOLDER_OPEN
        }
    } else if is_text(&item.name) {
        icon::TEXT_FILE
    } else if [".png", ".jpg", ".jpeg", ".svg", ".eps"].iter().any(|e| lower.ends_with(e)) {
        icon::IMAGE
    } else {
        icon::FILE
    };
    painter.text(pos2(x + 20.0, y), Align2::CENTER_CENTER, glyph, icon_font(15.0), if usable { p.muted } else { p.faint });
    let mut job = LayoutJob::simple_singleline(item.name.clone(), FontId::proportional(13.0), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width((row.right() - x - 36.0).max(10.0));
    let galley = painter.layout_job(job);
    painter.galley(pos2(x + 32.0, y - galley.size().y / 2.0), galley, color);
    response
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

    fn top_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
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

    /// The first page: start something new or continue a recent project.
    fn welcome(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = &self.colors();
        let mut action = None;
        let shown = ease_out((self.welcome_since.elapsed().as_secs_f32() / 0.35).min(1.0));
        if shown < 1.0 {
            ctx.request_repaint();
        }
        egui::CentralPanel::default().frame(Frame::new().fill(p.editor)).show(ui, |ui| {
            ui.multiply_opacity(shown);
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let full = ui.available_size();
                let side_by_side = full.x >= 720.0;
                let width = if side_by_side { 760.0 } else { 420.0_f32 }.min(full.x - 48.0);
                let left = ((full.x - width) / 2.0).max(0.0);
                ui.add_space((full.y * 0.2).clamp(24.0, 180.0) + 12.0 * (1.0 - shown));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(left);
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(semibold("rustyteX").size(28.0));
                        ui.add_space(4.0);
                        ui.label(RichText::new("Write LaTeX and read the PDF, offline.").size(14.0).color(p.muted));
                        if self.texbin.is_none() {
                            ui.add_space(12.0);
                            ui.label(RichText::new(NO_TEX_HELP).color(p.error));
                        }
                        ui.add_space(32.0);
                        if side_by_side {
                            let gap = 40.0;
                            let start = 280.0;
                            ui.horizontal_top(|ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(start);
                                    welcome_start(ui, p, &mut action);
                                });
                                ui.add_space(gap);
                                ui.vertical(|ui| {
                                    ui.set_width(width - start - gap);
                                    welcome_recent(ui, p, &self.cfg.recent, &mut action);
                                });
                            });
                        } else {
                            welcome_start(ui, p, &mut action);
                            ui.add_space(28.0);
                            welcome_recent(ui, p, &self.cfg.recent, &mut action);
                        }
                        ui.add_space(24.0);
                    });
                });
            });
        });
        if let Some(action) = action {
            self.handle_action(action, ctx);
        }
    }

    fn update_banner(&mut self, ui: &mut egui::Ui) {
        if let Some(found) = self.update_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.update_rx = None;
            self.show_update = found.is_some();
            self.update = found;
        }
        let Some(version) = self.update.clone() else {
            return;
        };
        let p = &self.colors();
        let mut open = self.show_update;
        let mut later = false;
        let frame = Frame::new().fill(p.raised).inner_margin(Margin::symmetric(14, 0));
        egui::Panel::top("update_banner").exact_size(40.0).frame(frame).show_collapsible(ui, &mut open, |ui| {
            ui.horizontal_centered(|ui| {
                ui.label(semibold(format!("rustyteX {version} is available")));
                ui.label(RichText::new(format!("You have {}", env!("CARGO_PKG_VERSION"))).color(p.muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    later = ui.button("Later").clicked();
                    if ui.button("Download").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(update::RELEASES_URL));
                    }
                });
            });
        });
        self.show_update = open && !later;
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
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

    fn file_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = &self.colors();
        let mut open = self.show_files && !self.focus;
        let mut goto = None;
        let mut clicked: Option<(String, bool)> = None;
        let mut new_file = false;
        egui::Panel::left("files_panel")
            .resizable(true)
            .default_size(220.0)
            .min_size(160.0)
            .max_size(420.0)
            .frame(Frame::new().fill(p.chrome))
            .show_collapsible(ui, &mut open, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.allocate_ui_with_layout(vec2(ui.available_width(), BAR_HEIGHT), Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(6.0);
                    new_file = icon_button(ui, icon::PLUS, "New file", self.project.is_some()).clicked();
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add_space(14.0);
                        ui.label(semibold("Files"));
                    });
                });
                let Some(project) = self.project.as_ref() else {
                    return;
                };
                let mut outline = self.show_outline && !project.outline.is_empty();
                egui::Panel::bottom("outline")
                    .resizable(true)
                    .default_size(230.0)
                    .min_size(90.0)
                    .max_size((ui.available_height() - 90.0).max(90.0))
                    .frame(Frame::new().fill(p.chrome))
                    .show_collapsible(ui, &mut outline, |ui| goto = outline_list(ui, p, project, self.reading_line));
                egui::ScrollArea::vertical().id_salt("files_scroll").auto_shrink([false, false]).show(ui, |ui| {
                    let long = project.items.len() > LONG_LIST;
                    let clip = ui.clip_rect().y_range();
                    // How far the folders around the row are open.
                    let mut around: Vec<f32> = Vec::new();
                    let mut skipped = 0.0;
                    let show_row = std::mem::take(&mut self.show_row);
                    for item in &project.items {
                        // A row is as tall as its most closed parent folder allows.
                        around.truncate(item.depth);
                        let openness = around.last().copied().unwrap_or(1.0);
                        if item.is_dir {
                            let own = if openness > 0.01 {
                                ctx.animate_bool_responsive(Id::unique(("folder", &item.rel)), !project.collapsed.contains(&item.rel))
                            } else {
                                0.0
                            };
                            around.push(openness.min(own));
                        }
                        let selected = self.picture.as_ref().or(project.active.as_ref()) == Some(&item.rel);
                        if openness <= 0.01 {
                            // Its folder is about to open.
                            self.show_row |= show_row && selected;
                            continue;
                        }
                        let height = ROW_HEIGHT * openness;
                        let top = ui.cursor().top() + skipped;
                        if long && !(selected && show_row) && (top + height < clip.min || top > clip.max) {
                            skipped += height;
                            continue;
                        }
                        ui.add_space(std::mem::take(&mut skipped));
                        let collapsed = project.collapsed.contains(&item.rel);
                        let row = ui.push_id(&item.rel, |ui| tree_row(ui, p, item, collapsed, selected, height));
                        if row.inner.clicked() {
                            clicked = Some((item.rel.clone(), item.is_dir));
                        }
                        if selected && show_row {
                            row.inner.scroll_to_me(None);
                            self.show_row = openness < 1.0;
                        }
                        if !item.is_dir && project::is_picture(&item.rel) {
                            row.inner.on_hover_ui(|ui| {
                                self.small_pictures.update(ui.ctx());
                                picture_in(
                                    ui,
                                    p,
                                    self.small_pictures.get(ui.ctx(), std::slice::from_ref(&project.root), &item.rel),
                                    vec2(220.0, 180.0),
                                );
                            });
                        }
                    }
                    ui.add_space(skipped);
                    let note = match project.items.len() {
                        0 => "This folder is empty",
                        project::MOST_ITEMS.. => "There are more files. Put your document in a folder of its own.",
                        _ => return,
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(14.0);
                        ui.label(RichText::new(note).color(p.muted));
                    });
                });
            });
        if !self.focus {
            self.show_files = open;
        }
        if let Some((file, line)) = goto {
            self.handle_action(TopAction::GoTo(file, line), ctx);
        }
        match clicked {
            Some((rel, true)) => {
                if let Some(project) = self.project.as_mut() {
                    if !project.collapsed.remove(&rel) {
                        project.collapsed.insert(rel);
                    }
                }
            }
            Some((rel, false)) => {
                self.select_file(&rel);
            }
            None => {}
        }
        if new_file {
            self.handle_action(TopAction::NewFile, ctx);
        }
    }

    fn bottom_panel(&mut self, ui: &mut egui::Ui) {
        let p = &self.colors();
        let mut open = self.show_log && !self.focus;
        let mut close = false;
        let mut install = false;
        let mut repair = None;
        let mut report = false;
        let mut goto = None;
        egui::Panel::bottom("bottom_panel")
            .resizable(true)
            .default_size(170.0)
            .min_size(100.0)
            .max_size(500.0)
            .frame(Frame::new().fill(p.chrome))
            .show_collapsible(ui, &mut open, |ui| {
                let size = vec2(ui.available_width(), 34.0);
                ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                    ui.add_space(12.0);
                    let problems = match self.errors.len() {
                        0 => "Problems".to_string(),
                        n => format!("Problems ({n})"),
                    };
                    for (tab, label) in
                        [(BottomTab::Problems, problems.as_str()), (BottomTab::Log, "Log"), (BottomTab::Search, "Search results")]
                    {
                        if tab == BottomTab::Search && !(self.find.open && self.find.project) {
                            continue;
                        }
                        let active = self.bottom_tab == tab;
                        let color = if active { p.text } else { p.muted };
                        let response = ui.add(egui::Label::new(RichText::new(label).color(color)).selectable(false).sense(Sense::click()));
                        let shown = ui.ctx().animate_bool_responsive(response.id.with("line"), active);
                        let mark = Rect::from_center_size(
                            pos2(response.rect.center().x, response.rect.bottom() + 5.0),
                            vec2(response.rect.width() * shown, 2.0),
                        );
                        ui.painter().rect_filled(mark, 0.0, ACCENT);
                        if response.clicked() {
                            self.bottom_tab = tab;
                        }
                        ui.add_space(8.0);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(6.0);
                        close = icon_button(ui, icon::CLOSE, "Close", true).clicked();
                        if self.bottom_tab == BottomTab::Log && ui.button("Copy").clicked() {
                            ui.ctx().copy_text(self.log.clone());
                        }
                    });
                });
                egui::ScrollArea::vertical().id_salt(("bottom", self.bottom_tab)).auto_shrink([false, false]).show(ui, |ui| {
                    Frame::new().inner_margin(Margin { left: 12, right: 12, top: 2, bottom: 10 }).show(ui, |ui| match self.bottom_tab {
                        BottomTab::Problems => {
                            install |= self.packages.show(ui, p, self.texbin.as_deref());
                            if self.errors.is_empty() && self.packages.missing.is_none() {
                                ui.label(RichText::new("No problems").color(p.muted));
                            }
                            for entry in &self.errors {
                                match problem_row(ui, p, entry) {
                                    Some(Asked::Show(file, line)) => goto = Some((file, line)),
                                    Some(Asked::Fix(fix)) => repair = Some(fix),
                                    None => {}
                                }
                            }
                            if self.errors.iter().any(|e| !e.warning) {
                                ui.add_space(4.0);
                                report = ui.link(RichText::new("This does not help? Report a problem").size(12.0)).clicked();
                            }
                        }
                        BottomTab::Search => {
                            let files = self.find.hits.iter().map(|h| &h.file).collect::<HashSet<_>>().len();
                            let text = match self.find.hits.len() {
                                0 => "No results".into(),
                                n => format!("{n} results in {files} files"),
                            };
                            ui.label(RichText::new(text).size(12.0).color(p.muted));
                            ui.add_space(4.0);
                            let row_height = 24.0;
                            for hit in &self.find.hits {
                                let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), row_height), Sense::click());
                                if !ui.is_rect_visible(rect) {
                                    continue;
                                }
                                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &hit.text));
                                let hover = ui.ctx().animate_bool_responsive(response.id, response.hovered());
                                ui.painter().rect_filled(rect, CornerRadius::same(4), p.hover.gamma_multiply(hover));
                                let place = format!("{}:{}", hit.file, hit.line);
                                let at = pos2(rect.left() + 6.0, rect.center().y);
                                let used = ui.painter().text(at, Align2::LEFT_CENTER, place, FontId::proportional(12.0), p.muted);
                                let mut job = LayoutJob::simple_singleline(hit.text.clone(), FontId::monospace(12.0), p.text);
                                job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - used.right() - 20.0).max(20.0));
                                let galley = ui.painter().layout_job(job);
                                ui.painter().galley(pos2(used.right() + 14.0, rect.center().y - galley.size().y / 2.0), galley, p.text);
                                if response.clicked() {
                                    goto = Some((hit.file.clone(), hit.line));
                                }
                            }
                        }
                        BottomTab::Log if self.log.trim().is_empty() => {
                            ui.label(RichText::new("The log appears here after compiling").color(p.muted));
                        }
                        BottomTab::Log => {
                            ui.add(egui::Label::new(RichText::new(&self.log).monospace().size(12.0).color(p.muted)).wrap());
                        }
                    });
                });
            });
        if !self.focus {
            self.show_log = open && !close;
        }
        if let Some((file, line)) = goto {
            if self.select_file(&file) {
                self.goto = Some(editor::Goto::Line(line));
            }
        }
        if install {
            self.install_packages();
        }
        if let Some(fix) = repair {
            self.repair(&fix);
        }
        if report {
            self.open_report();
        }
    }

    fn show_toast(&mut self, ctx: &egui::Context) {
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

/// Pictures of all templates to choose from.
pub fn template_gallery(ui: &mut egui::Ui, images: &mut HashMap<Template, egui::TextureHandle>, chosen: &mut Template, height: f32) {
    const COLUMNS: usize = 5;
    egui::ScrollArea::vertical().id_salt("templates").max_height(height).auto_shrink([false, true]).show(ui, |ui| {
        let gap = 10.0;
        ui.spacing_mut().item_spacing = vec2(gap, gap);
        let width = (ui.available_width() - 14.0 - gap * (COLUMNS - 1) as f32) / COLUMNS as f32;
        let picture = vec2(width, width * 1.18);
        for row in Template::ALL.chunks(COLUMNS) {
            ui.horizontal(|ui| {
                for template in row {
                    let (rect, response) = ui.allocate_exact_size(picture + vec2(0.0, 24.0), Sense::click());
                    let selected = chosen == template;
                    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, template.label()));
                    if response.clicked() {
                        *chosen = *template;
                    }
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let image = images.entry(*template).or_insert_with(|| {
                        let decoded = image::load_from_memory(template.preview()).map(|i| i.to_rgba8()).unwrap_or_default();
                        let size = [decoded.width() as usize, decoded.height() as usize];
                        let image = egui::ColorImage::from_rgba_unmultiplied(size, &decoded);
                        ui.ctx().load_texture("template", image, egui::TextureOptions::LINEAR)
                    });
                    let v = ui.visuals();
                    let on = ui.ctx().animate_bool_responsive(response.id.with("on"), selected);
                    let hover = ui.ctx().animate_bool_responsive(response.id, response.hovered() || response.has_focus());
                    let card = Rect::from_min_size(rect.min, picture);
                    ui.painter().rect_filled(card, CornerRadius::same(6), v.widgets.hovered.weak_bg_fill);
                    // The page keeps its shape and is lifted a little under the pointer.
                    let room = card.shrink(12.0 - 3.0 * hover);
                    let size = image.resolution_vec2();
                    let page = Rect::from_center_size(card.center(), size * (room.width() / size.x).min(room.height() / size.y));
                    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    ui.painter().image(image.id(), page, whole, egui::Color32::WHITE);
                    let border = v.widgets.noninteractive.bg_stroke.color.lerp_to_gamma(ACCENT, on);
                    let stroke = Stroke::new(1.0 + on, border);
                    ui.painter().rect_stroke(card, CornerRadius::same(6), stroke, egui::StrokeKind::Inside);
                    let at = pos2(rect.center().x, rect.bottom() - 8.0);
                    let color = if selected { v.text_color() } else { v.weak_text_color() };
                    ui.painter().text(at, Align2::CENTER_CENTER, template.label(), FontId::proportional(12.0), color);
                }
            });
        }
    });
}

fn welcome_start(ui: &mut egui::Ui, p: &Palette, action: &mut Option<TopAction>) {
    ui.label(semibold("Start"));
    ui.add_space(8.0);
    if welcome_row(ui, p, icon::NEW_FILE, "New project", None).clicked() {
        *action = Some(TopAction::NewProject);
    }
    if welcome_row(ui, p, icon::FOLDER_OPEN, "Open folder", None).clicked() {
        *action = Some(TopAction::OpenFolder);
    }
    if welcome_row(ui, p, icon::ZIP, "Import ZIP", None).clicked() {
        *action = Some(TopAction::ImportZip);
    }
    if welcome_row(ui, p, icon::PEOPLE, "Join a shared project", None).clicked() {
        *action = Some(TopAction::Share);
    }
    if welcome_row(ui, p, icon::BRANCH, "Clone from GitHub", None).clicked() {
        *action = Some(TopAction::Clone);
    }
}

fn welcome_recent(ui: &mut egui::Ui, p: &Palette, recent: &[PathBuf], action: &mut Option<TopAction>) {
    ui.label(semibold("Recent projects"));
    ui.add_space(8.0);
    if recent.is_empty() {
        ui.label(RichText::new("Projects you open will be listed here.").color(p.muted));
        ui.add_space(8.0);
        if welcome_row(ui, p, icon::TEXT_FILE, "Open the example project", None).clicked() {
            *action = Some(TopAction::OpenExample);
        }
        return;
    }
    for path in recent {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
        let folder = path.parent().map(project::short_path).unwrap_or_default();
        let row = welcome_row(ui, p, icon::FOLDER, &name, Some(&folder));
        if row.on_hover_text(path.display().to_string()).clicked() {
            *action = Some(TopAction::OpenRecent(path.clone()));
        }
    }
}

fn welcome_row(ui: &mut egui::Ui, p: &Palette, icon: &str, title: &str, detail: Option<&str>) -> egui::Response {
    let height = if detail.is_some() { 46.0 } else { 34.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    let hover = ui.ctx().animate_bool_responsive(response.id, response.hovered() || response.has_focus());
    // The highlight reaches outside the column so the icons line up with the heading.
    let back = rect.expand2(vec2(10.0, 0.0));
    ui.painter().rect_filled(back, CornerRadius::same(6), p.hover.gamma_multiply(hover));
    let icon_at = pos2(rect.left(), rect.center().y);
    ui.painter().text(icon_at, Align2::LEFT_CENTER, icon, icon_font(18.0), p.muted);
    let x = rect.left() + 30.0;
    let line = |text: &str, size: f32, color| {
        let mut job = LayoutJob::simple_singleline(text.to_owned(), FontId::proportional(size), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.right() - x);
        ui.painter().layout_job(job)
    };
    let title = line(title, 14.0, p.text);
    if let Some(detail) = detail {
        let detail = line(detail, 12.0, p.muted);
        let top = rect.center().y - (title.size().y + detail.size().y + 2.0) / 2.0;
        let below = top + title.size().y + 2.0;
        ui.painter().galley(pos2(x, top), title, p.text);
        ui.painter().galley(pos2(x, below), detail, p.muted);
    } else {
        ui.painter().galley(pos2(x, rect.center().y - title.size().y / 2.0), title, p.text);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The headings of the document. Returns the file and line of a clicked one.
fn outline_list(ui: &mut egui::Ui, p: &Palette, project: &ProjectState, line: usize) -> Option<(String, usize)> {
    let mut clicked = None;
    ui.painter().hline(ui.max_rect().x_range(), ui.max_rect().top(), Stroke::new(1.0, p.border));
    ui.allocate_ui_with_layout(vec2(ui.available_width(), BAR_HEIGHT), Layout::left_to_right(Align::Center), |ui| {
        ui.add_space(14.0);
        ui.label(semibold("Outline"));
    });
    // The section being read is the last one that starts before the current line.
    let here = |h: &latex::Heading| Some(&h.file) == project.active.as_ref() && h.line <= line;
    let current = project.outline.iter().rposition(here);
    egui::ScrollArea::vertical().id_salt("outline_scroll").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let marker = ui.painter().add(egui::Shape::Noop);
        for (i, heading) in project.outline.iter().enumerate() {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TreeItem, true, &heading.title));
            let back = rect.shrink2(vec2(6.0, 1.0));
            let hover = ui.ctx().animate_bool_responsive(response.id, response.hovered());
            ui.painter().rect_filled(back, CornerRadius::same(4), p.hover.gamma_multiply(hover * 0.7));
            if Some(i) == current {
                // The marker slides between sections, independent of scrolling.
                let top = ui.min_rect().top();
                let y = ui.ctx().animate_value_with_time(Id::unique("outline_marker"), back.top() - top, 0.18) + top;
                let mark = Rect::from_min_size(pos2(back.left(), y), vec2(2.0, back.height()));
                ui.painter().set(marker, egui::epaint::RectShape::filled(mark, 1.0, ACCENT));
            }
            let x = rect.left() + 16.0 + heading.level as f32 * 13.0;
            let color = if Some(i) == current { p.text } else { p.muted };
            let title = if heading.title.is_empty() { "Untitled" } else { &heading.title };
            let mut job = LayoutJob::simple_singleline(title.to_owned(), FontId::proportional(13.0), color);
            job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - x - 8.0).max(10.0));
            let galley = ui.painter().layout_job(job);
            ui.painter().galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, color);
            if response.clicked() {
                clicked = Some((heading.file.clone(), heading.line));
            }
        }
        ui.add_space(8.0);
    });
    clicked
}

impl App {
    /// Makes a repair that the user chose, and compiles again.
    pub fn repair(&mut self, fix: &crate::help::Fix) {
        use crate::help::{decode, old_encodings, Change};
        self.write_shared();
        if !self.save_active() {
            return;
        }
        let Some(project) = self.project.as_mut() else {
            return;
        };
        let root = project.root.clone();
        let failed = |what: &str, name: &str, e: std::io::Error| format!("Could not {what} {name}: {}.", store::reason(&e));
        let result = (|| -> Result<(), String> {
            if fix.change == Change::Encoding {
                for path in old_encodings(&root) {
                    let rel = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().into_owned();
                    let bytes = fs::read(&path).map_err(|e| failed("read", &rel, e))?;
                    store::rescue(&root, &rel, "original", &bytes).ok_or("Could not keep a copy of the old file.")?;
                    store::write(&path, decode(&bytes).0.as_bytes()).map_err(|e| failed("save", &rel, e))?;
                }
                return Ok(());
            }
            if let Change::Turn(photo) = &fix.change {
                let path = root.join(photo);
                let bytes = fs::read(&path).map_err(|e| failed("read", photo, e))?;
                store::rescue(&root, photo, "original", &bytes).ok_or("Could not keep a copy of the old photo.")?;
                return crate::images::convert(&path, &path);
            }
            if let Change::Picture { from, to, .. } = &fix.change {
                crate::images::convert(&root.join(from), &root.join(to))?;
            }
            let main = project.document().unwrap_or_default();
            let file = fix.change.file(&main).unwrap_or_default().to_owned();
            let gone = "The text has changed. Recompile and try again.";
            if project.active.as_ref() == Some(&file) {
                project.buffer = fix.change.apply(&project.buffer).ok_or(gone)?;
            } else {
                let path = root.join(&file);
                let text = read_text(&path).map_err(|e| failed("read", &file, e))?;
                let new = fix.change.apply(&text).ok_or(gone)?;
                store::write(&path, new.as_bytes()).map_err(|e| failed("save", &file, e))?;
            }
            Ok(())
        })();
        project.refresh();
        self.text_changed();
        match result {
            Ok(()) => {
                self.toast(format!("Done: {}", fix.label), false);
                self.recompile = true;
            }
            Err(message) => self.toast(message, true),
        }
    }
}

/// What the user did in the list of problems.
enum Asked {
    Show(String, usize),
    Fix(crate::help::Fix),
}

fn problem_row(ui: &mut egui::Ui, p: &Palette, problem: &crate::help::Problem) -> Option<Asked> {
    let mut asked = None;
    let width = ui.available_width();
    let button = problem.fix.as_ref().map(|fix| {
        let text = ui.painter().layout_no_wrap(fix.label.clone(), FontId::proportional(13.0), p.text);
        vec2(text.size().x.min(width * 0.4) + 22.0, 26.0)
    });
    let mut job = LayoutJob::default();
    job.wrap.max_width = width - 34.0 - button.map_or(0.0, |b| b.x + 10.0);
    let (title, small) = (FontId::new(13.0, egui::FontFamily::Name("semibold".into())), FontId::proportional(12.0));
    job.append(&problem.title, 0.0, TextFormat::simple(title.clone(), p.text));
    if let Some((file, line)) = &problem.place {
        let place = format!("{file},\u{a0}line\u{a0}{line}");
        // Behind the title if both fit into one line, and under it otherwise.
        let long = |text: &str, font: &FontId| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), p.text).size().x;
        if long(&problem.title, &title) + 12.0 + long(&place, &small) <= job.wrap.max_width {
            job.append(&place, 12.0, TextFormat::simple(small, p.muted));
        } else {
            job.append(&format!("\n{place}"), 0.0, TextFormat { line_height: Some(18.0), ..TextFormat::simple(small, p.muted) });
        }
    }
    if !problem.advice.is_empty() {
        job.append(
            &format!("\n{}", problem.advice),
            0.0,
            TextFormat { line_height: Some(19.0), ..TextFormat::simple(FontId::proportional(13.0), p.muted) },
        );
    }
    let galley = ui.painter().layout_job(job);
    let sense = if problem.place.is_some() { Sense::click() } else { Sense::hover() };
    let height = galley.size().y.max(button.map_or(0.0, |b| b.y)) + 10.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &problem.title));
    let hover = ui.ctx().animate_bool_responsive(response.id.with("hover"), response.hovered() && problem.place.is_some());
    ui.painter().rect_filled(rect.expand2(vec2(4.0, 0.0)), CornerRadius::same(4), p.hover.gamma_multiply(hover));
    let color = if problem.warning { p.muted } else { p.error };
    ui.painter().text(rect.left_top() + vec2(9.0, 13.0), Align2::CENTER_CENTER, icon::ERROR, icon_font(15.0), color);
    ui.painter().galley(rect.left_top() + vec2(26.0, 5.0), galley, p.text);
    if let Some((fix, size)) = problem.fix.as_ref().zip(button) {
        let place = Rect::from_min_size(pos2(rect.right() - size.x - 4.0, rect.top() + 5.0), size);
        // Not with `put`, which would move the next row up to the button.
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(place));
        if child.add_sized(size, egui::Button::new(&fix.label).truncate()).clicked() {
            asked = Some(Asked::Fix(fix.clone()));
        }
    }
    let response = if problem.raw.is_empty() { response } else { response.on_hover_text(&problem.raw) };
    if let Some((file, line)) = &problem.place {
        if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            asked = Some(Asked::Show(file.clone(), *line));
        }
    }
    asked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::GLIDE_TIME;
    use eframe::egui::{Event, Key, Modifiers, Role};
    use std::time::Instant;

    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;

    /// Other tests and compilations may be using the whole computer.
    const PATIENCE: Duration = Duration::from_secs(60);

    fn open_app(name: &str) -> (PathBuf, Harness<'static, App>) {
        let dir = project::unique_dir(&std::env::temp_dir(), &format!("rustytex-ui-{name}"));
        fs::create_dir_all(dir.join("parts")).unwrap();
        fs::write(dir.join("main.tex"), "one\ntwo\nthree\nfour\n").unwrap();
        fs::write(dir.join("parts/intro.tex"), "Hello\n").unwrap();
        let mut harness = open_file(&dir);
        // These tests are about the window, not about compiling.
        let app = harness.state_mut();
        app.compile_rx = None;
        app.show_log = false;
        app.errors.clear();
        harness.run_steps(5);
        (dir, harness)
    }

    /// The app, started with a file or folder.
    fn start_app(path: &Path) -> App {
        let cfg = Config { check_updates: false, live_preview: false, spelling: Language::Off, ..Default::default() };
        App::new(&egui::Context::default(), cfg, Some(path.to_owned()))
    }

    fn open_file(path: &Path) -> Harness<'static, App> {
        let app = start_app(path);
        let mut ready = false;
        let mut harness = Harness::builder().with_size(vec2(1300.0, 800.0)).with_step_dt(1.0 / 60.0).build_ui_state(
            move |ui, app: &mut App| {
                if !ready {
                    theme::install_fonts(ui.ctx());
                    theme::apply(ui.ctx(), 1.0);
                    ready = true;
                    return;
                }
                app.update(ui);
            },
            app,
        );
        harness.run_steps(5);
        harness
    }

    #[test]
    fn a_long_list_shows_the_open_file() {
        let dir = project::unique_dir(&std::env::temp_dir(), "rustytex-ui-long");
        for i in 0..30 {
            fs::create_dir_all(dir.join(format!("folder{i:02}/more"))).unwrap();
            (0..12).for_each(|k| fs::write(dir.join(format!("folder{i:02}/more/part{k:02}.tex")), "x").unwrap());
        }
        fs::write(dir.join("article.tex"), "\\documentclass{article}\\begin{document}x\\end{document}").unwrap();
        let mut ui = open_file(&dir);
        ui.state_mut().compile_rx = None;
        ui.run_steps(60);
        let row = |ui: &Harness<App>, name: &str| ui.query_by_role_and_label(Role::ListItem, name).map(|r| r.rect());
        // Below 30 closed folders.
        assert!(row(&ui, "article.tex").is_some_and(|r| r.top() > 0.0 && r.bottom() < 800.0));
        assert!(row(&ui, "part00.tex").is_none());
        // Opening a file elsewhere opens its folders, and scrolls to it.
        assert!(ui.state_mut().select_file("folder17/more/part11.tex"));
        ui.run_steps(90);
        assert!(row(&ui, "part11.tex").is_some_and(|r| r.top() > 0.0 && r.bottom() < 800.0));
        assert!(row(&ui, "folder17").is_some());
        // Afterwards the list stays where the user puts it.
        assert!(!ui.state().show_row);
        ui.get_by_role_and_label(Role::ListItem, "folder17").click();
        ui.run_steps(60);
        assert!(row(&ui, "part11.tex").is_none() && !ui.state().show_row);
        let _ = fs::remove_dir_all(dir);
    }

    /// A document that was saved in a folder with thousands of other things.
    #[test]
    #[ignore]
    fn times_a_big_folder() {
        let dir = std::env::temp_dir().join("rustytex-big-folder");
        if !dir.exists() {
            for i in 0..40 {
                for j in 0..40 {
                    let folder = dir.join(format!("app{i}/part{j}"));
                    fs::create_dir_all(&folder).unwrap();
                    (0..20).for_each(|k| fs::write(folder.join(format!("file{k}.txt")), "Some text\n".repeat(200)).unwrap());
                }
            }
            fs::write(dir.join("article.tex"), "\\documentclass{article}\\begin{document}x\\end{document}").unwrap();
        }
        let start = Instant::now();
        let mut ui = open_file(&dir.join("article.tex"));
        println!("open: {:?}, {} items", start.elapsed(), ui.state().project.as_ref().unwrap().items.len());
        ui.run_steps(60);
        let start = Instant::now();
        ui.run_steps(20);
        println!("one frame: {:?}", start.elapsed() / 20);
        let start = Instant::now();
        ui.state_mut().project.as_mut().unwrap().refresh();
        println!("refresh: {:?}", start.elapsed());
        assert!(ui.query_by_role_and_label(Role::ListItem, "article.tex").is_some());
    }

    #[test]
    fn a_chapter_opens_with_its_document() {
        let base = project::unique_dir(&std::env::temp_dir(), "rustytex-ui-whole");
        fs::create_dir_all(base.join("Rapport/chapitres")).unwrap();
        fs::create_dir_all(base.join("alone")).unwrap();
        let whole = "\\documentclass{report}\n\\begin{document}\nHello\n\\include{chapitres/un}\n\\end{document}\n";
        fs::write(base.join("Rapport/mon rapport.tex"), whole).unwrap();
        fs::write(base.join("Rapport/chapitres/un.tex"), "\\chapter{One}\n\nThe first line.\n").unwrap();
        fs::write(base.join("alone/a.tex"), "\\section{Alone}\nLe texte et la figure.\n").unwrap();
        let files = |app: &App| {
            let p = app.project.as_ref().unwrap();
            (p.name(), p.active.clone().unwrap(), p.document().unwrap())
        };
        let name = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
        // By double-clicking the chapter, and by opening the folder with the chapters.
        let app = start_app(&base.join("Rapport/chapitres/un.tex"));
        assert_eq!(files(&app), name("Rapport", "chapitres/un.tex", "mon rapport.tex"));
        let app = start_app(&base.join("Rapport/chapitres"));
        assert_eq!(files(&app), name("Rapport", "mon rapport.tex", "mon rapport.tex"));
        assert!(app.toast.as_ref().is_some_and(|(text, error, _)| text.contains("“chapitres” belongs to") && !error));

        // The document may also be further down.
        let mut ui = open_file(&base);
        let document = base.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(files(ui.state()), name(&document, "Rapport/mon rapport.tex", "Rapport/mon rapport.tex"));
        if ui.state().texbin.is_some() {
            let wait = |ui: &mut Harness<App>| {
                let start = Instant::now();
                while ui.state().compile_rx.is_some() && start.elapsed() < Duration::from_secs(90) {
                    std::thread::sleep(Duration::from_millis(20));
                    ui.run_steps(1);
                }
                assert!(ui.state().compile_rx.is_none(), "timed out");
            };
            wait(&mut ui);
            assert!(ui.state().errors.is_empty(), "{:?}", ui.state().errors);
            assert_eq!(ui.state().pdf.as_ref().unwrap().pages.len(), 2);
            // Between the chapter and the PDF.
            assert!(ui.state_mut().select_file("Rapport/chapitres/un.tex"));
            ui.run_steps(3);
            ui.state_mut().cursor = (3, 1);
            ui.state_mut().show_in_pdf(true);
            let (page, area, _) = ui.state().pdf.as_ref().unwrap().flash.unwrap();
            assert_eq!(page, 1);
            assert!(ui.state_mut().select_file("alone/a.tex"));
            ui.state_mut().show_in_source(1, area.left + 30.0, (area.top + area.bottom) / 2.0);
            assert_eq!(files(ui.state()).1, "Rapport/chapitres/un.tex");
            // A mistake in the chapter names the file, and can be repaired.
            write(&mut ui, "\\chapter{One}\n\n\\textbff{x}\n");
            ui.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
            ui.run_steps(2);
            wait(&mut ui);
            let problem = ui.state().errors[0].clone();
            assert_eq!(problem.place, Some(("Rapport/chapitres/un.tex".to_owned(), 3)));
            ui.state_mut().repair(&problem.fix.unwrap());
            assert_eq!(buffer(&ui), "\\chapter{One}\n\n\\textbf{x}\n");
        }

        // A part without any document gets one answer instead of many errors.
        let mut ui = open_file(&base.join("alone"));
        assert!(ui.state().compile_rx.is_none());
        let problems = ui.state().errors.clone();
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].title, "This is only a part of a document");
        ui.get_by_label("Make it a document").click();
        ui.run_steps(3);
        let text = fs::read_to_string(base.join("alone/a.tex")).unwrap();
        assert_eq!(text, "\\documentclass[12pt,a4paper]{article}\n\\usepackage[french]{babel}\n\n\\begin{document}\n\n\\section{Alone}\nLe texte et la figure.\n\n\\end{document}\n");
        assert_eq!(ui.state().compile_rx.is_some(), ui.state().texbin.is_some());
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn files_and_folders_open_by_clicking() {
        let (dir, mut ui) = open_app("files");
        ui.get_by_role_and_label(Role::ListItem, "intro.tex").click();
        ui.run_steps(5);
        assert_eq!(ui.state().project.as_ref().unwrap().active.as_deref(), Some("parts/intro.tex"));
        ui.get_by_label("parts").click();
        ui.run_steps(60);
        assert!(ui.query_by_role_and_label(egui::Role::ListItem, "intro.tex").is_none(), "the folder should be closed");
        ui.get_by_label("parts").click();
        ui.run_steps(60);
        assert!(ui.query_by_role_and_label(egui::Role::ListItem, "intro.tex").is_some(), "the folder should be open");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn clicking_a_problem_moves_the_cursor_to_its_line() {
        let (dir, mut ui) = open_app("problem");
        ui.state_mut().errors = vec![crate::help::Problem { place: Some(("main.tex".into(), 3)), .."Something is wrong".into() }];
        ui.state_mut().show_log = true;
        ui.run_steps(60);
        ui.get_by_label("Something is wrong").click();
        ui.run_steps(10);
        assert_eq!(ui.state().cursor, (3, 1));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_problem_is_repaired_with_one_click() {
        let (dir, mut ui) = open_app("repair");
        let change =
            |file: &str, old: &str, new: &str| crate::help::Change::Line { file: file.into(), line: 1, old: old.into(), new: new.into() };
        let fix = |label: &str, change| Some(crate::help::Fix { label: label.into(), change });
        let problems = [
            crate::help::Problem { fix: fix("Repair two", change("main.tex", "two", "deux")), .."Here".into() },
            crate::help::Problem { fix: fix("Repair hello", change("parts/intro.tex", "Hello", "Salut")), .."Elsewhere".into() },
        ];
        ui.state_mut().errors = problems.to_vec();
        ui.state_mut().show_log = true;
        ui.run_steps(30);
        ui.get_by_label("Repair two").click();
        ui.run_steps(3);
        assert_eq!(buffer(&ui), "one\ndeux\nthree\nfour\n");
        ui.state_mut().errors = problems.to_vec();
        ui.state_mut().show_log = true;
        ui.run_steps(30);
        ui.get_by_label("Repair hello").click();
        ui.run_steps(3);
        assert_eq!(fs::read_to_string(dir.join("parts/intro.tex")).unwrap(), "Salut\n");
        ui.state_mut().errors = problems.to_vec();
        ui.run_steps(5);
        ui.get_by_label("This does not help? Report a problem").click();
        ui.run_steps(5);
        assert!(matches!(&ui.state().dialog, Dialog::Report(text) if text.contains("rustyteX") && !text.contains(&*dir.to_string_lossy())));
        ui.get_by_label("Cancel").click();
        ui.run_steps(3);
        assert!(matches!(ui.state().dialog, Dialog::None));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn mouse_wheel_scrolls_through_all_pages() {
        let (dir, mut ui) = open_app("wheel");
        let pages = vec![PageInfo { width: 595.0, height: 842.0 }; 5];
        ui.state_mut().pdf = Some(PdfState::with_pages(Vec::new(), pages));
        ui.run_steps(5);
        let mut seen = vec![0];
        for _ in 0..200 {
            ui.event(egui::Event::PointerMoved(pos2(1000.0, 400.0)));
            ui.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, -1.0),
                source: egui::MouseWheelSource::Unknown,
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            });
            ui.run_steps(3);
            let page = ui.state().pdf.as_ref().unwrap().page;
            if seen.last() != Some(&page) {
                seen.push(page);
            }
        }
        assert_eq!(seen, [0, 1, 2, 3, 4]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_pdf_stays_at_its_place_after_compiling() {
        let (dir, mut ui) = open_app("place");
        let compiled = |ui: &mut Harness<App>, texts: &str| {
            let texts: Vec<&str> = texts.split(' ').collect();
            let document = crate::pdf::Document::open(crate::pdf::tests::sample(&texts, "ABCDEF")).unwrap();
            let result = CompileResult { ok: true, status: 0, passes: 1, log: String::new(), pdf: None, sync: None, elapsed_ms: 900 };
            let (send, receive) = mpsc::channel();
            ui.state_mut().compile_rx = Some(receive);
            send.send(News::Done(Box::new((result, Vec::new(), Some(Ok(document)))))).unwrap();
            ui.run_steps(8);
        };
        let place = |ui: &Harness<App>| ui.state().pdf.as_ref().map(|pdf| (pdf.page, pdf.offset.y.round())).unwrap();
        compiled(&mut ui, "a b c d e f g h i");
        assert_eq!(place(&ui), (0, 0.0));
        for _ in 0..20 {
            ui.event(egui::Event::PointerMoved(pos2(1000.0, 400.0)));
            ui.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, -1.0),
                source: egui::MouseWheelSource::Unknown,
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            });
            ui.run_steps(3);
        }
        ui.run_steps(30);
        let before = place(&ui);
        assert!(before.0 > 0, "{before:?}");
        for texts in ["a b c d e f g h i", "a X c Y e f g h i", "a X c Y e f g h i j k"] {
            compiled(&mut ui, texts);
            assert_eq!(place(&ui), before, "{texts}");
        }
        // A document that is shorter now shows its end.
        compiled(&mut ui, "a");
        assert_eq!(place(&ui).0, 0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn page_buttons_glide_through_the_document() {
        let (dir, mut ui) = open_app("pages");
        let pages = vec![PageInfo { width: 595.0, height: 842.0 }; 5];
        ui.state_mut().pdf = Some(PdfState::with_pages(Vec::new(), pages));
        ui.run_steps(5);
        ui.get_by_label("Next page").click();
        ui.run_steps(3);
        std::thread::sleep(Duration::from_secs_f32(GLIDE_TIME));
        ui.run_steps(5);
        assert_eq!(ui.state().pdf.as_ref().unwrap().page, 1);
        ui.get_by_label("Next page").click();
        ui.run_steps(3);
        let gliding = ui.state().pdf.as_ref().unwrap().glide.is_some();
        assert!(gliding, "the page should move smoothly");
        std::thread::sleep(Duration::from_secs_f32(GLIDE_TIME));
        ui.run_steps(5);
        let pdf = ui.state().pdf.as_ref().unwrap();
        assert_eq!(pdf.page, 2);
        assert!(pdf.glide.is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn welcome_page_lists_and_opens_recent_projects() {
        let (dir, mut ui) = open_app("welcome");
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        for _ in 0..2 {
            ui.key_press_modifiers(Modifiers::COMMAND, Key::W);
            ui.run_steps(5);
        }
        assert!(ui.state().project.is_none(), "closing should show the welcome page");
        for label in ["New project", "Open folder", "Import ZIP"] {
            assert!(ui.query_by_label(label).is_some(), "{label}");
        }
        ui.get_by_label(&name).click();
        ui.run_steps(5);
        assert_eq!(ui.state().project.as_ref().unwrap().root, dir);
        let _ = fs::remove_dir_all(dir);
    }

    fn buffer(ui: &Harness<App>) -> String {
        ui.state().project.as_ref().unwrap().buffer.clone()
    }

    /// Puts the cursor in the open file, after `text`.
    fn write(ui: &mut Harness<App>, text: &str) {
        let end = text.chars().count();
        ui.state_mut().project.as_mut().unwrap().buffer = text.into();
        ui.state_mut().text_changed();
        ui.state_mut().goto = Some(editor::Goto::Range(end..end, true));
        ui.run_steps(4);
    }

    fn type_text(ui: &mut Harness<App>, text: &str) {
        ui.event(Event::Text(text.into()));
        ui.run_steps(4);
    }

    #[test]
    fn many_tabs_stay_usable() {
        let (dir, mut ui) = open_app("many-tabs");
        let names: Vec<String> = (0..16).map(|i| format!("chapter {i:02}.tex")).collect();
        for name in &names {
            fs::write(dir.join(name), "x").unwrap();
            assert!(ui.state_mut().select_file(name));
        }
        std::thread::sleep(Duration::from_millis(220));
        ui.run_steps(30);
        let active = |ui: &Harness<App>| ui.state().project.as_ref().unwrap().active.clone().unwrap();
        let tab = |ui: &Harness<App>, i: usize| ui.get_by_role_and_label(Role::Tab, &names[i]).rect();
        let scroll = |ui: &mut Harness<App>, at: egui::Pos2, lines: f32| {
            ui.event(Event::PointerMoved(at));
            let (unit, source, phase) = (egui::MouseWheelUnit::Line, egui::MouseWheelSource::Unknown, egui::TouchPhase::Move);
            ui.event(Event::MouseWheel { unit, delta: vec2(0.0, lines), source, phase, modifiers: Modifiers::NONE });
            ui.run_steps(40);
        };
        // The last one was opened last, so it is in view. A click in its middle does not close it.
        let bar = egui::Rangef::new(tab(&ui, 15).right() - 400.0, tab(&ui, 15).right());
        for i in [14, 13, 15] {
            assert!(tab(&ui, i).width() > 90.0 && bar.contains(tab(&ui, i).center().x), "{:?}", tab(&ui, i));
            ui.get_by_role_and_label(Role::Tab, &names[i]).click();
            ui.run_steps(5);
            assert_eq!(active(&ui), names[i]);
        }
        assert_eq!(ui.state().project.as_ref().unwrap().tabs.len(), 17);
        // The wheel moves the tabs, up to the first one.
        let first = tab(&ui, 0).left();
        let inside = tab(&ui, 15).center();
        scroll(&mut ui, inside, 1.0);
        assert!(tab(&ui, 0).left() > first + 20.0);
        scroll(&mut ui, inside, 100.0);
        assert_eq!(ui.state().tab_scroll, 0.0);
        ui.get_by_role_and_label(Role::Tab, &names[0]).click();
        ui.run_steps(5);
        assert_eq!(active(&ui), names[0]);
        // Going to a hidden one shows it.
        assert!(ui.state_mut().select_file(&names[12]));
        ui.run_steps(40);
        assert!(bar.contains(tab(&ui, 12).center().x), "{:?}", tab(&ui, 12));
        // Fewer tabs fill the bar from the start again.
        for name in &names[2..] {
            ui.state_mut().close_tab(name);
        }
        ui.run_steps(40);
        assert_eq!(ui.state().tab_scroll, 0.0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn tabs_open_switch_and_close() {
        let (dir, mut ui) = open_app("tabs");
        let tabs = |ui: &Harness<App>| -> Vec<String> { ui.state().project.as_ref().unwrap().tabs.iter().map(|t| t.rel.clone()).collect() };
        let active = |ui: &Harness<App>| ui.state().project.as_ref().unwrap().active.clone();
        ui.get_by_role_and_label(Role::ListItem, "intro.tex").click();
        ui.run_steps(5);
        std::thread::sleep(Duration::from_millis(220));
        ui.run_steps(20);
        assert_eq!(tabs(&ui), ["main.tex", "parts/intro.tex"]);
        ui.key_press_modifiers(Modifiers::COMMAND, Key::Tab);
        ui.run_steps(3);
        assert_eq!(active(&ui).as_deref(), Some("main.tex"));
        ui.get_by_role_and_label(Role::Tab, "intro.tex").click();
        ui.run_steps(3);
        assert_eq!(active(&ui).as_deref(), Some("parts/intro.tex"));

        // Dragging a tab past its neighbor swaps them.
        let from = ui.get_by_role_and_label(Role::Tab, "intro.tex").rect().center();
        ui.event(Event::PointerMoved(from));
        ui.event(Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        for step in 0..12 {
            ui.event(Event::PointerMoved(from - vec2(step as f32 * 10.0, 0.0)));
            ui.run_steps(1);
        }
        let end = from - vec2(110.0, 0.0);
        ui.event(Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        ui.run_steps(20);
        assert_eq!(tabs(&ui), ["parts/intro.tex", "main.tex"]);

        ui.get_by_label("Close intro.tex").click();
        ui.run_steps(3);
        assert_eq!(active(&ui).as_deref(), Some("main.tex"));
        assert_eq!(tabs(&ui), ["main.tex"]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn unsaved_text_survives_switching_tabs() {
        let (dir, mut ui) = open_app("switch");
        write(&mut ui, "changed text");
        ui.get_by_role_and_label(Role::ListItem, "intro.tex").click();
        ui.run_steps(5);
        assert_eq!(fs::read_to_string(dir.join("main.tex")).unwrap(), "changed text");
        ui.key_press_modifiers(Modifiers::COMMAND, Key::Tab);
        ui.run_steps(3);
        assert_eq!(buffer(&ui), "changed text");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn completion_inserts_commands_and_environments() {
        let (dir, mut ui) = open_app("complete");
        write(&mut ui, "\\label{sec:first}\n");
        type_text(&mut ui, "\\beg");
        assert!(ui.query_by_label("\\begin").is_some(), "the list should be open");
        ui.key_press(Key::Enter);
        ui.run_steps(4);
        type_text(&mut ui, "itemi");
        assert_eq!(buffer(&ui), "\\label{sec:first}\n\\begin{itemi}");
        ui.key_press(Key::Tab);
        ui.run_steps(4);
        assert_eq!(buffer(&ui), "\\label{sec:first}\n\\begin{itemize}\n  \\item \n\\end{itemize}");
        type_text(&mut ui, "see \\ref");
        ui.key_press(Key::Enter);
        ui.run_steps(4);
        // The labels of the project are offered right away.
        ui.key_press(Key::Enter);
        ui.run_steps(4);
        assert!(buffer(&ui).contains("\\item see \\ref{sec:first}\n"), "{}", buffer(&ui));
        ui.key_press(Key::Enter);
        ui.run_steps(4);
        assert!(
            buffer(&ui).contains("{sec:first\n}") || buffer(&ui).contains("{sec:first}\n  \\item "),
            "Enter should work normally again"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn finds_and_replaces_in_the_file() {
        let (dir, mut ui) = open_app("find");
        write(&mut ui, "One two one two one");
        ui.key_press_modifiers(Modifiers::COMMAND, Key::H);
        ui.run_steps(20);
        type_text(&mut ui, "one");
        ui.run_steps(5);
        assert!(ui.query_by_label("1 of 3").is_some());
        ui.key_press(Key::Enter);
        ui.run_steps(5);
        assert!(ui.query_by_label("2 of 3").is_some());
        ui.state_mut().find.with = "1".into();
        ui.get_by_label("Replace").click();
        ui.run_steps(5);
        assert_eq!(buffer(&ui), "One two 1 two one");
        ui.get_by_label("Replace all").click();
        ui.run_steps(5);
        assert_eq!(buffer(&ui), "1 two 1 two 1");
        ui.key_press(Key::Escape);
        ui.run_steps(30);
        assert!(!ui.state().find.open);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn replaces_in_the_whole_project_after_asking() {
        let (dir, mut ui) = open_app("project-find");
        write(&mut ui, "Hello there");
        ui.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
        ui.run_steps(20);
        type_text(&mut ui, "hello");
        ui.run_steps(30);
        assert!(ui.query_by_label("2 results in 2 files").is_some());
        ui.state_mut().find.replacing = true;
        ui.state_mut().find.with = "Bye".into();
        ui.run_steps(30);
        ui.get_by_label("Replace all").click();
        ui.run_steps(5);
        assert_eq!(fs::read_to_string(dir.join("parts/intro.tex")).unwrap(), "Hello\n", "must ask first");
        ui.get_all_by_label("Replace all").last().unwrap().click();
        ui.run_steps(5);
        assert_eq!(fs::read_to_string(dir.join("parts/intro.tex")).unwrap(), "Bye\n");
        assert_eq!(buffer(&ui), "Bye there");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn outline_and_palette_go_to_headings() {
        let (dir, mut ui) = open_app("outline");
        fs::write(dir.join("parts/intro.tex"), "text\n\\subsection{Details}\n").unwrap();
        ui.state_mut().project.as_mut().unwrap().refresh();
        write(&mut ui, "\\section{Start}\n\\input{parts/intro}\n");
        ui.run_steps(30);
        ui.get_by_label("Details").click();
        ui.run_steps(5);
        assert_eq!(ui.state().project.as_ref().unwrap().active.as_deref(), Some("parts/intro.tex"));
        assert_eq!(ui.state().cursor, (2, 1));

        ui.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::P);
        ui.run_steps(5);
        type_text(&mut ui, "start");
        ui.key_press(Key::Enter);
        ui.run_steps(5);
        assert!(ui.state().palette.is_none());
        assert_eq!(ui.state().project.as_ref().unwrap().active.as_deref(), Some("main.tex"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn focus_mode_hides_the_panels() {
        let (dir, mut ui) = open_app("focus");
        ui.key_press(Key::F11);
        ui.run_steps(60);
        assert!(ui.query_by_label("Files").is_none() && ui.query_by_label("Recompile").is_none());
        ui.key_press(Key::Escape);
        ui.run_steps(60);
        assert!(ui.query_by_label("Files").is_some() && ui.query_by_label("Recompile").is_some());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn presentation_turns_pages_and_returns() {
        let (dir, mut ui) = open_app("present");
        let pages = vec![PageInfo { width: 400.0, height: 300.0 }; 3];
        ui.state_mut().pdf = Some(PdfState::with_pages(Vec::new(), pages));
        ui.run_steps(3);
        ui.key_press(Key::F5);
        ui.run_steps(3);
        assert!(ui.query_by_label("Presentation").is_some() && ui.query_by_label("Files").is_none());
        for _ in 0..5 {
            ui.key_press(Key::Space);
            ui.run_steps(2);
        }
        ui.key_press(Key::Escape);
        ui.run_steps(3);
        std::thread::sleep(Duration::from_secs_f32(GLIDE_TIME));
        ui.run_steps(5);
        assert!(ui.query_by_label("Files").is_some());
        assert_eq!(ui.state().pdf.as_ref().unwrap().page, 2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn pinch_zoom_keeps_the_point_under_the_pointer() {
        let (dir, mut ui) = open_app("zoom");
        let pages = vec![PageInfo { width: 595.0, height: 842.0 }; 5];
        ui.state_mut().pdf = Some(PdfState::with_pages(Vec::new(), pages));
        ui.run_steps(5);
        ui.state_mut().pdf.as_mut().unwrap().go_to_page(2);
        ui.run_steps(2);
        std::thread::sleep(Duration::from_secs_f32(GLIDE_TIME));
        ui.run_steps(5);
        let at = pos2(1000.0, 400.0);
        let point = |ui: &Harness<App>| {
            let pdf = ui.state().pdf.as_ref().unwrap();
            let page = ui.get_by_label("Page 3").rect();
            ((at - page.min) / pdf.last_scale, pdf.last_scale)
        };
        let (before, old_scale) = point(&ui);
        ui.event(Event::PointerMoved(at));
        ui.event(Event::Zoom(1.5));
        ui.run_steps(60);
        let (after, scale) = point(&ui);
        assert!((scale / old_scale - 1.5).abs() < 0.02, "{old_scale} -> {scale}");
        assert!((after - before).length() < 2.0, "{before:?} -> {after:?}");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn spelling_marks_mistakes_and_corrects_them() {
        let (dir, mut ui) = open_app("spelling");
        ui.state_mut().cfg.spelling = Language::English;
        write(&mut ui, "The browwn fox. ");
        let start = Instant::now();
        while ui.state().misspelled.is_empty() && start.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(20));
            ui.run_steps(1);
        }
        assert_eq!(ui.state().misspelled.first(), Some(&(4..10)));
        let word = ui.get_by_role(Role::MultilineTextInput).rect();
        let at = pos2(word.left() + 54.0 + 6.0 * 8.4, word.top() + 20.0);
        for pressed in [true, false] {
            ui.event(Event::PointerMoved(at));
            ui.event(Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
            ui.run_steps(3);
        }
        ui.get_by_label("brown").click();
        ui.run_steps(5);
        assert_eq!(buffer(&ui), "The brown fox. ");
        assert!(ui.state().misspelled.is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn live_preview_compiles_and_links_code_with_pdf() {
        if find_texbin().is_none() {
            return;
        }
        let (dir, mut ui) = open_app("live");
        let wait = |ui: &mut Harness<App>, done: &dyn Fn(&App) -> bool| {
            let start = Instant::now();
            while !done(ui.state()) && start.elapsed() < Duration::from_secs(90) {
                std::thread::sleep(Duration::from_millis(20));
                ui.run_steps(1);
            }
            assert!(done(ui.state()), "timed out: {:?}", ui.state().errors);
        };
        fs::write(dir.join("parts/intro.tex"), "\n\nText from the other file.\n").unwrap();
        ui.state_mut().cfg.live_preview = true;
        let source =
            "\\documentclass{article}\n\\begin{document}\nFirst line.\n\n\\input{parts/intro}\n\\newpage\nLast page.\n\\end{document}\n";
        write(&mut ui, source);
        wait(&mut ui, &|app| app.pdf.is_some());
        assert_eq!(ui.state().pdf.as_ref().unwrap().pages.len(), 2);

        // From the code to the PDF.
        ui.state_mut().goto = Some(editor::Goto::Line(7));
        ui.run_steps(3);
        ui.key_press_modifiers(Modifiers::COMMAND, Key::J);
        ui.run_steps(2);
        let (page, area, _) = ui.state().pdf.as_ref().unwrap().flash.unwrap();
        assert_eq!(page, 1);

        // And back, by double-clicking the same place.
        ui.state_mut().goto = Some(editor::Goto::Line(1));
        std::thread::sleep(Duration::from_secs_f32(GLIDE_TIME));
        ui.run_steps(5);
        let scale = ui.state().pdf.as_ref().unwrap().last_scale;
        let at = ui.get_by_label("Page 2").rect().min + vec2(area.left + 30.0, (area.top + area.bottom) / 2.0) * scale;
        ui.event(Event::PointerMoved(at));
        for pressed in [true, false, true, false] {
            ui.event(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            ui.run_steps(1);
        }
        ui.run_steps(4);
        assert_eq!(ui.state().cursor.0, 7);

        // A mistake keeps the last good PDF and does not open the problem list.
        write(&mut ui, &source.replace("First", "\\firrst"));
        wait(&mut ui, &|app| !app.errors.is_empty());
        assert!(ui.state().pdf.is_some() && !ui.state().show_log);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn outdated_compilations_are_stopped() {
        if find_texbin().is_none() {
            return;
        }
        let (dir, mut ui) = open_app("outdated");
        let wait = |ui: &mut Harness<App>, done: &dyn Fn(&App) -> bool| {
            let start = Instant::now();
            while !done(ui.state()) && start.elapsed() < Duration::from_secs(60) {
                std::thread::sleep(Duration::from_millis(20));
                ui.run_steps(1);
            }
            assert!(done(ui.state()), "timed out: {:?}", ui.state().errors);
        };
        let document = |text: &str| format!("\\documentclass{{article}}\n\\begin{{document}}\n{text}\n\\end{{document}}\n");
        let endless = document("\\def\\x{\\x}\\x");
        // While typing, the new text replaces a compilation that has just begun.
        ui.state_mut().cfg.live_preview = true;
        write(&mut ui, &endless);
        wait(&mut ui, &|app| app.compile_rx.is_some());
        ui.state_mut().compile_took = Duration::from_secs(1000);
        write(&mut ui, &document("One"));
        wait(&mut ui, &|app| app.pdf.is_some());
        // The button compiles the current text, even if it was not saved yet.
        ui.state_mut().cfg.live_preview = false;
        ui.state_mut().pdf = None;
        write(&mut ui, &endless);
        ui.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
        ui.run_steps(2);
        assert!(ui.state().compile_rx.is_some());
        write(&mut ui, &document("Two"));
        ui.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
        wait(&mut ui, &|app| app.pdf.is_some());
        assert!(ui.state().errors.is_empty() && !ui.state().quiet);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_chapter_is_shown_before_the_rest() {
        let (dir, mut ui) = open_app("chapter-first");
        let document = |texts: &[&str]| crate::pdf::Document::open(crate::pdf::tests::sample(texts, "ABCDEF")).unwrap();
        let (send, receive) = mpsc::channel();
        let app = ui.state_mut();
        app.compile_rx = Some(receive);
        app.quiet = true;
        app.stopped = true;
        app.compile_took = Duration::from_secs(1);
        app.compile_started = Some(Instant::now() - Duration::from_secs(5));
        assert!(!app.should_stop());
        send.send(News::Pages(document(&["old", "new"]), None, Some(Duration::from_millis(400)))).unwrap();
        ui.run_steps(2);
        let app = ui.state_mut();
        assert_eq!(app.pdf.as_ref().unwrap().pages.len(), 2);
        // Newer text does not have to wait for the rest, but the rest gets its turn in the end.
        assert!(app.compile_rx.is_some() && app.should_stop());
        app.completed = Instant::now() - COMPLETE_EVERY;
        assert!(!app.should_stop());
        // An incomplete document cannot be saved.
        app.export_pdf();
        assert!(app.toast.take().unwrap().0.contains("still being compiled"));
        let result = CompileResult { ok: true, status: 0, passes: 1, log: String::new(), pdf: None, sync: None, elapsed_ms: 3500 };
        send.send(News::Done(Box::new((result, Vec::new(), Some(Ok(document(&["old", "new", "more"]))))))).unwrap();
        ui.run_steps(2);
        let app = ui.state();
        assert_eq!((app.pdf.as_ref().unwrap().pages.len(), app.compile_msg.as_str()), (3, "Compiled in 0.4 s (all pages: 3.5 s)"));
        assert!(app.compile_rx.is_none() && app.drafted.is_none());
        // A damaged picture: the pages are there, but the user has to know. Not while writing.
        for quiet in [true, false] {
            let app = ui.state_mut();
            let (send, receive) = mpsc::channel();
            (app.compile_rx, app.quiet, app.show_log) = (Some(receive), quiet, false);
            let result = CompileResult { ok: true, status: 0, passes: 1, log: String::new(), pdf: None, sync: None, elapsed_ms: 3500 };
            let found = vec![crate::help::Problem::from("LaTeX cannot read the picture a.png")];
            send.send(News::Done(Box::new((result, found, Some(Ok(document(&["old"]))))))).unwrap();
            ui.run_steps(2);
            let app = ui.state();
            assert_eq!((app.errors.len(), app.pdf.as_ref().unwrap().pages.len(), app.show_log), (1, 1, !quiet));
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn app_rests_when_nothing_happens() {
        let (dir, mut ui) = open_app("idle");
        let delay = |ui: &Harness<App>| ui.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        let settle = |ui: &mut Harness<App>| {
            for _ in 0..12 {
                std::thread::sleep(Duration::from_millis(60));
                ui.run_steps(10);
            }
        };
        let pages = vec![PageInfo { width: 595.0, height: 842.0 }; 5];
        ui.state_mut().pdf = Some(PdfState::with_pages(Vec::new(), pages));
        ui.state_mut().show_thumbs = true;
        settle(&mut ui);
        assert!(delay(&ui) > Duration::from_millis(50), "{:?}", ui.ctx.repaint_causes());

        ui.state_mut().pdf.as_mut().unwrap().go_to_page(2);
        settle(&mut ui);
        ui.key_press(Key::F5);
        ui.run_steps(3);
        settle(&mut ui);
        assert!(delay(&ui) > Duration::from_millis(50), "{:?}", ui.ctx.repaint_causes());
        ui.key_press(Key::Escape);
        settle(&mut ui);
        assert_eq!(ui.state().pdf.as_ref().unwrap().page, 2, "it should start and end on the page being read");
        assert!(delay(&ui) > Duration::from_millis(50), "{:?}", ui.ctx.repaint_causes());
        let _ = fs::remove_dir_all(dir);
    }

    const DOCUMENT: &str = "\\documentclass{article}\n\\begin{document}\nHello world\n\\end{document}\n";

    /// Opens the test project with a small document and the cursor in its text.
    fn open_document(name: &str, select: &str) -> (PathBuf, Harness<'static, App>) {
        let (dir, mut ui) = open_app(name);
        let project = ui.state_mut().project.as_mut().unwrap();
        project.buffer = DOCUMENT.into();
        ui.state_mut().text_changed();
        let start = DOCUMENT.find(select).unwrap();
        ui.state_mut().goto = Some(editor::Goto::Range(start..start + select.len(), true));
        ui.run_steps(5);
        (dir, ui)
    }

    fn source(ui: &Harness<App>) -> String {
        ui.state().project.as_ref().unwrap().buffer.clone()
    }

    #[test]
    fn toolbar_formats_the_selection() {
        let (dir, mut ui) = open_document("toolbar", "world");
        ui.get_by_label("Bold (Ctrl+B)").click();
        ui.run_steps(5);
        assert!(source(&ui).contains("Hello \\textbf{world}\n"), "{}", source(&ui));
        ui.key_press_modifiers(Modifiers::COMMAND, Key::B);
        ui.run_steps(5);
        assert_eq!(source(&ui), DOCUMENT, "the second time removes it");
        ui.key_press_modifiers(Modifiers::COMMAND, Key::I);
        ui.run_steps(5);
        ui.event(Event::Text("moon".into()));
        ui.run_steps(5);
        assert!(source(&ui).contains("Hello \\emph{moon}\n"), "typing replaces the selected word");
        ui.get_by_label("Text style").click();
        ui.run_steps(10);
        ui.get_by_label("Section").click();
        ui.run_steps(5);
        assert!(source(&ui).contains("\n\\section{Hello \\emph{moon}}\n"), "{}", source(&ui));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn symbols_are_searched_drawn_and_inserted() {
        let (dir, mut ui) = open_document("symbols", "Hello");
        ui.get_by_label("Symbols").click();
        ui.run_steps(40);
        ui.get_by_label("Search symbols").focus();
        ui.run_steps(3);
        ui.event(Event::Text("quaternions".into()));
        ui.run_steps(5);
        ui.get_by_label("\\mathbb{H}").click();
        ui.run_steps(5);
        assert!(source(&ui).contains("\\usepackage{amssymb}\n\\begin{document}\n$\\mathbb{H}$ world"), "{}", source(&ui));

        // Draw an arrow with the mouse.
        let pad = ui.get_by_label("Draw a symbol").rect();
        let at = |x: f32, y: f32| pad.min + vec2(x, y);
        for line in [[at(20.0, 70.0), at(75.0, 70.0), at(130.0, 71.0)], [at(108.0, 50.0), at(130.0, 70.0), at(108.0, 92.0)]] {
            let button =
                |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            ui.event(Event::PointerMoved(line[0]));
            ui.event(button(line[0], true));
            ui.run_steps(2);
            for pos in line {
                ui.event(Event::PointerMoved(pos));
                ui.run_steps(2);
            }
            ui.event(button(line[2], false));
            ui.run_steps(2);
        }
        assert!(ui.query_by_label("\\rightarrow").is_some(), "the drawing should look like an arrow");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn spreadsheet_cells_are_pasted_into_a_table() {
        let (dir, mut ui) = open_document("table", "world");
        ui.get_by_label("Table").click();
        ui.run_steps(5);
        ui.event(Event::Paste("Name\tAge\nAda\t36\nLinus\t21\nGrace\t85\n".into()));
        ui.run_steps(5);
        ui.get_by_label("Caption").focus();
        ui.run_steps(3);
        ui.event(Event::Text("People".into()));
        ui.run_steps(3);
        ui.get_by_label("Add to document").click();
        ui.run_steps(5);
        let text = source(&ui);
        assert!(text.contains("\\usepackage{booktabs}") && text.contains("\\caption{People}"), "{text}");
        assert!(text.contains("Name & Age &  \\\\\n    \\midrule") && text.contains("Grace & 85 &"), "{text}");
        // The cursor is still in the table, so the button edits it now.
        let inside = text.find("Linus").unwrap();
        ui.state_mut().goto = Some(editor::Goto::Range(inside..inside, true));
        ui.run_steps(5);
        ui.get_by_label("Table").click();
        ui.run_steps(5);
        ui.get_by_label("Delete column 3").click();
        ui.run_steps(5);
        ui.get_by_label("Save").click();
        ui.run_steps(5);
        let text = source(&ui);
        assert!(text.contains("Grace & 85 \\\\") && text.matches("\\begin{table}").count() == 1, "{text}");
        assert_eq!(text.matches("booktabs").count(), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn pasted_images_are_saved_in_the_project() {
        let (dir, mut ui) = open_document("image", "world");
        let image = egui::ColorImage::filled([8, 6], egui::Color32::RED);
        ui.event(Event::PasteImage(std::sync::Arc::new(image)));
        ui.run_steps(5);
        let text = source(&ui);
        assert!(text.contains("\\usepackage{graphicx}") && text.contains("{images/image-1.png}"), "{text}");
        let saved = fs::read(dir.join("images/image-1.png")).unwrap();
        assert!(saved.starts_with(b"\x89PNG"));
        ui.event(Event::Text("A plot".into()));
        ui.run_steps(5);
        assert!(source(&ui).contains("\\caption{A plot}"), "the caption should be selected");
        let _ = fs::remove_dir_all(dir);
    }

    /// Waits for what the app does in the background, such as copying a picture.
    fn finish_work(ui: &mut Harness<App>) {
        let started = Instant::now();
        while ui.state().busy.is_some() {
            assert!(started.elapsed() < PATIENCE, "still busy");
            std::thread::sleep(Duration::from_millis(5));
            ui.run_steps(1);
        }
        ui.run_steps(3);
    }

    #[test]
    fn dropped_pictures_are_converted_and_turned() {
        #[derive(Debug)]
        struct Dropped(PathBuf);
        impl egui::DroppedFile for Dropped {
            fn path(&self) -> &std::path::Path {
                &self.0
            }

            fn bytes(&self) -> Result<Vec<u8>, String> {
                fs::read(&self.0).map_err(|e| e.to_string())
            }
        }
        let (dir, mut ui) = open_document("drop", "world");
        let other = dir.with_extension("elsewhere");
        fs::create_dir_all(&other).unwrap();
        image::RgbImage::new(4, 4).save(other.join("from a site.webp")).unwrap();
        fs::write(other.join("phone.jpg"), crate::images::tests::photo(6)).unwrap();
        fs::write(other.join("IMG_1.heic"), b"\0\0\0\x24ftypheic\0\0\0\0").unwrap();
        let drop = |ui: &mut Harness<App>, names: &[&str]| {
            ui.input_mut().dropped_files = names.iter().map(|name| std::sync::Arc::new(Dropped(other.join(name))) as _).collect();
            ui.run_steps(1);
            finish_work(ui);
        };
        drop(&mut ui, &["from a site.webp", "phone.jpg"]);
        let text = source(&ui);
        let places = ["{images/from-a-site.png}", "{images/phone.jpg}"]
            .map(|name| text.find(name).unwrap_or_else(|| panic!("{name} is not in {text}")));
        assert!(places[0] < places[1]);
        let photo = image::open(dir.join("images/phone.jpg")).unwrap();
        assert_eq!((photo.width(), photo.height()), (48, 80));
        drop(&mut ui, &["IMG_1.heic"]);
        assert_eq!(source(&ui), text);
        assert!(ui.state().toast.as_ref().is_some_and(|(message, error, _)| *error && message.contains("format of iPhones")));
        // The repair for a photo that was in the project before.
        fs::write(dir.join("old.jpg"), crate::images::tests::photo(8)).unwrap();
        ui.state_mut().repair(&crate::help::Fix { label: "Turn it".into(), change: crate::help::Change::Turn("old.jpg".into()) });
        let photo = image::open(dir.join("old.jpg")).unwrap();
        assert_eq!((photo.width(), photo.height()), (48, 80));
        let _ = fs::remove_dir_all(other);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn zip_files_are_exported_and_imported() {
        let (dir, mut ui) = open_app("zip");
        let zip = dir.with_extension("zip");
        let ctx = ui.ctx.clone();
        let message = |ui: &mut Harness<App>| {
            finish_work(ui);
            ui.state().toast.as_ref().map_or(String::new(), |(message, ..)| message.clone())
        };
        ui.state_mut().export_zip(dir.clone(), zip.clone(), &ctx);
        assert!(message(&mut ui).starts_with("Project exported to "));
        assert!(ui.state_mut().open_path(&zip, &ctx));
        assert_eq!(message(&mut ui), "Project imported from ZIP");
        let root = ui.state().project.as_ref().unwrap().root.clone();
        assert!(root.starts_with(dir.with_extension("imported")) && root.join("parts/intro.tex").is_file(), "{root:?}");
        // A file that is no ZIP file leaves everything as it is.
        fs::write(&zip, b"Rar!\x1a\x07\x01\x00").unwrap();
        assert!(ui.state_mut().open_path(&zip, &ctx));
        assert!(message(&mut ui).ends_with("it is a RAR file. Unpack it, then open the folder."));
        assert_eq!(ui.state().project.as_ref().unwrap().root, root);
        for name in ["zip", "imported"] {
            let path = dir.with_extension(name);
            let _ = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_window_that_cannot_open_is_explained() {
        let text = no_window(Some(&eframe::Error::AppCreation("no OpenGL { a: 1 }".into())));
        assert!(text.contains("Update the driver of your graphics card") && text.ends_with("no OpenGL)"), "{text}");
        assert!(no_window(None).contains("Install the newest version"));
    }

    #[test]
    fn formula_preview_follows_the_cursor() {
        if find_texbin().is_none() {
            return;
        }
        let (dir, mut ui) = open_document("formula", "world");
        ui.key_press_modifiers(Modifiers::COMMAND, Key::M);
        ui.run_steps(3);
        assert!(source(&ui).contains("$world$"));
        ui.state_mut().project.as_mut().unwrap().last_edit = None;
        let started = Instant::now();
        while !ui.state().tools.has_picture() {
            ui.run_steps(2);
            let formula = ui.state_mut().tools.formula("world");
            assert!(started.elapsed() < PATIENCE, "the formula should be rendered: {formula}");
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn project_is_committed_and_conflicts_are_reloaded() {
        let (dir, mut ui) = open_document("git", "world");
        let git = |args: &[&str]| std::process::Command::new("git").args(args).current_dir(&dir).output();
        if git(&["init", "-b", "main"]).is_err() {
            return;
        }
        git(&["config", "user.name", "Test"]).unwrap();
        git(&["config", "user.email", "test@example.com"]).unwrap();
        ui.state_mut().look_at_git();
        ui.run_steps(3);
        ui.get_by_label("GitHub: 2 files not committed").click();
        ui.run_steps(5);
        ui.get_by_role_and_label(Role::TextInput, "What did you change?").focus();
        ui.run_steps(3);
        ui.event(Event::Text("First version".into()));
        ui.run_steps(3);
        ui.get_by_label("Commit").click();
        for _ in 0..100 {
            ui.run_steps(2);
            std::thread::sleep(Duration::from_millis(30));
            if git(&["log", "--format=%s"]).unwrap().stdout == b"First version\n" {
                break;
            }
        }
        ui.run_steps(5);
        ui.state_mut().look_at_git();
        ui.run_steps(5);
        assert!(ui.query_by_label("No changes since the last commit.").is_some());
        assert_eq!(fs::read_to_string(dir.join("main.tex")).unwrap(), DOCUMENT, "the open file is saved first");
        // Another program changes the open file.
        fs::write(dir.join("main.tex"), "changed outside").unwrap();
        ui.state_mut().reload_from_disk();
        assert_eq!(source(&ui), "changed outside");
        // Text that is not saved yet is never replaced.
        ui.state_mut().project.as_mut().unwrap().buffer = "typing".into();
        fs::write(dir.join("main.tex"), "again").unwrap();
        ui.state_mut().reload_from_disk();
        assert_eq!(source(&ui), "typing");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn visual_editor_edits_the_same_text() {
        let (dir, mut ui) = open_document("visual", "world");
        let text = "\\documentclass{article}\n\\begin{document}\n\\section{Été}\nHello \\textbf{big} world\n\\begin{itemize}\n  \\item one\n\\end{itemize}\n\
            \\begin{tabular}{ll}\na & b \\\\\n\\end{tabular}\n\\end{document}\n";
        ui.state_mut().project.as_mut().unwrap().buffer = text.into();
        ui.state_mut().text_changed();
        ui.get_by_label("Visual editor").click();
        ui.run_steps(30);
        assert!(ui.state().cfg.visual);
        let caret = |ui: &mut Harness<App>, find: &str| {
            let text = source(ui);
            let at = text[..text.find(find).unwrap()].chars().count() + find.chars().count();
            ui.state_mut().goto = Some(editor::Goto::Range(at..at, true));
            ui.run_steps(5);
        };
        // Typing changes the source, and Enter continues the list.
        caret(&mut ui, "world");
        ui.event(Event::Text(" again".into()));
        ui.run_steps(5);
        assert!(source(&ui).contains("\\textbf{big} world again\n"));
        caret(&mut ui, "one");
        ui.key_press(Key::Enter);
        ui.run_steps(5);
        ui.event(Event::Text("two".into()));
        ui.run_steps(5);
        assert!(source(&ui).contains("  \\item one\n  \\item two\n\\end{itemize}"), "{}", source(&ui));
        // Going through the whole text with the arrow keys shows and hides markup without trouble.
        caret(&mut ui, "document");
        for _ in 0..source(&ui).chars().count() {
            ui.key_press(Key::ArrowRight);
            ui.run_steps(1);
        }
        assert_eq!(ui.state().caret, source(&ui).chars().count());
        ui.get_by_label("Visual editor").click();
        ui.run_steps(5);
        assert!(!ui.state().cfg.visual);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn offers_to_install_a_missing_package() {
        let (dir, mut ui) = open_document("package", "Hello");
        let texbin = dir.join("tex");
        fs::create_dir_all(&texbin).unwrap();
        ui.state_mut().texbin = Some(texbin.clone());
        ui.state_mut().packages.look("! LaTeX Error: File `lettrine.sty' not found.");
        ui.state_mut().show_log = true;
        ui.state_mut().bottom_tab = BottomTab::Problems;
        ui.run_steps(30);
        ui.get_by_label("This document needs lettrine");
        if !packages::has_dnf() {
            // Without a package manager there is nothing to click.
            assert!(ui.query_by_role_and_label(Role::Button, "Install").is_none());
        }
        // A package manager that always fails: the reason is shown and can be tried again.
        let tlmgr = if cfg!(windows) {
            ("tlmgr.bat", "@echo No connection\r\n@exit /b 1\r\n")
        } else {
            ("tlmgr", "#!/bin/sh\necho No connection\nexit 1\n")
        };
        fs::write(texbin.join(tlmgr.0), tlmgr.1).unwrap();
        #[cfg(unix)]
        fs::set_permissions(texbin.join(tlmgr.0), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        ui.run_steps(2);
        ui.get_by_role_and_label(Role::Button, "Install").click();
        let started = Instant::now();
        while ui.query_by_label("No connection").is_none() && started.elapsed() < PATIENCE {
            std::thread::sleep(Duration::from_millis(20));
            ui.run_steps(1);
        }
        ui.get_by_label("No connection");
        ui.get_by_role_and_label(Role::Button, "Try again");
        // Once the document compiles, the message is gone.
        ui.state_mut().packages.look("Output written on main.pdf");
        ui.run_steps(2);
        assert!(ui.query_by_label("This document needs lettrine").is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn pictures_open_in_a_viewer_and_can_be_inserted() {
        let (dir, mut ui) = open_document("picture", "world");
        fs::create_dir_all(dir.join("images")).unwrap();
        image::RgbImage::from_pixel(40, 20, image::Rgb([200, 30, 30])).save(dir.join("images/plot.png")).unwrap();
        fs::write(dir.join("images/broken.png"), "no picture").unwrap();
        ui.state_mut().project.as_mut().unwrap().refresh();
        let wait = |ui: &mut Harness<App>, label: &str| {
            let started = Instant::now();
            while started.elapsed() < PATIENCE {
                ui.run_steps(1);
                if ui.query_by_label(label).is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("{label} did not appear");
        };
        ui.run_steps(20);
        ui.get_by_role_and_label(Role::ListItem, "broken.png").click();
        wait(&mut ui, "This image cannot be shown");
        ui.get_by_role_and_label(Role::ListItem, "plot.png").click();
        wait(&mut ui, "40 × 20 pixels");
        // The document stays open behind it, and the picture goes to the cursor.
        ui.get_by_role_and_label(Role::Button, "Add to document").click();
        ui.run_steps(5);
        finish_work(&mut ui);
        assert!(source(&ui).contains("\\includegraphics") && source(&ui).contains("images/plot.png"), "{}", source(&ui));
        assert!(ui.state().picture.is_none());
        ui.get_by_role_and_label(Role::ListItem, "plot.png").click();
        wait(&mut ui, "40 × 20 pixels");
        ui.key_press(Key::Escape);
        ui.run_steps(3);
        assert!(ui.state().picture.is_none());
        // It has a tab of its own, which shows one picture after the other.
        let tabs = |ui: &Harness<App>| ui.state().project.as_ref().unwrap().tabs.iter().map(|t| t.rel.clone()).collect::<Vec<_>>();
        assert_eq!(tabs(&ui), ["main.tex", "images/plot.png"]);
        ui.get_by_role_and_label(Role::Tab, "plot.png").click();
        ui.run_steps(5);
        ui.get_by_role_and_label(Role::Button, "Show broken.png").click();
        ui.run_steps(5);
        assert_eq!(tabs(&ui), ["main.tex", "images/broken.png"]);
        ui.key_press(Key::ArrowRight);
        ui.run_steps(5);
        assert_eq!(ui.state().picture.as_deref(), Some("images/plot.png"));
        // The text can be closed while the picture stays, and the other way round.
        ui.state_mut().close_tab("main.tex");
        ui.run_steps(5);
        assert!(ui.state().project.as_ref().unwrap().active.is_none() && ui.state().picture.is_some());
        ui.key_press(Key::Escape);
        ui.run_steps(3);
        assert!(ui.state().picture.is_some(), "there is nothing else to show");
        assert!(ui.state_mut().select_file("main.tex"));
        ui.state_mut().close_tab("images/plot.png");
        ui.run_steps(5);
        assert_eq!(tabs(&ui), ["main.tex"]);
        assert!(ui.state().picture.is_none());
        ui.state_mut().close_tab("main.tex");
        ui.run_steps(5);
        assert!(tabs(&ui).is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn two_windows_write_together() {
        let (dir, mut ann) = open_document("ann", "world");
        ann.state_mut().save_active();
        let wake: collab::Wake = std::sync::Arc::new(|| {});
        let files = ann.state().files_for_test();
        let session = collab::host("Demo", "Ann", files, None, wake.clone()).unwrap();
        let port = session.invitation.address.rsplit(':').next().unwrap().to_owned();
        let address = session.invitation.to_string().replacen(&session.invitation.address, &format!("127.0.0.1:{port}"), 1);
        ann.state_mut().begin_session(session, true);
        let (other, mut ben) = open_app("ben");
        let session = collab::join(collab::Invitation::parse(&address).unwrap(), "Ben", wake).unwrap();
        ben.state_mut().begin_session(session, false);

        let both = |ann: &mut Harness<App>, ben: &mut Harness<App>, done: &dyn Fn(&App, &App) -> bool, what: &str| {
            let started = Instant::now();
            while started.elapsed() < PATIENCE {
                ann.run_steps(1);
                ben.run_steps(1);
                if done(ann.state(), ben.state()) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("{what}: {:?} / {:?}", source(ann), source(ben));
        };
        let text = |app: &App| app.project.as_ref().unwrap().buffer.clone();
        both(
            &mut ann,
            &mut ben,
            &|_, b| text(b) == DOCUMENT && b.project.as_ref().unwrap().root.ends_with("Demo (shared)") || text(b) == DOCUMENT,
            "opening",
        );
        let copy = ben.state().project.as_ref().unwrap().root.clone();
        assert!(copy != other && copy.join("parts/intro.tex").is_file());

        // Both type at the same time, at different places.
        let at = DOCUMENT.find("Hello").unwrap();
        ben.state_mut().goto = Some(editor::Goto::Range(at..at, true));
        ben.run_steps(5);
        ann.event(Event::Text("moon".into()));
        ben.event(Event::Text("Oh! ".into()));
        both(&mut ann, &mut ben, &|a, b| text(a).contains("Oh! Hello moon\n") && text(a) == text(b), "typing");
        // Undo takes back only what Ann wrote.
        ann.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        both(&mut ann, &mut ben, &|a, b| text(a).contains("Oh! Hello world\n") && text(a) == text(b), "undo");
        // Each sees where the other is.
        assert_eq!(ann.state().share.as_ref().unwrap().people.values().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Ben"]);
        // A picture that Ben adds appears in Ann's project, and changes in closed files are saved.
        ben.event(Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([4, 4], egui::Color32::RED))));
        both(&mut ann, &mut ben, &|a, b| dir.join("images/image-1.png").is_file() && text(a) == text(b), "picture");
        ben.state_mut().select_file("parts/intro.tex");
        ben.run_steps(3);
        ben.state_mut().project.as_mut().unwrap().buffer = "Changed by Ben\n".into();
        ben.state_mut().text_changed();
        both(&mut ann, &mut ben, &|_, _| fs::read_to_string(dir.join("parts/intro.tex")).unwrap() == "Changed by Ben\n", "closed file");
        // When Ann stops sharing, Ben keeps the copy.
        ann.state_mut().share = None;
        both(&mut ann, &mut ben, &|_, b| b.share.is_none(), "end");
        assert!(copy.join("images/image-1.png").is_file());
        for dir in [dir, other, copy] {
            let _ = fs::remove_dir_all(dir);
        }
    }

    /// Set RUSTYTEX_FUZZ to a number of seconds to look longer.
    #[test]
    fn a_malicious_host_cannot_break_the_window() {
        use collab::{any_message, Message, Session};
        let time = std::env::var("RUSTYTEX_FUZZ").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
        let started = Instant::now();
        let mut random: u64 = 88172645463325252;
        let mut dice = |sides: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % sides as u64) as usize
        };
        let (dir, mut ui) = open_app("malicious");
        // As in the app: a box instead of a character that no font has.
        ui.ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Tofu);
        let mut copies = Vec::new();
        let mut rounds = 0;
        while started.elapsed() < Duration::from_secs(time) || rounds == 0 {
            rounds += 1;
            let (session, host, sent) = Session::for_test();
            ui.state_mut().begin_session(session, false);
            ui.state_mut().cfg.visual = rounds % 2 == 0;
            host.send(Message::Welcome { id: 1, project: "Bad".into(), files: 1 }).unwrap();
            host.send(Message::File { path: "a.tex".into(), bytes: b"Hello".to_vec(), revision: 0 }).unwrap();
            for step in 0..60 {
                let text = ui.state().project.as_ref().unwrap().buffer.clone();
                for _ in 0..=dice(3) {
                    // Most of the time, do not end the session too soon.
                    let message = any_message(&mut dice, &text)
                        .filter(|m| step > 40 || matches!(m, Message::Edit { path, .. } | Message::Cursor { path, .. } if path == "a.tex"));
                    if let Some(message) = message {
                        let _ = host.send(message);
                        if step <= 40 {
                            break;
                        }
                    }
                }
                ui.run_steps(1);
                // What is typed here is never confirmed.
                while sent.try_recv().is_ok() {}
                let Some(share) = ui.state().share.as_ref() else { break };
                assert!(share.people.len() <= collab::MOST_PEOPLE);
            }
            if let Some(root) = ui.state().project.as_ref().map(|p| p.root.clone()).filter(|r| *r != dir) {
                copies.push(root);
            }
            ui.state_mut().share = None;
        }
        println!("{rounds} sessions");
        ui.state_mut().close_project();
        copies.dedup();
        for folder in copies.into_iter().chain([dir]) {
            let _ = fs::remove_dir_all(folder);
        }
    }

    #[test]
    fn a_file_that_is_not_shared_is_kept_when_a_guest_makes_one_with_its_name() {
        use collab::{Message, Session};
        let (dir, mut ui) = open_app("overwrite");
        fs::write(dir.join("old.tex"), b"caf\xe9").unwrap();
        let (session, host, _sent) = Session::for_test();
        ui.state_mut().begin_session(session, false);
        host.send(Message::Welcome { id: 1, project: "Mine".into(), files: 0 }).unwrap();
        ui.run_steps(2);
        let root = ui.state().project.as_ref().unwrap().root.clone();
        fs::write(root.join("old.tex"), b"caf\xe9").unwrap();
        // A file in the way of a folder is reported, but does not end the session.
        host.send(Message::File { path: "old.tex/x.tex".into(), bytes: Vec::new(), revision: 0 }).unwrap();
        host.send(Message::File { path: "old.tex".into(), bytes: b"new".to_vec(), revision: 0 }).unwrap();
        ui.run_steps(2);
        assert!(ui.state().share.is_some());
        assert_eq!(fs::read(root.join("old-mine.tex")).unwrap(), b"caf\xe9");
        assert_eq!(fs::read(root.join("old.tex")).unwrap(), b"new");
        for dir in [dir, root] {
            let _ = fs::remove_dir_all(dir);
        }
    }

    /// Typing must work at every place, also next to letters of several bytes.
    #[test]
    fn typing_in_formulas_keeps_the_window_open() {
        let (dir, mut ui) = open_document("typing", "world");
        // The app draws a box for letters that its fonts do not have; tests would stop.
        ui.ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Tofu);
        // Without TeX there would be no preview; here only its preparation matters.
        ui.state_mut().texbin = Some(dir.clone());
        for (text, typed) in [("$x|$", "é"), ("$\\text{|}$", "é"), ("$|aé$", "x"), ("$|x$-ième", ""), ("$|abc$-ième", ""), ("$|aé$", "→")]
        {
            let at = text.find('|').unwrap();
            let start = text[..at].chars().count();
            ui.state_mut().project.as_mut().unwrap().buffer = text.replace('|', "");
            ui.state_mut().text_changed();
            ui.state_mut().goto = Some(editor::Goto::Range(start..start, true));
            ui.run_steps(5);
            if typed.is_empty() {
                for _ in 0..3 {
                    ui.key_press(Key::Delete);
                    ui.run_steps(1);
                }
            } else {
                ui.event(Event::Text(typed.into()));
                ui.run_steps(3);
                assert_eq!(source(&ui), text.replace('|', typed));
            }
        }
        // Random keys, in the code and the visual editor.
        let mut random = crate::random_tests::Random(3);
        for round in 0..24 {
            ui.state_mut().cfg.visual = round % 2 == 1;
            ui.state_mut().project.as_mut().unwrap().buffer = random.text(30);
            ui.state_mut().text_changed();
            for _ in 0..12 {
                let count = source(&ui).chars().count();
                let (a, b) = (random.below(count + 1), random.below(count + 1));
                let end = if random.below(2) == 0 { a } else { b };
                ui.state_mut().goto = Some(editor::Goto::Range(a.min(end)..a.max(end), true));
                ui.run_steps(2);
                match random.below(6) {
                    0 => ui.key_press(Key::Backspace),
                    1 => ui.key_press(Key::Enter),
                    2 => ui.key_press(Key::Tab),
                    3 => ui.key_press_modifiers(Modifiers::COMMAND, Key::Z),
                    _ => ui.event(Event::Text(["é", "$", "\\be", "x", "→", "{", "👩‍👩‍👧"][random.below(7)].into())),
                }
                ui.run_steps(2);
            }
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn text_is_kept_when_saving_fails() {
        let (dir, mut ui) = open_document("fail", "world");
        assert!(ui.state_mut().save_active());
        // Another program changes the file while the user types.
        fs::write(dir.join("main.tex"), "from outside").unwrap();
        ui.state_mut().project.as_mut().unwrap().buffer = "mine".into();
        assert!(ui.state_mut().save_active());
        assert_eq!(fs::read_to_string(dir.join("main.tex")).unwrap(), "mine");
        let kept = |prefix: &str| -> Vec<String> {
            let name = format!("{}-{prefix}", dir.file_name().unwrap().to_string_lossy());
            let files = fs::read_dir(store::recovery_folder().unwrap()).into_iter().flatten().flatten();
            files.filter(|f| f.file_name().to_string_lossy().starts_with(&name)).map(|f| fs::read_to_string(f.path()).unwrap()).collect()
        };
        assert_eq!(kept("main-other"), ["from outside"]);
        // The file cannot be written any more.
        fs::remove_file(dir.join("main.tex")).unwrap();
        fs::create_dir(dir.join("main.tex")).unwrap();
        ui.state_mut().project.as_mut().unwrap().buffer = "written later".into();
        assert!(!ui.state_mut().save_active());
        assert!(kept("main").contains(&"written later".to_owned()));
        ui.state_mut().rescue_after_failure();
        let _ = fs::remove_dir_all(dir);
        let _ = fs::remove_dir_all(store::recovery_folder().unwrap());
    }

    #[test]
    fn a_failed_thread_does_not_block_the_window() {
        let (dir, mut ui) = open_app("thread");
        let pages = vec![PageInfo { width: 595.0, height: 842.0 }; 2];
        ui.state_mut().pdf = Some(PdfState::with_pages(Vec::new(), pages));
        ui.state_mut().compile_rx = Some(mpsc::channel().1);
        ui.run_steps(2);
        assert!(ui.state().compile_rx.is_none() && ui.state().errors[0].title.contains("Try again"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn table_is_found_again_when_the_text_moved() {
        let (dir, mut ui) = open_document("moved", "world");
        let table = "\\begin{tabular}{l}\na \\\\\n\\end{tabular}";
        ui.state_mut().project.as_mut().unwrap().buffer = format!("{table}é");
        ui.state_mut().edit_table_at(0);
        ui.run_steps(3);
        ui.state_mut().project.as_mut().unwrap().buffer = format!("ééé {table}é");
        ui.get_by_label("Save").click();
        ui.run_steps(3);
        assert!(
            source(&ui).starts_with("ééé \\begin{tabular}{l}\n  \\toprule") && source(&ui).ends_with("\\end{tabular}é"),
            "{}",
            source(&ui)
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn app_starts_on_the_welcome_page() {
        let cfg = Config { check_updates: false, last_project: Some(std::env::temp_dir()), ..Default::default() };
        assert!(App::new(&egui::Context::default(), cfg, None).project.is_none());
    }

    #[test]
    fn update_banner_can_be_dismissed() {
        let (dir, mut ui) = open_app("update");
        ui.state_mut().update = Some("9.9.9".into());
        ui.state_mut().show_update = true;
        ui.run_steps(40);
        assert!(ui.query_by_label("rustyteX 9.9.9 is available").is_some());
        ui.get_by_label("Later").click();
        ui.run_steps(60);
        assert!(ui.query_by_label("rustyteX 9.9.9 is available").is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn theme_switch_changes_colors_gradually() {
        let (dir, mut ui) = open_app("theme");
        ui.get_by_label("Dark theme").click();
        ui.run_steps(4);
        let halfway = ui.state().darkness;
        assert!(!ui.state().cfg.dark);
        assert!(halfway > 0.0 && halfway < 1.0, "{halfway}");
        ui.run_steps(60);
        assert_eq!(ui.state().darkness, 0.0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn new_file_dialog_creates_and_opens_a_file() {
        let (dir, mut ui) = open_app("dialog");
        ui.get_by_label("New file").click();
        ui.run_steps(30);
        match &mut ui.state_mut().dialog {
            Dialog::NewFile { name, .. } => *name = "notes/a.tex".into(),
            _ => panic!("the dialog did not open"),
        }
        ui.run_steps(2);
        ui.get_by_label("Create file").click();
        ui.run_steps(10);
        assert!(dir.join("notes/a.tex").is_file());
        assert_eq!(ui.state().project.as_ref().unwrap().active.as_deref(), Some("notes/a.tex"));
        let _ = fs::remove_dir_all(dir);
    }
}
