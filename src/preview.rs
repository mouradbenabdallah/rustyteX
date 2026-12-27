// The PDF preview: continuous pages, zoom, page thumbnails and full-screen presentation.

use std::time::Instant;

use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Frame, Id, Key, Layout, Margin, Modifiers, Rect, RichText, Sense,
    Stroke, StrokeKind, Vec2,
};

use super::*;
use crate::pdf::THUMB_PX;
use crate::theme::{self, icon, icon_button, semibold, Palette, ACCENT};
use crate::view::{ease_out, menu_item, BAR_HEIGHT};

pub const GLIDE_TIME: f32 = 0.32;
const FADE_TIME: f32 = 0.22;
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 5.0;
const THUMB_WIDTH: f32 = 78.0;
/// Space beside the pages, on both sides together.
const SIDE: f32 = 40.0;
const SLIDE_TIME: f32 = 0.35;

pub struct Presentation {
    page: usize,
    /// The page that slides out.
    from: usize,
    since: Instant,
    moved: Instant,
}

/// What the user did in the preview.
#[derive(Default)]
struct PreviewResult {
    /// Pictures that are missing, most important first.
    wanted: Vec<RenderKey>,
    /// Page and position of a double click, in PDF points.
    source: Option<(usize, f32, f32)>,
    /// Completed drag selection in the PDF, to sync with the editor.
    selection_done: Option<PdfSelection>,
    /// User asked to copy selected PDF text.
    copy_selection: bool,
}

