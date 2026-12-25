// The page before a project is open, the pictures of the templates, and the note about a new version.

use super::*;
use crate::templates::{self, Template};

impl App {
    /// The first page: start something new or continue a recent project.
    pub fn welcome(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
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
                        ui.label(RichText::new(t!("Write LaTeX and read the PDF, offline.")).size(14.0).color(p.muted));
                        if self.texbin.is_none() {
                            ui.add_space(12.0);
                            ui.label(RichText::new(no_tex_help()).color(p.error));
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

    pub fn update_banner(&mut self, ui: &mut egui::Ui) {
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
                ui.label(semibold(t!("rustyteX {version} is available", version)));
                ui.label(RichText::new(t!("You have {version}", version = env!("CARGO_PKG_VERSION"))).color(p.muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    later = ui.button(t!("Later")).clicked();
                    if ui.button(t!("Download")).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(update::RELEASES_URL));
                    }
                });
            });
        });
        self.show_update = open && !later;
    }
}

/// Pictures of all templates to choose from.
pub struct Gallery {
    templates: Vec<Template>,
    /// The folder of the chosen one.
    chosen: String,
    pictures: HashMap<String, Option<egui::TextureHandle>>,
    /// When the user's own templates were looked up.
    looked: Instant,
}

impl Gallery {
    pub fn new(chosen: &str) -> Self {
        Self { templates: templates::all(), chosen: chosen.to_owned(), pictures: HashMap::new(), looked: Instant::now() }
    }

    pub fn chosen(&self) -> &Template {
        self.templates.iter().find(|t| t.id == self.chosen).unwrap_or(&self.templates[0])
    }

    /// Returns why the folder for the user's own templates could not be opened.
    pub fn show(&mut self, ui: &mut egui::Ui, height: f32) -> Result<(), String> {
        const COLUMNS: usize = 5;
        // Somebody may just have put a new one into the folder.
        if self.looked.elapsed() > Duration::from_secs(1) {
            *self = Self {
                templates: templates::all(),
                looked: Instant::now(),
                chosen: self.chosen.clone(),
                pictures: std::mem::take(&mut self.pictures),
            };
        }
        let mut result = Ok(());
        egui::ScrollArea::vertical().id_salt("templates").max_height(height).auto_shrink([false, true]).show(ui, |ui| {
            let gap = 10.0;
            ui.spacing_mut().item_spacing = vec2(gap, gap);
            let width = (ui.available_width() - 14.0 - gap * (COLUMNS - 1) as f32) / COLUMNS as f32;
            let picture = vec2(width, width * 1.18);
            // The last place is for adding one.
            for first in (0..=self.templates.len()).step_by(COLUMNS) {
                ui.horizontal(|ui| {
                    for place in first..(first + COLUMNS).min(self.templates.len() + 1) {
                        let (rect, response) = ui.allocate_exact_size(picture + vec2(0.0, 24.0), Sense::click());
                        let Some(template) = self.templates.get(place) else {
                            if add_card(ui, rect, picture, &response) {
                                result = templates::prepare_own_folder().and_then(|folder| crate::store::show_folder(&folder));
                            }
                            continue;
                        };
                        let selected = self.chosen == template.id;
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, lang::name(&template.name))
                        });
                        if response.clicked() {
                            self.chosen.clone_from(&template.id);
                        }
                        if !ui.is_rect_visible(rect) {
                            continue;
                        }
                        let image = self.pictures.entry(template.id.clone()).or_insert_with(|| load_picture(ui, template));
                        let on = ui.ctx().animate_bool_responsive(response.id.with("on"), selected);
                        let hover = ui.ctx().animate_bool_responsive(response.id, response.hovered() || response.has_focus());
                        let v = ui.visuals();
                        let card = Rect::from_min_size(rect.min, picture);
                        ui.painter().rect_filled(card, CornerRadius::same(6), v.widgets.hovered.weak_bg_fill);
                        // The page keeps its shape and is lifted a little under the pointer.
                        let room = card.shrink(12.0 - 3.0 * hover);
                        let size = image.as_ref().map_or(vec2(210.0, 297.0), |image| image.resolution_vec2());
                        let page = Rect::from_center_size(card.center(), size * (room.width() / size.x).min(room.height() / size.y));
                        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                        match image {
                            Some(image) => ui.painter().image(image.id(), page, whole, egui::Color32::WHITE),
                            None => ui.painter().rect_filled(page, 0.0, egui::Color32::WHITE),
                        };
                        let border = v.widgets.noninteractive.bg_stroke.color.lerp_to_gamma(ACCENT, on);
                        ui.painter().rect_stroke(card, CornerRadius::same(6), Stroke::new(1.0 + on, border), egui::StrokeKind::Inside);
                        let color = if selected { v.text_color() } else { v.weak_text_color() };
                        name_below(ui, rect, lang::name(&template.name), color);
                    }
                });
            }
        });
        result
    }
}

