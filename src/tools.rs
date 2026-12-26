// Writing tools above and below the editor: toolbar, symbols, tables, images and formula previews.

use std::ops::Range;
use std::time::Duration;

use eframe::egui::{
    self, pos2, vec2, Align, Align2, CornerRadius, FontId, Frame, Id, Key, Layout, Margin, Order, Pos2, Rect, RichText, Sense, Shape,
    Stroke,
};

use super::*;
use crate::editor::{byte_at, Goto};
use crate::format::{self, Edit};
use crate::math::{self, Formulas, Shown};
use crate::project::is_picture;
use crate::symbols::{self, Symbol};
use crate::table::{self, Table};
use crate::theme::{icon, icon_button, icon_font, primary_button, symbol_font, Palette, ACCENT};
use crate::view::{menu_item, shortcut_label};

const TOOLBAR_HEIGHT: f32 = 36.0;
const BUTTON: f32 = 26.0;
const GROUP_GAP: f32 = 8.0;
const SYMBOL_CELL: f32 = 34.0;
/// Time without typing before a formula is rendered.
const TYPING_PAUSE: Duration = Duration::from_millis(140);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tool {
    Style(&'static str),
    Heading(&'static str),
    List(&'static str),
    Link,
    /// A command with an argument that is then chosen from a list.
    Pick(&'static str),
    Formula {
        display: bool,
    },
    Symbols,
    Image,
    Table,
}

/// Name, shortcut and icon of the tools, in groups.
pub const TOOLS: [&[(&str, &str, &str, Tool)]; 5] = [
    &[(later!("Bold"), "Ctrl+B", icon::BOLD, Tool::Style("textbf")), (later!("Italic"), "Ctrl+I", icon::ITALIC, Tool::Style("emph"))],
    &[
        (later!("Bulleted list"), "", icon::LIST, Tool::List("itemize")),
        (later!("Numbered list"), "", icon::NUMBERS, Tool::List("enumerate")),
    ],
    &[
        (later!("Formula in text"), "Ctrl+M", icon::RADICAL, Tool::Formula { display: false }),
        (later!("Formula on its own line"), "Ctrl+Shift+M", icon::FUNCTION, Tool::Formula { display: true }),
        (later!("Symbols"), "", icon::SIGMA, Tool::Symbols),
    ],
    &[(later!("Image"), "", icon::IMAGE, Tool::Image), (later!("Table"), "", icon::TABLE, Tool::Table)],
    &[
        (later!("Link"), "", icon::LINK, Tool::Link),
        (later!("Citation"), "", icon::QUOTE, Tool::Pick("cite")),
        (later!("Reference"), "", icon::TAG, Tool::Pick("ref")),
    ],
];

#[derive(Default)]
pub struct Tools {
    pub colored: crate::highlight::Cache,
    pub symbols_open: bool,
    query: String,
    category: usize,
    strokes: Vec<Vec<Pos2>>,
    recognized: Vec<&'static Symbol>,
    pub formulas: Formulas,
    pub images: visual::Images,
    pub visual: VisualCache,
    /// Formulas in the open file, and the revision they were found in.
    found: Vec<math::Formula>,
    found_for: Option<u64>,
    /// The last picture of the formula that starts at a position, shown until the next is ready.
    last: Option<(usize, egui::TextureHandle, egui::Vec2)>,
}

/// What the layout of the visual editor depends on, besides the text.
#[derive(PartialEq)]
struct VisualKey {
    generation: u64,
    reveal: Option<Range<usize>>,
    numbers: [u32; 3],
    folders: Vec<PathBuf>,
    files: usize,
}

/// The last layout of the visual editor. It is only made again when something changed.
#[derive(Default)]
pub struct VisualCache {
    /// Where the cursor is, for showing the markup around it.
    pub reveal: Option<Range<usize>>,
    /// Changes when formulas or images are ready.
    pub generation: u64,
    key: Option<VisualKey>,
    text: String,
    job: egui::text::LayoutJob,
    pub placed: Vec<visual::Placed>,
}

impl Tools {
    /// Lays out the open file for the visual editor.
    pub fn visual_layout(&mut self, ctx: &egui::Context, text: &str, setting: &visual::Setting, darkness: f32) -> egui::text::LayoutJob {
        let cache = &mut self.visual;
        let numbers = [setting.width, setting.font_size, darkness].map(f32::to_bits);
        let (reveal, folders) = (cache.reveal.clone(), setting.folders.clone());
        let key = VisualKey { generation: cache.generation, reveal, numbers, folders, files: setting.files };
        if cache.key.as_ref() != Some(&key) || cache.text != text {
            if cache.key.as_ref().is_some_and(|last| last.files != key.files) {
                self.images.look_again();
            }
            (cache.job, cache.placed) = visual::layout(ctx, text, key.reveal.clone(), setting, &mut self.formulas, &mut self.images);
            cache.key = Some(key);
            cache.text = text.to_owned();
        }
        cache.job.clone()
    }

    #[cfg(test)]
    pub fn has_picture(&self) -> bool {
        self.last.is_some()
    }

    #[cfg(test)]
    pub fn formula(&mut self, formula: &str) -> String {
        match self.formulas.get(formula, false) {
            Shown::Waiting => "waiting".into(),
            Shown::Ready { .. } => "ready".into(),
            Shown::Failed(message) => message,
        }
    }
}

/// The table dialog.
pub struct TableEditor {
    table: Table,
    /// The table being edited, or None for a new one.
    replace: Option<Range<usize>>,
    /// Its source, to notice when it changed or moved while the dialog was open.
    source: String,
    /// Cell to put the cursor in on the next frame.
    focus: Option<(usize, usize)>,
    /// Cell with the cursor.
    current: (usize, usize),
}

impl App {
    /// Whether the open file is LaTeX source that the tools understand.
    pub fn can_format(&self) -> bool {
        self.project.as_ref().and_then(|p| p.active.as_deref()).is_some_and(is_tex)
    }

    /// The selection in bytes, or the end of the document if there was no cursor yet.
    fn insertion_point(&self) -> Range<usize> {
        let text = self.project.as_ref().map_or("", |p| p.buffer.as_str());
        let selection = match &self.selection {
            Some(s) => byte_at(text, s.start)..byte_at(text, s.end),
            None => text.len()..text.len(),
        };
        format::in_body(text, selection)
    }

    /// Changes the open file, selects the result and makes the document load the packages it needs.
    pub fn apply(&mut self, edit: Edit, packages: &[&str]) {
        let Some(project) = self.project.as_mut() else {
            return;
        };
        let start = edit.range.start;
        let chars = |text: &str| text.chars().count();
        project.buffer.replace_range(edit.range, &edit.insert);
        let mut from = chars(&project.buffer[..start + edit.select.start]);
        let length = chars(&edit.insert[edit.select]);
        for package in packages {
            from += self.load_package(package);
        }
        self.goto = Some(Goto::Select(from..from + length));
        self.caret = from + length;
        self.completion = None;
        self.text_changed();
    }

    /// Returns how many characters this added to the open file.
    fn load_package(&mut self, package: &str) -> usize {
        let Some(project) = self.project.as_mut() else {
            return 0;
        };
        let Some(document) = project.document() else {
            return 0;
        };
        if project.active.as_ref() == Some(&document) {
            let Some(edit) = format::need_package(&project.buffer, package) else {
                return 0;
            };
            project.buffer.replace_range(edit.range, &edit.insert);
            return edit.insert.chars().count();
        }
        let path = project.root.join(&document);
        let Ok(mut text) = read_text(&path) else {
            return 0;
        };
        if let Some(edit) = format::need_package(&text, package) {
            text.replace_range(edit.range, &edit.insert);
            match store::write(&path, text.as_bytes()) {
                Ok(()) => self.toast(t!("Added the {package} package to {document}", package, document), false),
                Err(e) => self.toast(
                    t!("Could not add the {package} package to {document}: {reason}.", package, document, reason = store::reason(&e)),
                    true,
                ),
            }
        }
        0
    }

    pub fn run_tool(&mut self, tool: Tool, ctx: &egui::Context) {
        if tool == Tool::Symbols {
            self.tools.symbols_open = !self.tools.symbols_open;
            return;
        }
        if !self.can_format() {
            self.toast(t!("Open a .tex file to use this"), false);
            return;
        }
        let at = self.insertion_point();
        let text = self.project.as_ref().map_or("", |p| p.buffer.as_str());
        match tool {
            Tool::Symbols => {}
            Tool::Style(command) => {
                let edit = format::wrap(text, at, command);
                self.apply(edit, &[]);
            }
            Tool::Heading(command) => {
                let edit = format::set_heading(text, at, command);
                self.apply(edit, &[]);
            }
            Tool::List(environment) => {
                let edit = format::list(text, at, environment);
                self.apply(edit, &[]);
            }
            Tool::Link => {
                let edit = format::link(text, at);
                self.apply(edit, &["hyperref"]);
            }
            Tool::Pick(command) => {
                self.apply(format::insert(at.end..at.end, &format!("\\{command}{{\u{1}}}")), &[]);
                self.suggest_now = true;
            }
            Tool::Formula { display } => {
                let edit = format::formula(text, at, display);
                self.apply(edit, &[]);
            }
            Tool::Image => {
                let start = self.project.as_ref().map(|p| p.root.clone()).unwrap_or_default();
                let files = rfd::FileDialog::new()
                    .set_title(t!("Insert pictures"))
                    .add_filter(t!("Pictures"), &images::ENDINGS)
                    .set_directory(start)
                    .pick_files();
                if let Some(files) = files {
                    self.insert_pictures(files, ctx);
                }
            }
            Tool::Table => {
                let existing = Table::at(text, at.start);
                let inside = existing.is_some() || table::inside(text, at.start);
                self.dialog = match existing {
                    Some((table, range)) => Dialog::Table(TableEditor::new(table, Some(range), text)),
                    None if inside => {
                        self.toast(t!("This table uses features that only the source editor can change"), false);
                        return;
                    }
                    None => Dialog::Table(TableEditor::new(Table::new(3, 3), None, text)),
                };
            }
        }
    }

    /// Opens the table dialog for the table that starts at a position, if it can edit it.
    pub fn edit_table_at(&mut self, at: usize) {
        let text = self.project.as_ref().map_or("", |p| p.buffer.as_str());
        let begin = text[at..].find("\\begin{tabular}").map(|i| at + i);
        if let Some((table, range)) = begin.and_then(|at| Table::at(text, at + "\\begin{tabular}".len())) {
            self.dialog = Dialog::Table(TableEditor::new(table, Some(range), text));
        }
    }

    /// The folder that image paths in the document are relative to.
    pub fn document_folder(&self) -> Option<PathBuf> {
        let project = self.project.as_ref()?;
        let document = project.document()?;
        Some(project.root.join(document).parent()?.to_path_buf())
    }

    /// Where LaTeX looks for the pictures of the document.
    pub fn picture_folders(&self) -> Vec<PathBuf> {
        let (Some(folder), Some(project)) = (self.document_folder(), &self.project) else {
            return Vec::new();
        };
        let named = project.document().map_or(Vec::new(), |document| latex::picture_folders(&project.index, &document));
        // Windows would connect to the computer in such a path.
        let named = named.iter().filter(|name| !(cfg!(windows) && name.starts_with(['/', '\\'])));
        std::iter::once(folder.clone()).chain(named.map(|name| folder.join(name))).collect()
    }

    /// Saves a copied picture in the project and inserts it as a figure.
    pub fn paste_image(&mut self, image: &egui::ColorImage) {
        let Some(folder) = self.document_folder().filter(|_| self.can_format()) else {
            self.toast(t!("Open a .tex file to paste an image"), false);
            return;
        };
        let images = folder.join("images");
        let name = (1..).map(|n| format!("image-{n}.png")).find(|n| !images.join(n).exists()).unwrap_or_default();
        let path = images.join(&name);
        let pixels: Vec<u8> = image.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
        let [width, height] = image.resolution().map(|n| n as u32);
        let mut png = std::io::Cursor::new(Vec::new());
        if image::write_buffer_with_format(&mut png, &pixels, width, height, image::ExtendedColorType::Rgba8, image::ImageFormat::Png)
            .is_err()
        {
            self.toast(t!("This picture is empty. Copy it again."), true);
            return;
        }
        match fs::create_dir_all(&images).and_then(|_| store::write(&path, png.get_ref())) {
            Ok(()) => self.insert_figure(&format!("images/{name}")),
            Err(e) => self.toast(t!("Could not save the picture: {reason}.", reason = store::reason(&e)), true),
        }
    }

    /// Inserts picture files. Those from other places are copied into the project, in a form that
    /// LaTeX can use.
    pub fn insert_pictures(&mut self, files: Vec<PathBuf>, ctx: &egui::Context) {
        let Some(folder) = self.document_folder().filter(|_| self.can_format()) else {
            self.toast(t!("Open a .tex file to insert a picture"), false);
            return;
        };
        let text = if files.len() == 1 { t!("Adding the picture…") } else { t!("Adding the pictures…") };
        let add = move |path: PathBuf| {
            let inside = path.strip_prefix(&folder).map(|p| p.to_string_lossy().replace('\\', "/")).ok();
            match inside.filter(|name| is_picture(name) && !name.contains(['%', '#', '{', '}', '~', '$'])) {
                Some(name) => Ok(name),
                None => images::add(&path, &folder.join("images")).map(|name| format!("images/{name}")),
            }
        };
        self.work(
            ctx,
            text.to_owned(),
            move || files.into_iter().map(add).collect::<Vec<_>>(),
            |app, _, added| {
                for picture in added {
                    match picture {
                        Ok(name) => {
                            app.insert_figure(&name);
                            // The next figure goes after this one.
                            app.selection = None;
                        }
                        Err(e) => {
                            app.toast(e, true);
                            return;
                        }
                    }
                }
            },
        );
    }

    fn insert_figure(&mut self, path: &str) {
        let at = self.insertion_point();
        let text = self.project.as_ref().map_or("", |p| p.buffer.as_str());
        let edit = format::figure(text, at.end..at.end, path);
        self.apply(edit, &["graphicx"]);
        if let Some(project) = self.project.as_mut() {
            project.refresh();
        }
        self.toast(t!("Inserted {path}", path), false);
    }

    /// Pictures pasted into the window or dropped on it. Returns whether the files were pictures.
    pub fn take_images(&mut self, ctx: &egui::Context) -> bool {
        if self.project.is_none() || !matches!(self.dialog, Dialog::None) {
            return false;
        }
        let pasted = ctx.input_mut(|i| {
            let at = i.events.iter().position(|e| matches!(e, egui::Event::PasteImage(_)))?;
            match i.events.remove(at) {
                egui::Event::PasteImage(image) => Some(image),
                _ => None,
            }
        });
        if let Some(image) = pasted {
            self.paste_image(&image);
        }
        let picture = |p: &PathBuf| p.extension().is_some_and(|e| images::ENDINGS.contains(&&*e.to_string_lossy().to_lowercase()));
        let files: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(picture).collect());
        let any = !files.is_empty();
        if any {
            self.insert_pictures(files, ctx);
        }
        any
    }

    pub fn toolbar(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let mut shown = self.can_format() && !self.focus;
        let mut run = None;
        let mut switch = 58.0;
        let frame = Frame::new().fill(p.editor).inner_margin(Margin::symmetric(8, 0));
        egui::Panel::top("toolbar").exact_size(TOOLBAR_HEIGHT).frame(frame).show_collapsible(ui, &mut shown, |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.horizontal_centered(|ui| {
                let text = self.project.as_ref().map_or("", |p| p.buffer.as_str());
                let current = format::heading_at(text, byte_at(text, self.caret));
                let name = format::HEADINGS.iter().find(|(_, c)| *c == current).map_or("", |(name, _)| lang::text(name));
                ui.scope(|ui| {
                    let w = &mut ui.visuals_mut().widgets;
                    w.inactive.bg_stroke = Stroke::NONE;
                    w.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
                    let combo = egui::ComboBox::from_id_salt("heading").selected_text(name).width(98.0);
                    let response = combo.show_ui(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for (name, command) in format::HEADINGS {
                            if ui.selectable_label(command == current, lang::text(name)).clicked() {
                                run = Some(Tool::Heading(command));
                            }
                        }
                    });
                    response.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("Text style")));
                });
                // Tools that do not fit move into a menu.
                let needed: f32 = TOOLS.iter().map(|group| GROUP_GAP + group.len() as f32 * BUTTON).sum();
                let room = ui.available_width();
                // The switch has words when there is enough space for them.
                switch = if room >= needed + 118.0 { 110.0 } else { 58.0 };
                let mut left = room - switch - 4.0;
                if left < needed {
                    left -= 60.0;
                }
                let mut hidden = Vec::new();
                for group in TOOLS {
                    left -= GROUP_GAP + group.len() as f32 * BUTTON;
                    if left < 0.0 || !hidden.is_empty() {
                        hidden.push(group);
                        continue;
                    }
                    ui.add_space(4.0);
                    let x = ui.cursor().left();
                    let y = ui.max_rect().center().y;
                    ui.painter().vline(x, y - 8.0..=y + 8.0, Stroke::new(1.0, p.border));
                    ui.add_space(4.0);
                    for (name, shortcut, glyph, tool) in group {
                        let name = lang::text(name);
                        let label = if shortcut.is_empty() { name.to_owned() } else { format!("{name} ({})", shortcut_label(shortcut)) };
                        let response = icon_button(ui, glyph, &label, true);
                        if *tool == Tool::Symbols {
                            let on = ui.ctx().animate_bool_responsive(response.id.with("on"), self.tools.symbols_open);
                            let line = Rect::from_center_size(response.rect.center_bottom(), vec2(16.0 * on, 2.0));
                            ui.painter().rect_filled(line, 1.0, ACCENT);
                        }
                        if response.clicked() {
                            run = Some(*tool);
                        }
                    }
                }
                if !hidden.is_empty() {
                    ui.add_space(6.0);
                    ui.menu_button(t!("More"), |ui| {
                        ui.set_min_width(230.0);
                        for (i, group) in hidden.iter().enumerate() {
                            if i > 0 {
                                ui.separator();
                            }
                            for (name, shortcut, _, tool) in *group {
                                if menu_item(ui, lang::text(name), shortcut) {
                                    run = Some(*tool);
                                }
                            }
                        }
                    });
                }
            });
            let area = Rect::from_center_size(pos2(ui.max_rect().right() - switch / 2.0, ui.max_rect().center().y), vec2(switch, 24.0));
            if view_switch(ui, p, area, self.cfg.visual) {
                self.cfg.visual = !self.cfg.visual;
                save_config(&self.cfg);
            }
            ui.painter().hline(ui.max_rect().expand(8.0).x_range(), ui.max_rect().bottom() - 0.5, Stroke::new(1.0, p.border));
        });
        if let Some(tool) = run {
            self.run_tool(tool, ui.ctx());
        }
    }

    pub fn symbol_panel(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let mut open = self.tools.symbols_open && self.can_format() && !self.focus;
        let mut close = false;
        let mut chosen: Option<&'static Symbol> = None;
        let tools = &mut self.tools;
        let frame = Frame::new().fill(p.chrome).inner_margin(Margin { left: 12, right: 8, top: 6, bottom: 8 });
        egui::Panel::bottom("symbol_panel").resizable(false).exact_size(212.0).frame(frame).show_collapsible(ui, &mut open, |ui| {
            ui.painter().hline(ui.max_rect().expand(12.0).x_range(), ui.max_rect().top() - 6.0, Stroke::new(1.0, p.border));
            let mut categories: Vec<&str> = symbols::all().iter().map(|s| s.category).collect();
            categories.dedup();
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 40.0).min(220.0);
                let edit = egui::TextEdit::singleline(&mut tools.query).hint_text(t!("Search symbols")).desired_width(width);
                let response = ui.add(edit);
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("Search symbols")));
                if response.changed() {
                    tools.strokes.clear();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = icon_button(ui, icon::CLOSE, t!("Close symbols"), true).clicked();
                });
            });
            ui.add_space(2.0);
            let drawn = !tools.strokes.is_empty();
            let searching = !tools.query.trim().is_empty();
            ui.horizontal(|ui| {
                ui.set_height(24.0);
                ui.spacing_mut().item_spacing.x = 14.0;
                if drawn || searching {
                    let text = if drawn { t!("Best matches for your drawing") } else { t!("Results") };
                    ui.label(RichText::new(text).size(12.0).color(p.muted));
                    return;
                }
                for (i, category) in categories.iter().enumerate() {
                    let color = if i == tools.category { p.text } else { p.muted };
                    let text = RichText::new(lang::name(category)).size(12.0).color(color);
                    let label = ui.add(egui::Label::new(text).selectable(false).sense(Sense::click()));
                    let on = ui.ctx().animate_bool_responsive(label.id.with("on"), i == tools.category);
                    let line = Rect::from_center_size(label.rect.center_bottom() + vec2(0.0, 3.0), vec2(label.rect.width() * on, 2.0));
                    ui.painter().rect_filled(line, 1.0, ACCENT);
                    if label.clicked() {
                        tools.category = i;
                    }
                }
            });
            ui.add_space(4.0);
            ui.horizontal_top(|ui| {
                let height = ui.available_height();
                let pad = if ui.available_width() > 330.0 { 150.0 } else { 0.0 };
                let width = ui.available_width() - pad - if pad > 0.0 { 12.0 } else { 0.0 };
                ui.allocate_ui_with_layout(vec2(width, height), Layout::top_down(Align::Min), |ui| {
                    let list: Vec<&'static Symbol> = if drawn {
                        tools.recognized.clone()
                    } else if searching {
                        symbols::search(&tools.query)
                    } else {
                        let category = categories.get(tools.category).copied().unwrap_or("");
                        symbols::all().iter().filter(|s| s.category == category).collect()
                    };
                    if list.is_empty() {
                        ui.label(RichText::new(t!("No symbols found")).color(p.muted));
                    }
                    let columns = (ui.available_width() / SYMBOL_CELL).floor().max(1.0) as usize;
                    egui::ScrollArea::vertical().id_salt("symbols").auto_shrink(false).show(ui, |ui| {
                        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                        for row in list.chunks(columns) {
                            ui.horizontal(|ui| {
                                for symbol in row {
                                    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(SYMBOL_CELL), Sense::click());
                                    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, symbol.command));
                                    let hover = ui.ctx().animate_bool_responsive(response.id, response.hovered());
                                    ui.painter().rect_filled(rect.shrink(1.0), CornerRadius::same(5), p.selected.gamma_multiply(hover));
                                    let size = 18.0 + 2.0 * hover;
                                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, symbol.glyph, symbol_font(size), p.text);
                                    if response.on_hover_text(symbol.command).clicked() {
                                        chosen = Some(symbol);
                                    }
                                }
                            });
                        }
                    });
                });
                if pad > 0.0 {
                    draw_pad(ui, p, tools, vec2(pad, height - 2.0));
                }
            });
        });
        if !self.focus {
            self.tools.symbols_open = (open || !self.can_format()) && self.tools.symbols_open && !close;
        }
        if let Some(symbol) = chosen {
            let at = self.insertion_point();
            let text = self.project.as_ref().map_or("", |p| p.buffer.as_str());
            let inside = math::formulas(text).iter().any(|f| f.body.start <= at.start && at.end <= f.body.end);
            self.apply(format::symbol(at, symbol.command, inside), if symbol.ams { &["amssymb"] } else { &[] });
        }
    }

    /// Makes formulas use the macros and packages of the document.
    pub fn update_formulas(&mut self, ctx: &egui::Context) {
        if self.tools.found_for == Some(self.revision) {
            let ready = self.tools.formulas.update(ctx, self.texbin.as_ref());
            if self.tools.images.update(ctx) | ready {
                self.tools.visual.generation += 1;
            }
            return;
        }
        self.tools.found_for = Some(self.revision);
        let Some(project) = self.project.as_ref() else {
            return;
        };
        let tex = project.active.as_deref().is_some_and(is_tex);
        self.tools.found = if tex { math::formulas(&project.buffer) } else { Vec::new() };
        let document = project.document();
        let preamble = if document == project.active {
            math::preamble(&project.buffer)
        } else {
            let text = document.and_then(|d| read_text(&project.root.join(d)).ok()).unwrap_or_default();
            math::preamble(&text)
        };
        if self.tools.formulas.set_preamble(preamble) | self.tools.formulas.update(ctx, self.texbin.as_ref()) {
            self.tools.visual.generation += 1;
        }
    }

    /// The formula with the cursor in it.
    pub fn formula_at_cursor(&self) -> Option<math::Formula> {
        let text = &self.project.as_ref()?.buffer;
        let at = byte_at(text, self.caret);
        let inside = |f: &&math::Formula| f.body.start <= at && at <= f.body.end && f.range.end <= text.len();
        self.tools.found.iter().find(inside).cloned()
    }

    /// Shows a picture of the formula being written, above it if there is room.
    pub fn formula_preview(&mut self, ui: &egui::Ui, p: &Palette, formula: &math::Formula, at: Rect, bottom: f32) {
        let Some(project) = self.project.as_ref() else {
            return;
        };
        if self.texbin.is_none() || !formula.fits(&project.buffer) {
            return;
        }
        let ctx = ui.ctx();
        let source = math::normalized(&project.buffer, formula);
        if source.is_empty() {
            self.tools.last = None;
            return;
        }
        let paused = project.last_edit.is_none_or(|t| t.elapsed() >= TYPING_PAUSE);
        let mut message = None;
        if paused {
            match self.tools.formulas.get(&source, formula.display) {
                Shown::Ready { texture, size, .. } => self.tools.last = Some((formula.range.start, texture, size)),
                Shown::Failed(error) => message = Some(error),
                Shown::Waiting => {}
            }
        } else {
            self.tools.formulas.forget_waiting();
            ctx.request_repaint_after(TYPING_PAUSE);
        }
        let last = self.tools.last.as_ref().filter(|(start, ..)| *start == formula.range.start);
        if last.is_none() && message.is_none() {
            return;
        }
        // Points of the formula to points on the screen, a little larger than the text.
        let view = ui.clip_rect();
        let scale = self.cfg.font_size * 1.25 / 10.0;
        let size = last.map(|(_, _, size)| *size * scale * ((view.width() - 60.0) / (size.x * scale)).min(1.0));
        let height = size.map_or(0.0, |s| s.y) + 24.0 + if message.is_some() { 20.0 } else { 0.0 };
        let above = at.top() - height - 8.0 >= view.top();
        if !above && self.completion.is_some() {
            return;
        }
        let place = if above { pos2(at.left(), at.top() - 8.0) } else { pos2(at.left(), bottom + 8.0) };
        let pivot = if above { Align2::LEFT_BOTTOM } else { Align2::LEFT_TOP };
        egui::Area::new(Id::unique("formula_preview"))
            .order(Order::Middle)
            .interactable(false)
            .pivot(pivot)
            .fixed_pos(place)
            .constrain_to(view)
            .show(ctx, |ui| {
                Frame::popup(ui.style()).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    if let (Some((_, texture, _)), Some(size)) = (last, size) {
                        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                        let ink = if message.is_some() { p.faint } else { p.text };
                        ui.painter().image(texture.id(), rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), ink);
                    }
                    if let Some(message) = &message {
                        ui.label(RichText::new(message).size(12.0).color(p.error));
                    }
                });
            });
    }

    /// Returns whether the dialog should stay open.
    pub fn table_dialog(&mut self, ctx: &egui::Context, editor: &mut TableEditor) -> bool {
        let p = &self.colors();
        let mut insert = false;
        let mut cancel = false;
        // Cells copied from a spreadsheet fill the table instead of one cell.
        let copied = ctx.input_mut(|i| {
            let cells = |e: &egui::Event| matches!(e, egui::Event::Paste(t) if t.trim_end().contains(['\t', '\n']));
            let at = i.events.iter().position(cells)?;
            match i.events.remove(at) {
                egui::Event::Paste(text) => Some(text),
                _ => None,
            }
        });
        if let Some(text) = copied {
            editor.table.paste(&text, editor.current.0, editor.current.1);
        }
        let title = if editor.replace.is_some() { t!("Edit table") } else { t!("Insert table") };
        theme::dialog(ctx, "Table").show(ctx, |ui| {
            theme::dialog_title(ui, title, 640.0_f32.min(ctx.content_rect().width() - 80.0));
            ui.label(RichText::new(t!("Paste cells from Excel or another spreadsheet with Ctrl+V.")).color(p.muted));
            ui.add_space(8.0);
            editor.grid(ui);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(t!("Add row")).clicked() {
                    editor.table.add_row();
                    editor.focus = Some((editor.table.rows.len() - 1, 0));
                }
                if ui.button(t!("Add column")).clicked() {
                    editor.table.add_column();
                    editor.focus = Some((0, editor.table.columns.len() - 1));
                }
                ui.add_space(8.0);
                ui.checkbox(&mut editor.table.header, t!("Line under the first row"));
            });
            if editor.replace.is_none() {
                ui.add_space(8.0);
                let edit = egui::TextEdit::singleline(&mut editor.table.caption).hint_text(t!("Caption (optional)"));
                let response = ui.add(edit.desired_width(f32::INFINITY));
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("Caption")));
            }
            ui.add_space(14.0);
            theme::dialog_buttons(ui, |ui| {
                insert = primary_button(ui, true, if editor.replace.is_some() { t!("Save") } else { t!("Add to document") }).clicked();
                cancel = ui.button(t!("Cancel")).clicked();
            });
        });
        if insert {
            let text = self.project.as_ref().map_or("", |p| p.buffer.as_str());
            if let Some(range) = editor.replace.clone().filter(|r| text.get(r.clone()) != Some(&editor.source)) {
                // Someone else wrote in the file meanwhile.
                let Some(start) = text.match_indices(&editor.source).map(|(at, _)| at).min_by_key(|at| at.abs_diff(range.start)) else {
                    self.toast(t!("The table was changed or deleted in the meantime. Copy your cells and open it again."), true);
                    return true;
                };
                editor.replace = Some(start..start + editor.source.len());
            }
            let edit = match editor.replace.clone() {
                Some(range) => format::insert(range, &format!("{}\u{1}", editor.table.to_latex(false))),
                None => {
                    let text = self.project.as_ref().map_or("", |p| p.buffer.as_str());
                    format::table(text, self.insertion_point(), &editor.table.to_latex(true))
                }
            };
            self.apply(edit, &["booktabs"]);
        }
        !insert && !cancel
    }
}