impl App {
    pub fn pdf_panel(&mut self, ui: &mut egui::Ui) {
        let p = &self.colors();
        let mut export = false;
        let mut present = false;
        let mut result = PreviewResult::default();
        let mut open = self.show_pdf && !self.focus;
        egui::Panel::right("pdf_panel")
            .resizable(true)
            .default_size((ui.available_width() * 0.5).max(340.0))
            .min_size(320.0)
            .max_size((ui.available_width() - 300.0).max(320.0))
            .frame(Frame::new().fill(p.canvas))
            .show_collapsible(ui, &mut open, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                Frame::new().fill(p.chrome).inner_margin(Margin::symmetric(8, 0)).show(ui, |ui| {
                    let size = vec2(ui.available_width(), BAR_HEIGHT);
                    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                        ui.set_min_size(size);
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let Some(pdf) = self.pdf.as_mut() else {
                            ui.add_space(6.0);
                            ui.label(semibold(t!("Preview")));
                            return;
                        };
                        let last = pdf.pages.len() - 1;
                        if icon_button(ui, icon::SIDEBAR, t!("Page thumbnails"), true).clicked() {
                            self.show_thumbs = !self.show_thumbs;
                        }
                        if icon_button(ui, icon::UP, t!("Previous page"), pdf.page > 0).clicked() {
                            pdf.go_to_page(pdf.page - 1);
                        }
                        if icon_button(ui, icon::DOWN, t!("Next page"), pdf.page < last).clicked() {
                            pdf.go_to_page(pdf.page + 1);
                        }
                        ui.add_space(4.0);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let text = if ui.available_width() < 345.0 { t!("Export") } else { t!("Export PDF") };
                            export = ui.button(text).on_hover_text("Ctrl+E").clicked();
                            present = icon_button(ui, icon::PRESENT, t!("Present (F5)"), true).clicked();
                            ui.add_space(4.0);
                            if icon_button(ui, icon::PLUS, t!("Zoom in"), pdf.target_scale() < MAX_ZOOM).clicked() {
                                pdf.zoom_to(pdf.target_scale() * 1.2);
                            }
                            let label = format!("{:.0}%", pdf.last_scale * 100.0);
                            ui.menu_button(label, |ui| {
                                if menu_item(ui, t!("Fit width"), "") {
                                    pdf.zoom = Zoom::Fit;
                                    pdf.zooming = true;
                                }
                                for percent in [50, 75, 100, 125, 150, 200] {
                                    if menu_item(ui, &format!("{percent}%"), "") {
                                        pdf.zoom_to(percent as f32 / 100.0);
                                    }
                                }
                            });
                            if icon_button(ui, icon::MINUS, t!("Zoom out"), pdf.target_scale() > MIN_ZOOM).clicked() {
                                pdf.zoom_to(pdf.target_scale() / 1.2);
                            }
                            // The page number gets the space that is left.
                            let (number, count) = (pdf.page + 1, last + 1);
                            let font = egui::TextStyle::Body.resolve(ui.style());
                            let shown = [t!("{number} of {count}", number, count), format!("{number}/{count}"), number.to_string()]
                                .map(|text| ui.painter().layout_no_wrap(text, font.clone(), p.muted));
                            let room = ui.available_width();
                            if let Some(text) = shown.into_iter().find(|text| text.size().x <= room) {
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.label(text));
                            }
                        });
                    });
                });
                let line = ui.cursor().min.y;
                ui.painter().hline(ui.max_rect().x_range(), line, Stroke::new(1.0, p.border));
                ui.add_space(1.0);

                if let Some(pdf) = self.pdf.as_mut() {
                    let mut thumbs = self.show_thumbs;
                    let mut small = Vec::new();
                    egui::Panel::left("thumbnails")
                        .resizable(false)
                        .exact_size(THUMB_WIDTH + 34.0)
                        .frame(Frame::new().fill(p.chrome))
                        .show_collapsible(ui, &mut thumbs, |ui| small = thumbnails(ui, pdf, p));
                    result = pdf_pages(ui, pdf, p);
                    // The pages being read come first.
                    result.wanted.extend(small);
                    pdf.ask(std::mem::take(&mut result.wanted));
                    return;
                }
                let (title, text) = if self.texbin.is_none() {
                    (t!("TeX is not installed"), no_tex_help())
                } else if self.compile_rx.is_some() {
                    (t!("Compiling…"), "")
                } else if !self.errors.is_empty() {
                    (t!("The document did not compile"), t!("Fix the problems listed under the editor, then recompile."))
                } else {
                    (t!("No preview yet"), t!("Recompile to see the PDF here."))
                };
                ui.add_space(ui.available_height() * 0.38);
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.set_max_width(320.0);
                    ui.label(semibold(title).size(14.0));
                    ui.label(RichText::new(text).color(p.muted));
                });
            });
        if let Some((page, x, y)) = result.source {
            self.show_in_source(page, x, y);
        }
        if result.copy_selection {
            if let Some(pdf) = self.pdf.as_mut() {
                let text = pdf.selected_text();
                if !text.is_empty() {
                    ui.ctx().copy_text(text);
                }
            }
        }
        if let Some(sel) = result.selection_done {
            self.select_in_source(sel);
        }
        self.sync_editor_selection_to_pdf();
        if export {
            self.export_pdf();
        }
        if present {
            self.start_presentation(ui.ctx());
        }
    }

    /// Opens the source line that printed a place in the PDF.
    pub fn show_in_source(&mut self, page: usize, x: f32, y: f32) {
        let found = self
            .sync
            .as_ref()
            .and_then(|s| s.source_at(page, x, y))
            .and_then(|(file, line)| Some((latex::joined(&self.sync_folder, file)?, line)));
        let Some((file, line)) = found else {
            self.toast(t!("This place has no matching source line."), false);
            return;
        };
        if self.select_file(&file) {
            self.goto = Some(editor::Goto::Line(line));
        }
    }

    /// Highlights the source lines matching a drag selection in the PDF (without stealing focus).
    pub fn select_in_source(&mut self, sel: PdfSelection) {
        let (start, end) = ordered_sel(sel);
        let Some(sync) = self.sync.as_ref() else {
            return;
        };
        let a = sync.source_at(start.0, start.1, start.2);
        let b = sync.source_at(end.0, end.1, end.2);
        let Some((file, line_a)) = a.and_then(|(f, l)| Some((latex::joined(&self.sync_folder, f)?, l))) else {
            return;
        };
        let line_b =
            b.and_then(|(f, l)| Some((latex::joined(&self.sync_folder, f)?, l))).filter(|(f, _)| *f == file).map_or(line_a, |(_, l)| l);
        let (from_line, to_line) = (line_a.min(line_b), line_a.max(line_b));
        if self.select_file(&file) {
            if let Some(project) = self.project.as_ref() {
                if let Some(range) = line_char_range(&project.buffer, from_line, to_line) {
                    self.goto = Some(editor::Goto::Range(range, false));
                }
            }
        }
    }

    /// Mirrors the current editor text selection onto the PDF preview.
    fn sync_editor_selection_to_pdf(&mut self) {
        let (Some(project), Some(pdf)) = (self.project.as_ref(), self.pdf.as_mut()) else {
            return;
        };
        let Some(file) = project.active.as_deref() else {
            pdf.editor_highlight = None;
            return;
        };
        let Some(sel) = self.selection.as_ref().filter(|r| !r.is_empty()) else {
            pdf.editor_highlight = None;
            pdf.last_editor_sel = None;
            return;
        };
        let start_line = line_at_char(&project.buffer, sel.start);
        let end_line = line_at_char(&project.buffer, sel.end.saturating_sub(1).max(sel.start));
        let key = (file.to_owned(), start_line, end_line);
        if pdf.last_editor_sel.as_ref() == Some(&key) {
            return;
        }
        pdf.last_editor_sel = Some(key);
        let inside = if self.sync_folder.is_empty() {
            Some(file)
        } else {
            file.strip_prefix(self.sync_folder.as_str()).and_then(|r| r.strip_prefix('/'))
        };
        let area = inside.and_then(|rel| {
            let sync = self.sync.as_ref()?;
            let (p1, a1) = sync.place_of(rel, start_line)?;
            if let Some((_p2, a2)) = (end_line != start_line).then(|| sync.place_of(rel, end_line)).flatten().filter(|(p, _)| *p == p1) {
                Some((
                    p1,
                    synctex::Area {
                        left: a1.left.min(a2.left),
                        top: a1.top.min(a2.top),
                        right: a1.right.max(a2.right),
                        bottom: a1.bottom.max(a2.bottom),
                    },
                ))
            } else {
                Some((p1, a1))
            }
        });
        pdf.editor_highlight = area.filter(|(p, _)| *p < pdf.pages.len());
    }

    /// Scrolls the PDF to the line with the cursor. `explain` tells the user when that is impossible.
    pub fn show_in_pdf(&mut self, explain: bool) {
        let place = self.project.as_ref().and_then(|p| p.active.as_deref()).and_then(|file| {
            let inside =
                if self.sync_folder.is_empty() { file } else { file.strip_prefix(self.sync_folder.as_str())?.strip_prefix('/')? };
            self.sync.as_ref()?.place_of(inside, self.cursor.0)
        });
        match (place, self.pdf.as_mut()) {
            (Some((page, area)), Some(pdf)) if page < pdf.pages.len() => {
                self.show_pdf = true;
                pdf.reveal(page, area);
            }
            _ if explain => self.toast(t!("This line is not in the PDF yet. Recompile first."), false),
            _ => {}
        }
    }

    pub fn start_presentation(&mut self, ctx: &egui::Context) {
        let Some(pdf) = self.pdf.as_ref() else {
            self.toast(t!("Compile first to produce a PDF."), true);
            return;
        };
        let now = Instant::now();
        self.presentation = Some(Presentation { page: pdf.page, from: pdf.page, since: now, moved: now });
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
    }

    /// Shows one page at a time on the whole screen.
    pub fn present(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (Some(show), Some(pdf)) = (self.presentation.as_mut(), self.pdf.as_mut()) else {
            self.presentation = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            return;
        };
        let last = pdf.pages.len() - 1;
        let pressed = |keys: &[Key]| ctx.input_mut(|i| keys.iter().any(|k| i.consume_key(Modifiers::NONE, *k)));
        let mut target = show.page.min(last);
        if pressed(&[Key::ArrowRight, Key::ArrowDown, Key::PageDown, Key::Space, Key::Enter]) {
            target += 1;
        }
        if pressed(&[Key::ArrowLeft, Key::ArrowUp, Key::PageUp, Key::Backspace]) {
            target = target.saturating_sub(1);
        }
        if pressed(&[Key::Home]) {
            target = 0;
        }
        if pressed(&[Key::End]) {
            target = last;
        }
        let end = pressed(&[Key::Escape, Key::F5]);
        let mut wanted = Vec::new();
        egui::CentralPanel::default().frame(Frame::new().fill(Color32::BLACK)).show(ui, |ui| {
            let screen = ui.max_rect();
            let response = ui.interact(screen, Id::unique("presentation"), Sense::click());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, t!("Presentation")));
            if response.clicked() {
                target += 1;
            }
            if response.secondary_clicked() {
                target = target.saturating_sub(1);
            }
            let target = target.min(last);
            if target != show.page {
                show.from = show.page;
                show.page = target;
                show.since = Instant::now();
            }
            let ppp = ctx.pixels_per_point();
            let place = |page: usize| {
                let info = pdf.pages[page];
                let scale = (screen.width() / info.width).min(screen.height() / info.height);
                let size = vec2(info.width, info.height) * scale;
                (Rect::from_center_size(screen.center(), size), (page, render_width(info, scale, ppp)))
            };
            let t = ease_out(show.since.elapsed().as_secs_f32() / SLIDE_TIME);
            let direction = if show.page >= show.from { 1.0 } else { -1.0 };
            let draw = |page: usize, shift: f32| {
                let rect = place(page).0.translate(vec2(shift, 0.0));
                ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
                if let Some(texture) = pdf.textures.get(&page).map(|(_, t)| t).or(pdf.thumbs.get(&page)) {
                    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
                }
            };
            if t < 1.0 && show.from != show.page {
                draw(show.from.min(last), -direction * t * screen.width());
                draw(show.page, direction * (1.0 - t) * screen.width());
                ctx.request_repaint();
            } else {
                draw(show.page, 0.0);
            }
            // Prepare the neighbors so that turning the page never waits.
            let near = [Some(show.page), Some(show.page + 1), show.page.checked_sub(1), Some(show.page + 2)];
            wanted = near.into_iter().flatten().filter(|n| *n <= last).map(|n| place(n).1).filter(|key| !pdf.is_current(*key)).collect();
        });
        let now = show.page;
        pdf.page = now;
        pdf.forget_pictures(now.saturating_sub(2)..=now + 2);
        pdf.ask(wanted);
        if ctx.input(|i| i.pointer.delta() != Vec2::ZERO) {
            show.moved = Instant::now();
        }
        if show.moved.elapsed() > Duration::from_secs(2) {
            ctx.set_cursor_icon(egui::CursorIcon::None);
        } else {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if end {
            pdf.go_to_page(now);
            self.presentation = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
    }
}

