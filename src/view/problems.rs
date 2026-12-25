// Below the editor: the list of problems with their repairs, the log, and the search in all files.

use super::*;

impl App {
    pub fn bottom_panel(&mut self, ui: &mut egui::Ui) {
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
                        0 => t!("Problems").to_string(),
                        n => t!("Problems ({count})", count = n),
                    };
                    for (tab, label) in
                        [(BottomTab::Problems, problems.as_str()), (BottomTab::Log, t!("Log")), (BottomTab::Search, t!("Search results"))]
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
                        close = icon_button(ui, icon::CLOSE, t!("Close"), true).clicked();
                        if self.bottom_tab == BottomTab::Log && ui.button(t!("Copy")).clicked() {
                            ui.ctx().copy_text(self.log.clone());
                        }
                    });
                });
                egui::ScrollArea::vertical().id_salt(("bottom", self.bottom_tab)).auto_shrink([false, false]).show(ui, |ui| {
                    Frame::new().inner_margin(Margin { left: 12, right: 12, top: 2, bottom: 10 }).show(ui, |ui| match self.bottom_tab {
                        BottomTab::Problems => {
                            install |= self.packages.show(ui, p, self.texbin.as_deref());
                            if self.errors.is_empty() && self.packages.missing.is_none() {
                                ui.label(RichText::new(t!("No problems")).color(p.muted));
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
                                report = ui.link(RichText::new(t!("This does not help? Report a problem")).size(12.0)).clicked();
                            }
                        }
                        BottomTab::Search => {
                            let files = self.find.hits.iter().map(|h| &h.file).collect::<HashSet<_>>().len();
                            let text = match self.find.hits.len() {
                                0 => t!("No results").into(),
                                n => t!("{count} results in {files} files", count = n, files),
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
                            ui.label(RichText::new(t!("The log appears here after compiling")).color(p.muted));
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
        let not_read = |name: &str, e: std::io::Error| t!("Could not read {name}: {reason}.", name, reason = store::reason(&e));
        let not_saved = |name: &str, e: std::io::Error| t!("Could not save {name}: {reason}.", name, reason = store::reason(&e));
        let result = (|| -> Result<(), String> {
            if fix.change == Change::Encoding {
                for path in old_encodings(&root) {
                    let rel = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().into_owned();
                    let bytes = fs::read(&path).map_err(|e| not_read(&rel, e))?;
                    store::rescue(&root, &rel, "original", &bytes).ok_or(t!("Could not keep a copy of the old file."))?;
                    store::write(&path, decode(&bytes).0.as_bytes()).map_err(|e| not_saved(&rel, e))?;
                }
                return Ok(());
            }
            if let Change::Turn(photo) = &fix.change {
                let path = root.join(photo);
                let bytes = fs::read(&path).map_err(|e| not_read(photo, e))?;
                store::rescue(&root, photo, "original", &bytes).ok_or(t!("Could not keep a copy of the old photo."))?;
                return crate::images::convert(&path, &path);
            }
            if let Change::Picture { from, to, .. } = &fix.change {
                crate::images::convert(&root.join(from), &root.join(to))?;
            }
            let main = project.document().unwrap_or_default();
            let file = fix.change.file(&main).unwrap_or_default().to_owned();
            let gone = t!("The text has changed. Recompile and try again.");
            if project.active.as_ref() == Some(&file) {
                project.buffer = fix.change.apply(&project.buffer).ok_or(gone)?;
            } else {
                let path = root.join(&file);
                let text = read_text(&path).map_err(|e| not_read(&file, e))?;
                let new = fix.change.apply(&text).ok_or(gone)?;
                store::write(&path, new.as_bytes()).map_err(|e| not_saved(&file, e))?;
            }
            Ok(())
        })();
        project.refresh();
        self.text_changed();
        match result {
            Ok(()) => {
                self.toast(t!("Done: {what}", what = fix.label), false);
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
        let place = t!("{file},\u{a0}line\u{a0}{line}", file, line);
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