impl TableEditor {
    fn new(table: Table, replace: Option<Range<usize>>, text: &str) -> Self {
        let source = replace.clone().and_then(|r| text.get(r)).unwrap_or("").to_owned();
        Self { table, replace, source, focus: Some((0, 0)), current: (0, 0) }
    }

    fn grid(&mut self, ui: &mut egui::Ui) {
        const SIDE: f32 = 28.0;
        let columns = self.table.columns.len();
        let gap = 4.0;
        let width = ((ui.available_width() - SIDE) / columns as f32 - gap).clamp(84.0, 220.0);
        let mut remove_row = None;
        let mut remove_column = None;
        egui::ScrollArea::both().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(gap, gap);
            ui.horizontal(|ui| {
                for (c, align) in self.table.columns.iter_mut().enumerate() {
                    ui.allocate_ui_with_layout(vec2(width, 26.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_min_width(width);
                        let number = c + 1;
                        let (glyph, hint) = match align {
                            table::Align::Left => (icon::ALIGN_LEFT, t!("Column {number} is aligned left", number)),
                            table::Align::Center => (icon::ALIGN_CENTER, t!("Column {number} is centered", number)),
                            table::Align::Right => (icon::ALIGN_RIGHT, t!("Column {number} is aligned right", number)),
                        };
                        if icon_button(ui, glyph, &hint, true).clicked() {
                            *align = align.next();
                        }
                        if columns > 1 && icon_button(ui, icon::TRASH, &t!("Delete column {number}", number = c + 1), true).clicked() {
                            remove_column = Some(c);
                        }
                    });
                }
            });
            let count = self.table.rows.len();
            let mut next = None;
            for r in 0..count {
                ui.horizontal(|ui| {
                    for c in 0..columns {
                        let align = match self.table.columns[c] {
                            table::Align::Left => Align::Min,
                            table::Align::Center => Align::Center,
                            table::Align::Right => Align::Max,
                        };
                        let cell = &mut self.table.rows[r][c];
                        let mut edit = egui::TextEdit::singleline(cell)
                            .id(Id::unique(("cell", r, c)))
                            .align(Align2([align, Align::Center]))
                            .desired_width(width)
                            .margin(Margin::symmetric(7, 5));
                        if r == 0 && self.table.header {
                            edit = edit.font(FontId::new(13.0, theme::semibold_family()));
                        }
                        let response = ui.add_sized(vec2(width, 28.0), edit);
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::TextInput,
                                true,
                                t!("Row {row}, column {column}", row = r + 1, column = c + 1),
                            )
                        });
                        if self.focus.take_if(|f| *f == (r, c)).is_some() {
                            response.request_focus();
                            response.scroll_to_me(None);
                        }
                        if response.has_focus() {
                            self.current = (r, c);
                        }
                        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            next = Some((r + 1, c));
                        }
                    }
                    if count > 1 && icon_button(ui, icon::TRASH, &t!("Delete row {number}", number = r + 1), true).clicked() {
                        remove_row = Some(r);
                    }
                });
            }
            if let Some((r, c)) = next {
                if r == count {
                    self.table.add_row();
                }
                self.focus = Some((r, c));
            }
        });
        if let Some(r) = remove_row {
            self.table.remove_row(r);
        }
        if let Some(c) = remove_column {
            self.table.remove_column(c);
        }
        self.current.0 = self.current.0.min(self.table.rows.len() - 1);
        self.current.1 = self.current.1.min(self.table.columns.len() - 1);
    }
}