impl PdfState {
    fn target_scale(&self) -> f32 {
        match self.zoom {
            Zoom::Fit => self.last_scale,
            Zoom::Custom(z) => z,
        }
    }

    fn zoom_to(&mut self, scale: f32) {
        self.zoom = Zoom::Custom(scale.clamp(MIN_ZOOM, MAX_ZOOM));
        self.zooming = true;
        self.anchor = None;
    }

    pub fn go_to_page(&mut self, page: usize) {
        let (tops, _) = page_column(&self.pages);
        self.jump = Some((tops[page.min(tops.len() - 1)] - PAGE_GAP, 0.0));
    }

    /// Scrolls to an area and highlights it for a moment.
    fn reveal(&mut self, page: usize, area: synctex::Area) {
        let (tops, _) = page_column(&self.pages);
        self.jump = Some((tops[page] + area.top, 0.35));
        self.flash = Some((page, area, Instant::now()));
    }
}

/// A column of small pages with a marker that slides to the page being read.
fn thumbnails(ui: &mut egui::Ui, pdf: &mut PdfState, p: &Palette) -> Vec<RenderKey> {
    let mut wanted = Vec::new();
    let mut go = None;
    egui::ScrollArea::vertical().id_salt("thumbs").auto_shrink([false, false]).show(ui, |ui| {
        let left = ui.max_rect().left() + (ui.max_rect().width() - THUMB_WIDTH) / 2.0;
        let marker = ui.painter().add(egui::Shape::Noop);
        ui.add_space(10.0);
        for i in 0..pdf.pages.len() {
            let info = pdf.pages[i];
            let height = THUMB_WIDTH * info.height / info.width;
            let (slot, response) = ui.allocate_exact_size(vec2(ui.available_width(), height + 28.0), Sense::click());
            let rect = Rect::from_min_size(pos2(left, slot.top() + 4.0), vec2(THUMB_WIDTH, height));
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t!("Go to page {number}", number = i + 1)));
            if i == pdf.page {
                // Follow the reading position, but only when it changes.
                if pdf.thumb_page != Some(i) {
                    pdf.thumb_page = Some(i);
                    ui.scroll_to_rect(slot, None);
                }
                let top = ui.min_rect().top();
                let y = ui.ctx().animate_value_with_time(Id::unique("thumb_marker"), rect.top() - top, 0.2) + top;
                let around = Rect::from_min_size(pos2(rect.left(), y), rect.size()).expand(4.0);
                let shape =
                    egui::epaint::RectShape::new(around, CornerRadius::same(4), p.selected, Stroke::new(2.0, ACCENT), StrokeKind::Inside);
                ui.painter().set(marker, shape);
            }
            if response.clicked() {
                go = Some(i);
            }
            if !ui.is_rect_visible(slot) {
                continue;
            }
            ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
            if let Some(texture) = pdf.thumbs.get(&i) {
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
            }
            if !pdf.thumbs_done.contains(&i) {
                wanted.push((i, THUMB_PX));
            }
            let color = if i == pdf.page { p.text } else { p.muted };
            let at = pos2(rect.center().x, rect.bottom() + 12.0);
            ui.painter().text(at, Align2::CENTER_CENTER, i + 1, FontId::proportional(11.0), color);
        }
    });
    if let Some(page) = go {
        pdf.go_to_page(page);
    }
    wanted
}

