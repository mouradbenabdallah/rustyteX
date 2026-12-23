// The main window: menus, file tree, editor, PDF preview, problems and status bar.

use std::time::{Duration, Instant};

use eframe::egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Frame, Id, Layout, Margin, Order, Rect, RichText,
    Sense, Stroke, StrokeKind,
};

use super::*;
use crate::highlight;
use crate::theme::{self, icon, icon_button, icon_font, primary_button, semibold, Palette, ACCENT};

const BAR_HEIGHT: f32 = 38.0;
const ROW_HEIGHT: f32 = 25.0;
const GLIDE_TIME: f32 = 0.32;
const FADE_TIME: f32 = 0.18;

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

fn menu_item(ui: &mut egui::Ui, text: &str, shortcut: &str) -> bool {
    let clicked = ui.add(egui::Button::new(text).shortcut_text(shortcut)).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// Splits "./main.tex:5: message" into the file, line and message.
fn problem_location(entry: &str) -> (Option<(&str, usize)>, &str) {
    let mut from = 0;
    while let Some(i) = entry[from..].find(':') {
        let colon = from + i;
        let rest = &entry[colon + 1..];
        if let Some((line, message)) = rest.split_once(':') {
            if let Ok(line) = line.trim().parse::<usize>() {
                return (Some((entry[..colon].trim_start_matches("./"), line)), message.trim());
            }
        }
        from = colon + 1;
    }
    (None, entry.trim_start_matches("! "))
}

/// One full-width row of the file tree.
fn tree_row(ui: &mut egui::Ui, p: &Palette, item: &TreeItem, collapsed: bool, selected: bool, height: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, &item.name));
    let usable = item.is_dir || is_text(&item.name);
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
        if collapsed { icon::FOLDER } else { icon::FOLDER_OPEN }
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
    fn colors(&self) -> Palette {
        theme::blend(self.darkness)
    }

    /// Moves the colors a step closer to the chosen theme.
    pub fn animate_theme(&mut self, ctx: &egui::Context) {
        let id = Id::unique("theme");
        let darkness = ctx.animate_bool_with_time_and_easing(id, self.cfg.dark, 0.28, egui::emath::easing::cubic_in_out);
        if darkness != self.darkness {
            self.darkness = darkness;
            theme::apply(ctx, darkness);
        }
    }

    fn switch_theme(&mut self) {
        self.cfg.dark = !self.cfg.dark;
        save_config(&self.cfg);
    }

    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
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
        egui::Panel::top("top_bar").exact_size(42.0).frame(frame).show(ui, |ui| {
            let title = self.project.as_ref().map(ProjectState::name).unwrap_or_default();
            ui.painter().text(ui.max_rect().center(), Align2::CENTER_CENTER, title, FontId::proportional(13.0), p.muted);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(4.0);
                let busy = self.compile_rx.is_some();
                let text = if busy { "Compiling…" } else { "Recompile" };
                if self.project.is_some() {
                    compile = primary_button(ui, !busy, text).on_hover_text("Ctrl+Enter").clicked();
                }
                if theme::theme_switch(ui, self.cfg.dark, self.darkness).clicked() {
                    self.switch_theme();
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
                        ui.separator();
                        if open && menu_item(ui, "Save", "Ctrl+S") {
                            action = Some(TopAction::Save);
                        }
                        if open && menu_item(ui, "Export PDF…", "Ctrl+E") {
                            action = Some(TopAction::ExportPdf);
                        }
                        if open && menu_item(ui, "Export project as ZIP…", "") {
                            action = Some(TopAction::ExportZip);
                        }
                        if open {
                            ui.separator();
                        }
                        if open && menu_item(ui, "Close project", "Ctrl+W") {
                            action = Some(TopAction::CloseProject);
                        }
                        if menu_item(ui, "Quit", "") {
                            action = Some(TopAction::Quit);
                        }
                    });
                    ui.menu_button("View", |ui| {
                        ui.set_min_width(210.0);
                        let open = self.project.is_some();
                        if open && menu_item(ui, if self.show_files { "Hide files" } else { "Show files" }, "Ctrl+B") {
                            self.show_files = !self.show_files;
                        }
                        if open && menu_item(ui, if self.show_log { "Hide log" } else { "Show log" }, "Ctrl+L") {
                            self.toggle_log();
                        }
                        if open {
                            ui.separator();
                        }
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

    fn change_font_size(&mut self, delta: f32) {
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
        egui::Panel::bottom("status_bar").exact_size(26.0).frame(frame).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let small = |text: String, color| RichText::new(text).size(12.0).color(color);
                if self.texbin.is_none() {
                    ui.label(small("TeX is not installed".into(), p.error)).on_hover_text(NO_TEX_HELP);
                } else if self.errors.is_empty() {
                    ui.label(small(self.compile_msg.clone(), p.muted));
                } else {
                    let n = self.errors.len();
                    let text = small(format!("{n} problem{}", if n == 1 { "" } else { "s" }), p.error);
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
        let mut open = self.show_files;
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
                egui::ScrollArea::vertical().id_salt("files_scroll").auto_shrink([false, false]).show(ui, |ui| {
                    for item in &project.items {
                        // A row is as tall as its most closed parent folder allows.
                        let mut openness = 1.0f32;
                        for (i, _) in item.rel.match_indices('/') {
                            let parent = &item.rel[..i];
                            let id = Id::unique(("folder", parent));
                            openness = openness.min(ctx.animate_bool_responsive(id, !project.collapsed.contains(parent)));
                        }
                        if openness <= 0.01 {
                            continue;
                        }
                        let selected = project.active.as_deref() == Some(item.rel.as_str());
                        let collapsed = project.collapsed.contains(&item.rel);
                        let row = ui.push_id(&item.rel, |ui| tree_row(ui, p, item, collapsed, selected, ROW_HEIGHT * openness));
                        if row.inner.clicked() {
                            clicked = Some((item.rel.clone(), item.is_dir));
                        }
                    }
                    if project.items.is_empty() {
                        ui.horizontal(|ui| {
                            ui.add_space(14.0);
                            ui.label(RichText::new("This folder is empty").color(p.muted));
                        });
                    }
                });
            });
        self.show_files = open;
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

    fn pdf_panel(&mut self, ui: &mut egui::Ui) {
        let p = &self.colors();
        let mut export = false;
        let mut want = None;
        egui::Panel::right("pdf_panel")
            .resizable(true)
            .default_size((ui.available_width() * 0.5).max(340.0))
            .min_size(320.0)
            .max_size((ui.available_width() - 300.0).max(320.0))
            .frame(Frame::new().fill(p.canvas))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                Frame::new().fill(p.chrome).inner_margin(Margin::symmetric(8, 0)).show(ui, |ui| {
                    let size = vec2(ui.available_width(), BAR_HEIGHT);
                    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                        ui.set_min_size(size);
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let Some(pdf) = self.pdf.as_mut() else {
                            ui.add_space(6.0);
                            ui.label(semibold("Preview"));
                            return;
                        };
                        let last = pdf.pages.len() - 1;
                        if icon_button(ui, icon::UP, "Previous page", pdf.page > 0).clicked() {
                            pdf.jump = Some(pdf.page - 1);
                        }
                        if icon_button(ui, icon::DOWN, "Next page", pdf.page < last).clicked() {
                            pdf.jump = Some(pdf.page + 1);
                        }
                        ui.add_space(4.0);
                        ui.label(RichText::new(format!("{} of {}", pdf.page + 1, last + 1)).color(p.muted));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            export = ui.button("Export PDF").clicked();
                            ui.add_space(8.0);
                            if icon_button(ui, icon::PLUS, "Zoom in", pdf.last_scale < 4.0).clicked() {
                                pdf.zoom = Zoom::Custom((pdf.last_scale * 1.15).min(4.0));
                            }
                            let label = format!("{:.0}%", pdf.last_scale * 100.0);
                            ui.menu_button(label, |ui| {
                                if menu_item(ui, "Fit width", "") {
                                    pdf.zoom = Zoom::Fit;
                                }
                                for percent in [50, 75, 100, 125, 150, 200] {
                                    if menu_item(ui, &format!("{percent}%"), "") {
                                        pdf.zoom = Zoom::Custom(percent as f32 / 100.0);
                                    }
                                }
                            });
                            if icon_button(ui, icon::MINUS, "Zoom out", pdf.last_scale > 0.25).clicked() {
                                pdf.zoom = Zoom::Custom((pdf.last_scale / 1.15).max(0.25));
                            }
                        });
                    });
                });
                let line = ui.cursor().min.y;
                ui.painter().hline(ui.max_rect().x_range(), line, Stroke::new(1.0, p.border));
                ui.add_space(1.0);

                if let Some(pdf) = self.pdf.as_mut() {
                    want = pdf_pages(ui, pdf, p);
                    return;
                }
                let (title, text) = if self.texbin.is_none() {
                    ("TeX is not installed", NO_TEX_HELP)
                } else if self.compile_rx.is_some() {
                    ("Compiling…", "")
                } else if !self.errors.is_empty() {
                    ("The document did not compile", "Fix the problems listed under the editor, then recompile.")
                } else {
                    ("No preview yet", "Recompile to see the PDF here.")
                };
                ui.add_space(ui.available_height() * 0.38);
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.set_max_width(320.0);
                    ui.label(semibold(title).size(14.0));
                    ui.label(RichText::new(text).color(p.muted));
                });
            });
        if self.render_want != want {
            self.render_want = want;
            self.render_want_since = Instant::now();
        }
        if export {
            self.export_pdf();
        }
    }

    fn bottom_panel(&mut self, ui: &mut egui::Ui) {
        let p = &self.colors();
        let mut open = self.show_log;
        let mut close = false;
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
                    for (tab, label) in [(BottomTab::Problems, problems.as_str()), (BottomTab::Log, "Log")] {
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
                            if self.errors.is_empty() {
                                ui.label(RichText::new("No problems").color(p.muted));
                            }
                            for entry in &self.errors {
                                if let Some(target) = problem_row(ui, p, entry) {
                                    goto = Some(target);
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
        self.show_log = open && !close;
        if let Some((file, line)) = goto {
            if self.select_file(&file) {
                self.goto_line = Some(line);
            }
        }
    }

    fn editor(&mut self, ui: &mut egui::Ui) {
        let p = &self.colors();
        egui::CentralPanel::default().frame(Frame::new().fill(p.editor)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let Some(project) = self.project.as_mut().filter(|project| project.active.is_some()) else {
                ui.add_space(ui.available_height() * 0.4);
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.label(semibold("No file open").size(14.0));
                    ui.label(RichText::new("Choose a file on the left, or create one.").color(p.muted));
                });
                return;
            };
            let name = project.active.clone().unwrap_or_default();
            let mut title_id = None;
            Frame::new().fill(p.chrome).show(ui, |ui| {
                let size = vec2(ui.available_width(), BAR_HEIGHT);
                ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_size(size);
                    ui.add_space(14.0);
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if let Some((folder, _)) = name.rsplit_once('/') {
                        ui.label(RichText::new(format!("{} / ", folder.replace('/', " / "))).color(p.muted));
                    }
                    title_id = Some(ui.label(name.rsplit('/').next().unwrap_or(&name)).id);
                    let unsaved = ui.ctx().animate_bool_responsive(Id::unique("unsaved"), project.dirty());
                    let (dot, response) = ui.allocate_exact_size(vec2(22.0, 10.0), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.0, p.muted.gamma_multiply(unsaved));
                    response.on_hover_text("Changes are saved automatically");
                });
            });
            let line = ui.cursor().min.y;
            ui.painter().hline(ui.max_rect().x_range(), line, Stroke::new(1.0, p.border));
            ui.add_space(1.0);

            let font = FontId::monospace(self.cfg.font_size);
            let digits = project.buffer.lines().count().max(1).to_string().len().max(3);
            let gutter = (digits as f32 * self.cfg.font_size * 0.6 + 30.0).min(120.0);
            let latex = [".tex", ".sty", ".cls", ".bib", ".ltx", ".def"].iter().any(|e| name.to_ascii_lowercase().ends_with(e));
            let goto = self.goto_line.take();
            let mut cursor = None;
            let mut changed = false;
            egui::ScrollArea::vertical().id_salt(("editor", &name)).auto_shrink([false, false]).show(ui, |ui| {
                let current_line = ui.painter().add(egui::Shape::Noop);
                let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, width: f32| {
                    let job = highlight::layout(text.as_str(), latex, font.clone(), p, width);
                    ui.fonts_mut(|fonts| fonts.layout_job(job))
                };
                let min_height = ui.available_height();
                let output = egui::TextEdit::multiline(&mut project.buffer)
                    .id_salt(("source", &name))
                    .frame(Frame::NONE.inner_margin(Margin { left: gutter as i8, right: 16, top: 10, bottom: 40 }))
                    .desired_width(f32::INFINITY)
                    .min_size(vec2(0.0, min_height))
                    .lock_focus(true)
                    .layouter(&mut layouter)
                    .show(ui);
                changed = output.response.changed();
                if let Some(id) = title_id {
                    output.response.response.clone().labelled_by(id);
                }
                let galley = &output.galley;
                let left = ui.max_rect().left();

                let mut active_y = None;
                if let Some(range) = output.cursor_range {
                    let caret = galley.pos_from_cursor(range.primary).translate(output.galley_pos.to_vec2());
                    active_y = Some(caret.center().y);
                    let band = Rect::from_x_y_ranges(ui.max_rect().x_range(), caret.y_range());
                    if range.is_empty() {
                        ui.painter().set(current_line, egui::epaint::RectShape::filled(band, 0.0, p.line));
                    }
                    cursor = Some(range.primary.index.0);
                }

                // Line numbers, only for the rows in view.
                let clip = ui.clip_rect();
                let mut number = 1;
                let mut starts_line = true;
                for row in &galley.rows {
                    let y = output.galley_pos.y + row.pos.y;
                    let height = row.row.size.y;
                    if starts_line {
                        if y + height >= clip.top() && y <= clip.bottom() {
                            let current = active_y.is_some_and(|a| a >= y && a <= y + height);
                            let color = if current { p.text } else { p.faint };
                            let at = pos2(left + gutter - 16.0, y + height / 2.0);
                            let size = FontId::monospace(self.cfg.font_size - 1.5);
                            ui.painter().text(at, Align2::RIGHT_CENTER, number, size, color);
                        }
                        number += 1;
                    }
                    starts_line = row.ends_with_newline;
                }

                if let Some(line) = goto {
                    let start = galley.job.text.split_inclusive('\n').take(line.saturating_sub(1)).map(|l| l.chars().count()).sum::<usize>();
                    let target = CCursor::new(start);
                    let mut state = output.state.clone();
                    state.cursor.set_char_range(Some(CCursorRange::one(target)));
                    state.store(ui.ctx(), output.response.id);
                    output.response.request_focus();
                    let rect = galley.pos_from_cursor(target).translate(output.galley_pos.to_vec2());
                    ui.scroll_to_rect(rect, Some(Align::Center));
                }
            });
            if changed {
                project.last_edit = Some(Instant::now());
            }
            if let Some(index) = cursor {
                let before = project.buffer.chars().take(index);
                self.cursor = before.fold((1, 1), |(line, column), c| if c == '\n' { (line + 1, 1) } else { (line, column + 1) });
            }
        });
    }

    fn show_toast(&mut self, ctx: &egui::Context) {
        let Some((message, error, since)) = self.toast.as_ref() else {
            return;
        };
        let p = &self.colors();
        let age = since.elapsed().as_secs_f32();
        let life = if *error { 6.0 } else { 2.5 };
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

/// One problem. Returns its file and line when clicked.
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

fn problem_row(ui: &mut egui::Ui, p: &Palette, entry: &str) -> Option<(String, usize)> {
    let (location, message) = problem_location(entry);
    // TeX prints the unknown command on a separate line.
    let message = message.replace(". — <recently read> ", ": ");
    let width = ui.available_width();
    let mut job = LayoutJob::default();
    job.wrap.max_width = width - 34.0;
    job.append(&message, 0.0, TextFormat::simple(FontId::proportional(13.0), p.text));
    if let Some((file, line)) = location {
        job.append(&format!("{file}, line {line}"), 12.0, TextFormat::simple(FontId::proportional(12.0), p.muted));
    }
    let galley = ui.painter().layout_job(job);
    let sense = if location.is_some() { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(width, galley.size().y + 8.0), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, entry));
    let hover = ui.ctx().animate_bool_responsive(response.id.with("hover"), response.hovered() && location.is_some());
    ui.painter().rect_filled(rect.expand2(vec2(4.0, 0.0)), CornerRadius::same(4), p.hover.gamma_multiply(hover));
    ui.painter().text(rect.left_top() + vec2(9.0, 12.0), Align2::CENTER_CENTER, icon::ERROR, icon_font(15.0), p.error);
    ui.painter().galley(rect.left_top() + vec2(26.0, 4.0), galley, p.text);
    let (file, line) = location?;
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked().then(|| (file.to_string(), line))
}