/// Switches between the code and the visual editor. Returns whether it was clicked.
fn view_switch(ui: &mut egui::Ui, p: &Palette, area: Rect, visual: bool) -> bool {
    let response = ui.interact(area, Id::unique("visual_switch"), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, visual, t!("Visual editor")));
    let on = ui.ctx().animate_bool_with_time_and_easing(response.id, visual, 0.22, egui::emath::easing::cubic_out);
    let painter = ui.painter();
    painter.rect_filled(area, CornerRadius::same(6), p.hover);
    let half = vec2(area.width() / 2.0, area.height());
    let left = Rect::from_min_size(area.min, half);
    let right = left.translate(vec2(half.x, 0.0));
    let thumb = left.translate(vec2(half.x * on, 0.0)).shrink(2.0);
    painter.rect(thumb, CornerRadius::same(5), p.raised, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    for (place, name, glyph, strength) in [(left, t!("Code"), icon::CODE, 1.0 - on), (right, t!("Visual"), icon::EYE, on)] {
        let color = p.muted.lerp_to_gamma(p.text, strength);
        let (text, font) = if area.width() > 90.0 { (name, FontId::proportional(12.0)) } else { (glyph, icon_font(14.0)) };
        painter.text(place.center(), Align2::CENTER_CENTER, text, font, color);
    }
    let hint = if visual { t!("Show the source code") } else { t!("Show the visual editor") };
    response.on_hover_text(hint).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// An area to draw a symbol in with the mouse.
fn draw_pad(ui: &mut egui::Ui, p: &Palette, tools: &mut Tools, size: egui::Vec2) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, t!("Draw a symbol")));
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect(rect, CornerRadius::same(6), p.editor, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    if response.drag_started() {
        tools.strokes.push(Vec::new());
        tools.query.clear();
    }
    if let (true, Some(at)) = (response.dragged(), response.interact_pointer_pos()) {
        if let Some(stroke) = tools.strokes.last_mut() {
            let at = rect.clamp(at) - rect.min.to_vec2();
            if stroke.last().is_none_or(|last| last.distance(at) > 1.5) {
                stroke.push(at);
            }
        }
    }
    if response.drag_stopped() {
        tools.recognized = symbols::recognize(&tools.strokes);
    }
    for stroke in &tools.strokes {
        let points = stroke.iter().map(|at| *at + rect.min.to_vec2()).collect();
        painter.add(Shape::line(points, Stroke::new(2.5, p.text)));
    }
    if tools.strokes.is_empty() {
        painter.text(rect.center() - vec2(0.0, 12.0), Align2::CENTER_CENTER, icon::DRAW, icon_font(20.0), p.faint);
        painter.text(rect.center() + vec2(0.0, 12.0), Align2::CENTER_CENTER, t!("Draw a symbol"), FontId::proportional(12.0), p.muted);
        return;
    }
    let corner = Rect::from_min_size(rect.right_top() + vec2(-30.0, 4.0), egui::Vec2::splat(26.0));
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(corner));
    if icon_button(&mut inner, icon::CLOSE, t!("Clear drawing"), true).clicked() {
        tools.strokes.clear();
        tools.recognized.clear();
    }
}