/// Draws the pages as one continuous column.
fn pdf_pages(ui: &mut egui::Ui, pdf: &mut PdfState, p: &Palette) -> PreviewResult {
    let (tops, column_height) = page_column(&pdf.pages);
    let widest = pdf.pages.iter().fold(1.0f32, |w, p| w.max(p.width));
    let view_rect = ui.available_rect_before_wrap();
    let view = view_rect.size();
    let fit = (view.x - SIDE).max(100.0) / widest;

    // Ctrl+wheel and pinching zoom towards the pointer.
    let pinch = ui.input(|i| i.zoom_delta());
    let pointer = ui.input(|i| i.pointer.hover_pos()).filter(|pos| view_rect.contains(*pos));
    if let (Some(pointer), true) = (pointer, pinch != 1.0) {
        pdf.zoom_to(pdf.target_scale() * pinch);
        pdf.anchor = Some(pointer - view_rect.min);
    }
    let target = match pdf.zoom {
        Zoom::Fit => fit,
        Zoom::Custom(z) => z,
    };
    let old = pdf.last_scale;
    let mut scale = target;
    if pdf.zooming {
        let dt = ui.input(|i| i.stable_dt).min(0.05);
        scale = old * (target / old).powf(1.0 - (-dt * 18.0).exp());
        if (scale / target - 1.0).abs() < 0.003 {
            scale = target;
            pdf.zooming = false;
        } else {
            ui.ctx().request_repaint();
        }
    }
    let margin = |scale: f32| ((view.x - widest * scale) / 2.0).max(SIDE / 2.0);
    let mut offset = pdf.offset;
    if scale != old {
        // Keep the point under the pointer still, or the middle when using the buttons.
        let middle = if pdf.zooming || scale == target && pdf.zoom != Zoom::Fit { view / 2.0 } else { vec2(view.x / 2.0, 0.0) };
        let anchor = pdf.anchor.unwrap_or(middle);
        offset.y = (offset.y + anchor.y) * scale / old - anchor.y;
        offset.x = (offset.x + anchor.x - margin(old)) * scale / old + margin(scale) - anchor.x;
        pdf.glide = None;
        pdf.scaled = Instant::now();
    }
    pdf.last_scale = scale;
    if !pdf.zooming {
        pdf.anchor = None;
    }
    let content = vec2((widest * scale + SIDE).max(view.x), column_height * scale);
    let end = (content - view).max(Vec2::ZERO);
    offset = offset.clamp(Vec2::ZERO, end);
    if let Some((y, from_top)) = pdf.jump.take() {
        let target = (y * scale - from_top * view.y).clamp(0.0, end.y);
        pdf.glide = Some((offset.y, target, Instant::now()));
    }
    if ui.input(|i| i.smooth_scroll_delta().y != 0.0 || i.pointer.any_down()) {
        pdf.glide = None;
    }
    if let Some((from, to, since)) = pdf.glide {
        let t = since.elapsed().as_secs_f32() / GLIDE_TIME;
        offset.y = from + (to - from) * ease_out(t);
        if t >= 1.0 {
            pdf.glide = None;
        }
        ui.ctx().request_repaint();
    }
    let ppp = ui.ctx().pixels_per_point();

    let mut area = egui::ScrollArea::both().id_salt("pdf_scroll").auto_shrink([false, false]);
    if (offset - pdf.offset).length() > 0.01 || pdf.textures.is_empty() {
        area = area.scroll_offset(offset);
    }
    let output = area.show_viewport(ui, |ui, viewport| {
        ui.set_min_size(content);
        let origin = ui.min_rect().min;
        // The page a third of the way down the view is the one being read.
        let reading = (viewport.min.y + viewport.height() / 3.0) / scale;
        pdf.page = tops.partition_point(|top| *top <= reading).saturating_sub(1);
        // Short last pages never reach that height, so the end of the document counts as well.
        if end.y > 0.0 && viewport.min.y >= end.y - 1.0 {
            pdf.page = tops.len() - 1;
        }

        let near = viewport.expand2(vec2(0.0, viewport.height()));
        let mut wanted: Vec<(f32, RenderKey)> = Vec::new();
        let (mut first, mut last) = (usize::MAX, 0);
        let mut source = None;
        let mut selection_done = None;
        let mut copy_selection = pdf.selection.is_some()
            && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)) || (i.modifiers.command && i.key_pressed(Key::C)));
        for i in 0..pdf.pages.len() {
            let info = pdf.pages[i];
            let size = vec2(info.width, info.height) * scale;
            let top = tops[i] * scale;
            if top + size.y < near.min.y || top > near.max.y {
                continue;
            }
            (first, last) = (first.min(i), i);
            let rect = Rect::from_min_size(origin + vec2((content.x - size.x) / 2.0, top), size);
            let key = (i, render_width(info, scale, ppp));
            let missing = !pdf.is_current(key);
            if missing && pdf.is_resizing(i) {
                ui.ctx().request_repaint_after(Duration::from_millis(30));
            } else if missing {
                let distance = (top + size.y / 2.0 - viewport.center().y).abs();
                wanted.push((distance, key));
            }
            ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            let since = pdf.textures.contains_key(&i).then(|| *pdf.shown.entry(i).or_insert_with(Instant::now));
            let shown = since.map_or(0.0, |since| ease_out(since.elapsed().as_secs_f32() / FADE_TIME));
            if shown < 1.0 {
                // The sharp page fades in over its old version or the small picture.
                if let Some(before) = pdf.previous.get(&i).or(pdf.thumbs.get(&i)) {
                    ui.painter().image(before.id(), rect, uv, Color32::WHITE);
                }
            }
            if let Some((_, texture)) = pdf.textures.get(&i) {
                if shown < 1.0 {
                    ui.ctx().request_repaint();
                } else {
                    pdf.previous.remove(&i);
                }
                ui.painter().image(texture.id(), rect, uv, Color32::WHITE.gamma_multiply(shown));
            } else if let Some((_, error)) = pdf.errors.get(&i) {
                let text = t!("Page {number} cannot be shown: {reason}", number = i + 1, reason = error);
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.0), theme::palette(false).error);
            }
            ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0, p.border), StrokeKind::Outside);

            if let Some((page, place, since)) = pdf.flash.filter(|(page, ..)| *page == i) {
                let age = since.elapsed().as_secs_f32();
                let strength = (age / 0.2).min(1.0).min((1.6 - age) / 0.5);
                if strength > 0.0 {
                    let min = rect.min + vec2(place.left, place.top) * scale;
                    let max = rect.min + vec2(place.right, place.bottom) * scale;
                    let mark = Rect::from_min_max(min, max).expand2(vec2(6.0, 3.0));
                    ui.painter().rect_filled(mark, CornerRadius::same(3), ACCENT.gamma_multiply(0.25 * strength));
                    ui.ctx().request_repaint();
                } else if age > 1.6 {
                    pdf.flash = None;
                }
                debug_assert_eq!(page, i);
            }
            if let Some((_page, place)) = pdf.editor_highlight.filter(|(page, _)| *page == i) {
                let min = rect.min + vec2(place.left, place.top) * scale;
                let max = rect.min + vec2(place.right, place.bottom) * scale;
                let mark = Rect::from_min_max(min, max).expand2(vec2(4.0, 2.0));
                ui.painter().rect_filled(mark, CornerRadius::same(3), ACCENT.gamma_multiply(0.16));
            }
            for glyph in pdf.selected_glyphs_on(i) {
                let min = rect.min + vec2(glyph.left, glyph.top) * scale;
                let max = rect.min + vec2(glyph.right, glyph.bottom) * scale;
                let mark = Rect::from_min_max(min, max);
                ui.painter().rect_filled(mark, CornerRadius::same(2), Color32::from_rgba_unmultiplied(66, 133, 244, 75));
            }
            let response = ui.interact(rect, Id::unique(("pdf_page", i)), Sense::click_and_drag());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, t!("Page {number}", number = i + 1)));
            if response.hovered() {
                if let Some(pos) = ui.input(|inp| inp.pointer.hover_pos()) {
                    let pt = (pos - rect.min) / scale;
                    if pdf.text_in(i).iter().any(|g| pt.x >= g.left && pt.x <= g.right && pt.y >= g.top && pt.y <= g.bottom) {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                    }
                }
            }
            if response.drag_started() {
                if let Some(at) = response.interact_pointer_pos() {
                    let at = (at - rect.min) / scale;
                    let pt = (i, at.x, at.y);
                    let shift = ui.input(|inp| inp.modifiers.shift);
                    if shift {
                        if let Some(sel) = &mut pdf.selection {
                            sel.focus = pt;
                        } else {
                            pdf.selection = Some(PdfSelection { anchor: pt, focus: pt });
                        }
                    } else {
                        pdf.selection = Some(PdfSelection { anchor: pt, focus: pt });
                    }
                }
            } else if response.dragged() {
                if let Some(at) = response.interact_pointer_pos() {
                    let at = (at - rect.min) / scale;
                    if let Some(sel) = &mut pdf.selection {
                        sel.focus = (i, at.x, at.y);
                    }
                }
            } else if response.drag_stopped() {
                if let Some(sel) = pdf.selection {
                    let dx = (sel.anchor.1 - sel.focus.1).abs();
                    let dy = (sel.anchor.2 - sel.focus.2).abs();
                    if sel.anchor.0 != sel.focus.0 || dx > 4.0 || dy > 4.0 {
                        selection_done = Some(sel);
                    }
                }
            } else if response.double_clicked() {
                if let Some(at) = response.interact_pointer_pos() {
                    let at = (at - rect.min) / scale;
                    source = Some((i, at.x, at.y));
                }
            } else if response.clicked() {
                pdf.selection = None;
            }
            if pdf.selection.is_some() {
                response.context_menu(|ui| {
                    if ui.button(t!("Copy")).clicked() {
                        copy_selection = true;
                        ui.close();
                    }
                });
            }
        }
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let wanted = wanted.into_iter().map(|(_, key)| key).collect();
        if first <= last {
            pdf.forget_pictures(first..=last);
        }
        PreviewResult { wanted, source, selection_done, copy_selection }
    });
    pdf.offset = output.state.clamped_offset();
    output.inner
}

fn line_at_char(text: &str, char_idx: usize) -> usize {
    text.chars().take(char_idx).filter(|&c| c == '\n').count() + 1
}

fn line_char_range(text: &str, from_line: usize, to_line: usize) -> Option<std::ops::Range<usize>> {
    let mut line = 1usize;
    let mut start = None;
    let mut end = None;
    let mut chars = 0usize;
    for ch in text.chars() {
        if line == from_line && start.is_none() {
            start = Some(chars);
        }
        if ch == '\n' {
            if line == to_line {
                end = Some(chars);
                break;
            }
            line += 1;
        }
        chars += 1;
    }
    let s = start?;
    let e = end.unwrap_or(chars);
    Some(s..e.max(s))
}