/// The name under a card, on one line.
fn name_below(ui: &egui::Ui, rect: Rect, name: &str, color: egui::Color32) {
    let mut job = LayoutJob::simple_singleline(name.to_owned(), FontId::proportional(12.0), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let text = ui.painter().layout_job(job);
    ui.painter().galley(pos2(rect.center().x - text.size().x / 2.0, rect.bottom() - 8.0 - text.size().y / 2.0), text, color);
}

fn load_picture(ui: &egui::Ui, template: &Template) -> Option<egui::TextureHandle> {
    let decoded = image::load_from_memory(&template.preview()?).ok()?.to_rgba8();
    let size = [decoded.width() as usize, decoded.height() as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &decoded);
    Some(ui.ctx().load_texture("template", image, egui::TextureOptions::LINEAR))
}

/// The empty card at the end, which opens the folder for the user's own templates.
fn add_card(ui: &egui::Ui, rect: Rect, picture: egui::Vec2, response: &egui::Response) -> bool {
    let name = t!("Add your own");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    if ui.is_rect_visible(rect) {
        let hover = ui.ctx().animate_bool_responsive(response.id, response.hovered() || response.has_focus());
        let v = ui.visuals();
        let color = v.weak_text_color().lerp_to_gamma(v.text_color(), hover);
        let card = Rect::from_min_size(rect.min, picture);
        ui.painter().rect_stroke(card, CornerRadius::same(6), v.widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
        ui.painter().text(card.center(), Align2::CENTER_CENTER, icon::PLUS, icon_font(20.0), color);
        name_below(ui, rect, name, color);
    }
    response.clicked()
}

fn welcome_start(ui: &mut egui::Ui, p: &Palette, action: &mut Option<TopAction>) {
    ui.label(semibold(t!("Start")));
    ui.add_space(8.0);
    if welcome_row(ui, p, icon::NEW_FILE, t!("New project"), None).clicked() {
        *action = Some(TopAction::NewProject);
    }
    if welcome_row(ui, p, icon::FOLDER_OPEN, t!("Open folder"), None).clicked() {
        *action = Some(TopAction::OpenFolder);
    }
    if welcome_row(ui, p, icon::ZIP, t!("Import ZIP"), None).clicked() {
        *action = Some(TopAction::ImportZip);
    }
    if welcome_row(ui, p, icon::PEOPLE, t!("Join a shared project"), None).clicked() {
        *action = Some(TopAction::Share);
    }
    if welcome_row(ui, p, icon::BRANCH, t!("Clone from GitHub"), None).clicked() {
        *action = Some(TopAction::Clone);
    }
}

fn welcome_recent(ui: &mut egui::Ui, p: &Palette, recent: &[PathBuf], action: &mut Option<TopAction>) {
    ui.label(semibold(t!("Recent projects")));
    ui.add_space(8.0);
    if recent.is_empty() {
        ui.label(RichText::new(t!("Projects you open will be listed here.")).color(p.muted));
        ui.add_space(8.0);
        if welcome_row(ui, p, icon::TEXT_FILE, t!("Open the example project"), None).clicked() {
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