/// Shows all pages in one scrollable column. Only pages near the visible area are kept as
/// images. Returns the next page that needs rendering.
fn pdf_pages(ui: &mut egui::Ui, pdf: &mut PdfState, p: &Palette) -> Option<RenderKey> {
    let (tops, column_height) = page_column(&pdf.pages);
    let widest = pdf.pages.iter().fold(1.0f32, |w, p| w.max(p.width));
    let view = ui.available_size();
    let scale = match pdf.zoom {
        Zoom::Fit => (view.x - 40.0).max(100.0) / widest,
        Zoom::Custom(z) => z,
    };
    // Everything scales together, so scaling the offset keeps the same text in view.
    let mut offset = pdf.offset_y * scale / pdf.last_scale;
    if scale != pdf.last_scale {
        pdf.glide = None;
    }
    pdf.last_scale = scale;
    if let Some(page) = pdf.jump.take() {
        let target = (tops[page.min(tops.len() - 1)] - PAGE_GAP) * scale;
        let end = (column_height * scale - view.y).max(0.0);
        pdf.glide = Some((offset, target.min(end), Instant::now()));
    }
    if ui.input(|i| i.smooth_scroll_delta().y != 0.0 || i.pointer.any_down()) {
        pdf.glide = None;
    }
    if let Some((from, to, since)) = pdf.glide {
        let t = since.elapsed().as_secs_f32() / GLIDE_TIME;
        offset = from + (to - from) * ease_out(t);
        if t >= 1.0 {
            pdf.glide = None;
        }
        ui.ctx().request_repaint();
    }
    let ppp = ui.ctx().pixels_per_point();
    let content = vec2((widest * scale + 40.0).max(view.x), column_height * scale);

    let mut area = egui::ScrollArea::both().id_salt("pdf_scroll").auto_shrink([false, false]);
    if (offset - pdf.offset_y).abs() > 0.01 || pdf.textures.is_empty() {
        area = area.vertical_scroll_offset(offset);
    }
    let output = area.show_viewport(ui, |ui, viewport| {
        ui.set_min_size(content);
        let origin = ui.min_rect().min;
        // The page a third of the way down the view is the one being read.
        let reading = (viewport.min.y + viewport.height() / 3.0) / scale;
        pdf.page = tops.partition_point(|top| *top <= reading).saturating_sub(1);

        let near = viewport.expand2(vec2(0.0, viewport.height()));
        let mut wanted: Vec<(f32, RenderKey)> = Vec::new();
        for (i, info) in pdf.pages.iter().enumerate() {
            let size = vec2(info.width, info.height) * scale;
            let top = tops[i] * scale;
            if top + size.y < near.min.y || top > near.max.y {
                pdf.textures.remove(&i);
                pdf.shown.remove(&i);
                continue;
            }
            let rect = Rect::from_min_size(origin + vec2((content.x - size.x) / 2.0, top), size);
            let key = (i, render_width(*info, scale, ppp));
            if !pdf.is_current(key) {
                let distance = (top + size.y / 2.0 - viewport.center().y).abs();
                wanted.push((distance, key));
            }
            ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
            if let Some((_, texture)) = pdf.textures.get(&i) {
                let since = *pdf.shown.entry(i).or_insert_with(Instant::now);
                let shown = ease_out(since.elapsed().as_secs_f32() / FADE_TIME);
                if shown < 1.0 {
                    ui.ctx().request_repaint();
                }
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                ui.painter().image(texture.id(), rect, uv, Color32::WHITE.gamma_multiply(shown));
            } else if let Some((_, error)) = pdf.errors.get(&i) {
                let text = format!("Page {} cannot be shown: {error}", i + 1);
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.0), theme::palette(false).error);
            }
            ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0, p.border), StrokeKind::Outside);
        }
        wanted.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, key)| key)
    });
    pdf.offset_y = output.state.clamped_offset().y;
    output.inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_problem_locations() {
        assert_eq!(problem_location("./main.tex:5: Undefined control sequence."), (Some(("main.tex", 5)), "Undefined control sequence."));
        assert_eq!(problem_location("C:/a b/x.sty:12: Oops: again"), (Some(("C:/a b/x.sty", 12)), "Oops: again"));
        assert_eq!(problem_location("! LaTeX Error: File `x' not found."), (None, "LaTeX Error: File `x' not found."));
    }

    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;

    fn open_app(name: &str) -> (PathBuf, Harness<'static, App>) {
        let dir = project::unique_dir(&std::env::temp_dir(), &format!("rustytex-ui-{name}"));
        fs::create_dir_all(dir.join("parts")).unwrap();
        fs::write(dir.join("main.tex"), "one\ntwo\nthree\nfour\n").unwrap();
        fs::write(dir.join("parts/intro.tex"), "Hello\n").unwrap();
        let ctx = egui::Context::default();
        let cfg = Config { check_updates: false, ..Default::default() };
        let mut app = App::new(&ctx, cfg, Some(dir.clone()));
        // These tests are about the window, not about compiling.
        app.compile_rx = None;
        app.show_log = false;
        app.errors.clear();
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
        (dir, harness)
    }

    #[test]
    fn files_and_folders_open_by_clicking() {
        let (dir, mut ui) = open_app("files");
        ui.get_by_label("intro.tex").click();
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
        ui.state_mut().errors = vec!["./main.tex:3: Something is wrong".into()];
        ui.state_mut().show_log = true;
        ui.run_steps(60);
        ui.get_by_label("./main.tex:3: Something is wrong").click();
        ui.run_steps(10);
        assert_eq!(ui.state().cursor, (3, 1));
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
        ui.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::W);
        ui.run_steps(5);
        assert!(ui.state().project.is_none(), "closing should show the welcome page");
        for label in ["New project", "Open folder", "Import ZIP"] {
            assert!(ui.query_by_label(label).is_some(), "{label}");
        }
        ui.get_by_label(&name).click();
        ui.run_steps(5);
        assert_eq!(ui.state().project.as_ref().unwrap().root, dir);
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
