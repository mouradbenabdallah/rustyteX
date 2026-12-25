// The left side of the window: the files of the project, and the outline of the document.

use super::*;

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
    pub fn file_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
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
                    new_file = icon_button(ui, icon::PLUS, t!("New file"), self.project.is_some()).clicked();
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add_space(14.0);
                        ui.label(semibold(t!("Files")));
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
                        0 => t!("This folder is empty"),
                        project::MOST_ITEMS.. => t!("There are more files. Put your document in a folder of its own."),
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
}

/// The headings of the document. Returns the file and line of a clicked one.
fn outline_list(ui: &mut egui::Ui, p: &Palette, project: &ProjectState, line: usize) -> Option<(String, usize)> {
    let mut clicked = None;
    ui.painter().hline(ui.max_rect().x_range(), ui.max_rect().top(), Stroke::new(1.0, p.border));
    ui.allocate_ui_with_layout(vec2(ui.available_width(), BAR_HEIGHT), Layout::left_to_right(Align::Center), |ui| {
        ui.add_space(14.0);
        ui.label(semibold(t!("Outline")));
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
            let title = if heading.title.is_empty() { t!("Untitled") } else { &heading.title };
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