/// Installing a LaTeX package that the open document needs.
#[derive(Default)]
pub struct Packages {
    /// A file that TeX did not find, but that is in some package.
    pub missing: Option<String>,
    working: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    error: Option<String>,
    /// The user agreed to install what this document needs, until it compiles.
    agreed: bool,
    tried: Vec<String>,
}

impl Packages {
    /// Reads the log of a finished compilation.
    pub fn look(&mut self, log: &str) {
        let missing = crate::packages::missing(log);
        if missing != self.missing {
            self.error = None;
        }
        if missing.is_none() {
            self.agreed = false;
            self.tried.clear();
        }
        self.missing = missing;
    }

    /// Asks whether to install the missing package. Returns whether the user agreed.
    pub fn show(&self, ui: &mut egui::Ui, p: &theme::Palette, texbin: Option<&Path>) -> bool {
        let (Some(file), Some(texbin)) = (&self.missing, texbin) else {
            return false;
        };
        let name = crate::packages::title(file);
        let installer = crate::packages::installer(texbin);
        let mut agreed = false;
        egui::Frame::new().fill(p.raised).corner_radius(6.0).inner_margin(12.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(theme::semibold(t!("This document needs {name}", name)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.working.is_some() {
                        ui.label(RichText::new(t!("Installing…")).color(p.muted));
                        ui.add(egui::Spinner::new().size(14.0));
                    } else if installer.is_some() {
                        let label = if self.error.is_some() { t!("Try again") } else { t!("Install") };
                        agreed = theme::primary_button(ui, true, label).clicked();
                    }
                });
            });
            let note = match installer {
                Some(crate::packages::Installer::Tlmgr(_) | crate::packages::Installer::Mpm(_)) => {
                    t!("It is not installed yet. rustyteX can download it from the LaTeX package archive, with anything else this document needs.")
                }
                Some(crate::packages::Installer::Dnf) => {
                    t!("It is not installed yet. Fedora can download it, with anything else this document needs. It may ask for your password and take a few minutes.")
                }
                None => t!("It is not installed yet. Install it with the program you installed TeX with."),
            };
            ui.label(RichText::new(note).color(p.muted));
            if let Some(error) = &self.error {
                ui.add_space(4.0);
                ui.label(RichText::new(error).color(p.error));
            }
        });
        ui.add_space(8.0);
        agreed
    }
}

impl App {
    /// Installs what the document needs, now that the user agreed.
    pub fn install_packages(&mut self) {
        self.packages.agreed = true;
        self.packages.error = None;
        self.packages.tried.clear();
    }

    pub fn update_packages(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.packages.working.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.packages.working = None;
            match result {
                // Compiling again shows whether something else is missing.
                Ok(()) => self.recompile = self.project.is_some(),
                Err(e) => {
                    self.packages.error = Some(e);
                    self.packages.agreed = false;
                }
            }
            return;
        }
        let busy = self.packages.working.is_some() || self.compile_rx.is_some() || self.recompile;
        let (false, true, Some(file), Some(texbin)) = (busy, self.packages.agreed, self.packages.missing.clone(), self.texbin.clone())
        else {
            return;
        };
        if self.packages.tried.contains(&file) {
            self.packages.agreed = false;
            self.packages.error = Some(t!("{file} was installed, but TeX still does not find it.", file));
            return;
        }
        self.packages.tried.push(file.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::packages::install(&texbin, &file));
            ctx.request_repaint();
        });
        self.packages.working = Some(rx);
    }
}
