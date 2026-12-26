// The source editor: tabs, find and replace, completion and spelling marks.

use std::ops::Range;
use std::time::Instant;

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::text_edit::TextEditState;
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Frame, Galley, Id, Key, Layout, Margin, Modifiers, Order, Pos2, Rect,
    RichText, Sense, Shape, Stroke,
};

use super::*;
use crate::highlight::{self, Cache};
use crate::theme::{icon, icon_button, icon_font, semibold, Palette, ACCENT};
use crate::view::{ease_out, menu_item, BAR_HEIGHT};
use crate::{format, latex, search, visual};

/// Rows shown in the completion list.
const VISIBLE_SUGGESTIONS: usize = 8;
const SUGGESTION_HEIGHT: f32 = 25.0;
/// Widest line of text in focus mode.
const FOCUS_WIDTH: f32 = 860.0;
/// Widest line of text in the visual editor.
const VISUAL_WIDTH: f32 = 780.0;

pub struct Tab {
    pub rel: String,
    /// When it was opened, for the opening animation.
    since: Instant,
}

impl Tab {
    pub fn new(rel: &str) -> Self {
        Self { rel: rel.to_owned(), since: Instant::now() }
    }
}

pub struct Completion {
    /// Where the word being completed starts, as a byte position.
    start: usize,
    items: Vec<latex::Suggestion>,
    selected: usize,
    since: Instant,
    /// Where the word is on the screen, once it has been laid out.
    at: Option<Rect>,
}

#[derive(Default)]
pub struct Find {
    pub open: bool,
    pub query: String,
    pub with: String,
    pub replacing: bool,
    pub match_case: bool,
    /// Search all files instead of the open one.
    pub project: bool,
    /// Put the cursor in the search field on the next frame.
    pub focus: bool,
    /// Matches in the open file, as character positions.
    matches: Vec<Range<usize>>,
    current: usize,
    /// What `matches` was computed for.
    done_for: Option<(u64, String, bool)>,
    pub hits: Vec<Hit>,
    hits_for: Option<(u64, String, bool)>,
}

/// A match in a project search.
pub struct Hit {
    pub file: String,
    pub line: usize,
    pub text: String,
}

/// Where the editor should go on the next frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Goto {
    Line(usize),
    /// Characters to select, and whether to move the keyboard focus to the editor.
    Range(Range<usize>, bool),
    /// Characters to select after a change, scrolling only if they are out of view.
    Select(Range<usize>),
}

pub fn editor_id(file: &str) -> Id {
    Id::unique(("source", file))
}

pub fn byte_at(text: &str, chars: usize) -> usize {
    text.char_indices().nth(chars).map_or(text.len(), |(i, _)| i)
}

/// Converts ordered byte ranges to character ranges in one pass.
fn to_chars(text: &str, ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut byte = 0;
    let mut chars = 0;
    let mut at = |to: usize| {
        chars += text[byte..to].chars().count();
        byte = to;
        chars
    };
    ranges.iter().map(|r| at(r.start)..at(r.end)).collect()
}

/// Misspelled words in some lines, in characters.
fn misspelled(
    speller: &mut Speller,
    colored: &mut Cache,
    text: &str,
    syntax: highlight::Syntax,
    lines: &Range<usize>,
) -> Vec<Range<usize>> {
    let part = highlight::lines(text, lines);
    let words = speller.check(text, colored.prose_syntax(text, syntax, &part));
    let words: Vec<Range<usize>> = words.iter().map(|r| r.start - part.start..r.end - part.start).collect();
    let before = text[..part.start].chars().count();
    to_chars(&text[part], &words).into_iter().map(|r| before + r.start..before + r.end).collect()
}

/// The parts of the screen covered by a range of characters.
fn range_rects(galley: &Galley, origin: Pos2, range: &Range<usize>) -> Vec<Rect> {
    // A word at the start of a row is not at the end of the row before.
    let start = CCursor { prefer_next_row: true, ..CCursor::new(range.start) };
    let start = galley.pos_from_cursor(start).translate(origin.to_vec2());
    let end = galley.pos_from_cursor(CCursor::new(range.end)).translate(origin.to_vec2());
    if start.top() == end.top() {
        return vec![Rect::from_min_max(start.left_top(), end.right_bottom())];
    }
    let right = origin.x + galley.size().x;
    vec![
        Rect::from_min_max(start.left_top(), pos2(right, start.bottom())),
        Rect::from_min_max(pos2(origin.x, end.top()), end.right_bottom()),
    ]
}

impl App {
    /// Must be called after every change to the text of the open file.
    pub fn text_changed(&mut self) {
        self.revision += 1;
        if let Some(project) = self.project.as_mut() {
            project.last_edit = Some(Instant::now());
            project.stale = true;
        }
    }

    pub fn close_tab(&mut self, rel: &str) {
        let Some(project) = self.project.as_mut() else {
            return;
        };
        let Some(index) = project.tabs.iter().position(|t| t.rel == rel) else {
            return;
        };
        if project.active.as_deref() != Some(rel) {
            project.tabs.remove(index);
            if self.picture.as_deref() == Some(rel) {
                self.picture = None;
            }
            return;
        }
        let picture = self.picture.take();
        let text = |t: &&Tab| !crate::project::is_picture(&t.rel);
        let next = project.tabs[index + 1..].iter().find(text).or_else(|| project.tabs[..index].iter().rfind(text));
        match next.map(|t| t.rel.clone()) {
            Some(next) => {
                if !self.select_file(&next) {
                    self.picture = picture;
                    return;
                }
            }
            None => {
                if !self.save_active() {
                    self.picture = picture;
                    return;
                }
            }
        }
        if let Some(project) = self.project.as_mut() {
            project.tabs.retain(|t| t.rel != rel);
            self.picture = picture;
            if project.active.as_deref() == Some(rel) {
                self.picture = self.picture.take().or_else(|| project.tabs.first().map(|t| t.rel.clone()));
                project.active = None;
                project.buffer.clear();
                project.saved.clear();
                self.revision += 1;
            }
        }
    }

    pub fn next_tab(&mut self, step: isize) {
        let Some(project) = self.project.as_ref() else {
            return;
        };
        let Some(index) = project.tabs.iter().position(|t| Some(&t.rel) == self.picture.as_ref().or(project.active.as_ref())) else {
            return;
        };
        let next = (index as isize + step).rem_euclid(project.tabs.len() as isize) as usize;
        let rel = project.tabs[next].rel.clone();
        self.select_file(&rel);
    }

    /// Draws the tabs. Returns the widget that names the open file.
    fn tab_bar(&mut self, ui: &mut egui::Ui, p: &Palette) -> Option<Id> {
        /// Space for the edges and the close button.
        const EXTRA: f32 = 46.0;
        /// Tabs with long names do not get narrower than this.
        const NARROWEST: f32 = 132.0;
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), BAR_HEIGHT), Sense::hover());
        ui.painter().rect_filled(bar, 0.0, p.chrome);
        ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, p.border));
        let project = self.project.as_mut()?;
        let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(bar));
        ui.set_clip_rect(bar.intersect(ui.clip_rect()));
        let ctx = ui.ctx().clone();

        let label = |rel: &str, tabs: &[Tab]| {
            let name = rel.rsplit('/').next().unwrap_or(rel);
            let same = tabs.iter().filter(|t| t.rel.rsplit('/').next() == Some(name)).count();
            if same > 1 {
                rel.to_owned()
            } else {
                name.to_owned()
            }
        };
        let labels: Vec<String> = project.tabs.iter().map(|t| label(&t.rel, &project.tabs)).collect();
        let font = FontId::proportional(13.0);
        let natural: Vec<f32> =
            labels.iter().map(|l| ui.painter().layout_no_wrap(l.clone(), font.clone(), p.text).size().x + EXTRA).collect();
        // Tabs get a little narrower when they do not all fit. If that is not enough, the bar scrolls.
        let least = |i: usize| natural[i].min(NARROWEST);
        let smallest: f32 = (0..natural.len()).map(least).sum();
        let room = ((bar.width() - smallest) / (natural.iter().sum::<f32>() - smallest).max(1.0)).clamp(0.0, 1.0);
        let full = |i: usize| least(i) + (natural[i] - least(i)) * room;
        let total: f32 = (0..natural.len()).map(full).sum();
        let galleys: Vec<_> = (0..labels.len())
            .map(|i| {
                let mut job = egui::text::LayoutJob::simple_singleline(labels[i].clone(), font.clone(), p.text);
                if full(i) < natural[i] - 0.5 {
                    job.wrap = egui::text::TextWrapping::truncate_at_width(full(i) - EXTRA);
                }
                ui.painter().layout_job(job)
            })
            .collect();
        if ui.rect_contains_pointer(bar) {
            let wheel = ui.input(|i| i.smooth_scroll_delta());
            self.tab_scroll -= wheel.x + wheel.y;
        }
        let shown = self.picture.as_ref().or(project.active.as_ref()).map(|rel| (rel.clone(), bar.width()));
        if shown != self.tab_shown {
            if let Some(i) = shown.as_ref().and_then(|(rel, _)| project.tabs.iter().position(|t| t.rel == *rel)) {
                // A part of the neighbor stays in view, which shows that there are more.
                let start: f32 = (0..i).map(full).sum();
                self.tab_scroll = self.tab_scroll.max(start + full(i) + 30.0 - bar.width()).min(start - 30.0);
            }
            self.tab_shown = shown;
        }
        self.tab_scroll = self.tab_scroll.clamp(0.0, (total - bar.width()).max(0.0));
        let scroll = ctx.animate_value_with_time(Id::unique("tab_scroll"), self.tab_scroll, 0.12);

        let mut open_id = None;
        let mut select = None;
        let mut close = None;
        let mut moved = None;
        // Positions of tabs count from the start of the first one.
        let mut x = 0.0;
        for (i, tab) in project.tabs.iter().enumerate() {
            let opened = ease_out(tab.since.elapsed().as_secs_f32() / 0.2);
            if opened < 1.0 {
                ctx.request_repaint();
            }
            let width = full(i) * opened;
            let id = Id::unique(("tab", &tab.rel));
            let slot = x;
            x += width;
            let place = |left: f32| Rect::from_min_size(pos2(bar.left() + left - scroll, bar.top()), vec2(width, BAR_HEIGHT));

            let dragged = self.tab_drag.as_ref().filter(|(rel, _)| *rel == tab.rel).map(|(_, grab)| *grab);
            let left = match (dragged, ctx.pointer_latest_pos()) {
                (Some(grab), Some(pointer)) => {
                    let left = (pointer.x - bar.left() + scroll - grab).clamp(0.0, (total - width).max(0.0));
                    // Moving past the middle of a neighbor swaps the two tabs.
                    let half = |j: usize| full(j) / 2.0;
                    if i > 0 && left < slot - half(i - 1) {
                        moved = Some((i, i - 1));
                    } else if i + 1 < galleys.len() && left > slot + half(i + 1) {
                        moved = Some((i, i + 1));
                    }
                    ctx.animate_value_with_time(id.with("x"), left, 0.0)
                }
                _ => ctx.animate_value_with_time(id.with("x"), slot, 0.16),
            };
            let rect = place(left);
            let response = ui.interact(rect, id, Sense::click_and_drag());
            let active = self.picture.as_ref().or(project.active.as_ref()) == Some(&tab.rel);
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, &labels[i]));
            let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
            let on = ctx.animate_bool_responsive(id.with("on"), active);
            painter.rect_filled(rect, 0.0, p.chrome.lerp_to_gamma(p.editor, on));
            painter.vline(rect.right() - 0.5, rect.y_range(), Stroke::new(1.0, p.border));
            let line = Rect::from_center_size(pos2(rect.center().x, rect.top() + 1.0), vec2(width * on, 2.0));
            painter.rect_filled(line, 0.0, ACCENT);
            let color = p.muted.lerp_to_gamma(p.text, on);
            let button = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(20.0, 20.0));
            let at = pos2(rect.left() + 14.0, rect.center().y - galleys[i].size().y / 2.0);
            let before = painter.with_clip_rect(painter.clip_rect().with_max_x(painter.clip_rect().right().min(button.left())));
            before.galley_with_override_text_color(at, galleys[i].clone(), color);

            // While the tab grows, the button would be where people click to open it.
            let closing = ui.interact(button, id.with("close"), if opened < 1.0 { Sense::hover() } else { Sense::click() });
            closing.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t!("Close {name}", name = labels[i])));
            let hovered = response.hovered() || closing.hovered();
            if active && self.picture.is_none() && project.dirty() && !hovered {
                painter.circle_filled(button.center(), 3.5, p.muted);
            } else if active || hovered {
                if closing.hovered() {
                    painter.rect_filled(button, CornerRadius::same(4), p.hover);
                }
                painter.text(button.center(), Align2::CENTER_CENTER, icon::CLOSE, icon_font(12.0), p.muted);
            }
            if closing.clicked() || response.middle_clicked() {
                close = Some(tab.rel.clone());
            } else if response.clicked() {
                select = Some(tab.rel.clone());
            }
            if response.drag_started() {
                let grab = response.interact_pointer_pos().map_or(0.0, |pos| pos.x - rect.left());
                self.tab_drag = Some((tab.rel.clone(), grab));
                select = Some(tab.rel.clone());
            }
            if response.drag_stopped() {
                self.tab_drag = None;
            }
            if active {
                open_id = Some(response.id);
            }
            response.on_hover_text(&tab.rel);
        }
        // More tabs are hidden behind a soft edge.
        for (hidden, edge, inner) in
            [(scroll, bar.left(), bar.left() + 22.0), (total - bar.width() - scroll, bar.right(), bar.right() - 22.0)]
        {
            let strength = (hidden / 22.0).clamp(0.0, 1.0);
            if strength > 0.0 {
                let mut mesh = egui::Mesh::default();
                for (x, color) in [(edge, p.chrome.gamma_multiply(strength)), (inner, Color32::TRANSPARENT)] {
                    mesh.colored_vertex(pos2(x, bar.top() + 2.0), color);
                    mesh.colored_vertex(pos2(x, bar.bottom() - 1.0), color);
                }
                mesh.add_triangle(0, 1, 2);
                mesh.add_triangle(1, 2, 3);
                ui.painter().add(mesh);
            }
        }
        if let Some((from, to)) = moved {
            project.tabs.swap(from, to);
        }
        if let Some(rel) = close {
            self.close_tab(&rel);
        } else if let Some(rel) = select {
            self.select_file(&rel);
        }
        open_id
    }

    pub fn open_find(&mut self, replacing: bool, project: bool) {
        // Start from the selected text.
        if let Some((text, selection)) = self.project.as_ref().map(|p| &p.buffer).zip(self.selection.clone()) {
            let selected = &text[byte_at(text, selection.start)..byte_at(text, selection.end)];
            if !selected.is_empty() && !selected.contains('\n') {
                self.find.query = selected.to_owned();
            }
        }
        self.find.open = true;
        self.find.focus = true;
        self.find.replacing = replacing;
        self.find.project = project;
    }

    fn close_find(&mut self) {
        self.find.open = false;
        if let Some(name) = self.project.as_ref().and_then(|p| p.active.as_ref()) {
            self.focus_editor = Some(editor_id(name));
        }
    }

    fn update_matches(&mut self) {
        let find = &mut self.find;
        if !find.open {
            find.matches.clear();
            find.done_for = None;
            return;
        }
        let Some(project) = self.project.as_ref() else {
            return;
        };
        let key = (self.revision, find.query.clone(), find.match_case);
        if find.done_for.as_ref() != Some(&key) {
            let new_query = find.done_for.as_ref().is_none_or(|(_, query, case)| *query != key.1 || *case != key.2);
            find.matches = to_chars(&project.buffer, &search::find_all(&project.buffer, &find.query, find.match_case));
            if new_query {
                // Continue from the cursor, like other editors do.
                find.current = find.matches.iter().position(|m| m.start >= self.caret).unwrap_or(0);
                if let Some(m) = find.matches.get(find.current) {
                    self.goto = Some(Goto::Range(m.clone(), false));
                }
            }
            find.current = find.current.min(find.matches.len().saturating_sub(1));
            find.done_for = Some(key.clone());
        }
        if find.project && find.hits_for.as_ref() != Some(&key) {
            find.hits.clear();
            for (rel, text) in project.texts(is_text) {
                let mut from = 0;
                let mut line = 1;
                for m in search::find_all(&text, &find.query, find.match_case) {
                    line += text[from..m.start].matches('\n').count();
                    from = m.start;
                    let start = text[..m.start].rfind('\n').map_or(0, |i| i + 1);
                    let end = text[m.start..].find('\n').map_or(text.len(), |i| m.start + i);
                    let shown: String = text[start..end].trim().chars().take(200).collect();
                    find.hits.push(Hit { file: rel.clone(), line, text: shown });
                }
                if find.hits.len() > 1000 {
                    break;
                }
            }
            find.hits_for = Some(key);
            self.show_log = true;
            self.bottom_tab = BottomTab::Search;
        }
    }

    pub fn step_match(&mut self, forward: bool) {
        let count = self.find.matches.len();
        if count == 0 {
            return;
        }
        let step = if forward { 1 } else { count - 1 };
        self.find.current = (self.find.current + step) % count;
        self.goto = Some(Goto::Range(self.find.matches[self.find.current].clone(), false));
    }

    fn replace_one(&mut self) {
        let Some(m) = self.find.matches.get(self.find.current).cloned() else {
            return;
        };
        if let Some(project) = self.project.as_mut() {
            let bytes = byte_at(&project.buffer, m.start)..byte_at(&project.buffer, m.end);
            project.buffer.replace_range(bytes, &self.find.with);
        }
        self.text_changed();
        self.update_matches();
        // The match at the same index is now the next one, unless the new text matches too.
        let after = m.start + self.find.with.chars().count();
        self.find.current = self.find.matches.iter().position(|n| n.start >= after).unwrap_or(0);
        if let Some(next) = self.find.matches.get(self.find.current) {
            self.goto = Some(Goto::Range(next.clone(), false));
        }
    }

    fn replace_in_file(&mut self) {
        let Some(project) = self.project.as_mut() else {
            return;
        };
        let (text, count) = search::replace_all(&project.buffer, &self.find.query, &self.find.with, self.find.match_case);
        if count > 0 {
            project.buffer = text;
            self.text_changed();
        }
        self.toast(tn!("Replaced {count} match", "Replaced {count} matches", count), false);
    }

    /// Replaces in every file of the project. The user has confirmed this.
    pub fn replace_in_project(&mut self) {
        self.write_shared();
        if !self.save_active() {
            return;
        }
        let Some(project) = self.project.as_mut() else {
            return;
        };
        let mut total = 0;
        let mut failed = None;
        for (rel, text) in project.texts(is_text) {
            let (new, count) = search::replace_all(&text, &self.find.query, &self.find.with, self.find.match_case);
            if count == 0 {
                continue;
            }
            if let Err(e) = store::write(&project.root.join(&rel), new.as_bytes()) {
                failed = Some(t!("Could not save {name}: {reason}.", name = rel, reason = store::reason(&e)));
                continue;
            }
            total += count;
            if project.active.as_ref() == Some(&rel) {
                project.buffer = new.clone();
                project.saved = new;
            }
        }
        project.refresh();
        self.text_changed();
        self.recompile = true;
        match failed {
            Some(message) => self.toast(message, true),
            None => self.toast(tn!("Replaced {count} match", "Replaced {count} matches", total), false),
        }
    }

    fn find_bar(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let mut open = self.find.open;
        let mut step = None;
        let mut close = false;
        let mut replace = None;
        let height = if self.find.replacing { 76.0 } else { 42.0 };
        let height = ui.ctx().animate_value_with_time(Id::unique("find_height"), height, 0.16);
        let frame = Frame::new().fill(p.chrome).inner_margin(Margin { left: 12, right: 8, top: 7, bottom: 0 });
        egui::Panel::top("find_bar").exact_size(height).frame(frame).show_collapsible(ui, &mut open, |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            let field = (ui.available_width() - 290.0).clamp(90.0, 320.0);
            ui.horizontal(|ui| {
                let edit = egui::TextEdit::singleline(&mut self.find.query).hint_text(t!("Find")).desired_width(field);
                let response = ui.add(edit);
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("Find")));
                if std::mem::take(&mut self.find.focus) {
                    response.request_focus();
                    let mut state = TextEditState::load(ui.ctx(), response.id).unwrap_or_default();
                    let end = CCursor::new(self.find.query.chars().count());
                    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), end)));
                    state.store(ui.ctx(), response.id);
                }
                if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    step = Some(!ui.input(|i| i.modifiers.shift));
                    response.request_focus();
                }
                let count = self.find.matches.len();
                let text = match count {
                    _ if self.find.query.is_empty() => String::new(),
                    0 => t!("No results").into(),
                    _ => t!("{number} of {count}", number = self.find.current + 1, count),
                };
                let size = vec2(68.0, 20.0);
                ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_size(size);
                    ui.label(RichText::new(text).size(12.0).color(p.muted));
                });
                if icon_button(ui, icon::UP, t!("Previous match"), count > 0).clicked() {
                    step = Some(false);
                }
                if icon_button(ui, icon::DOWN, t!("Next match"), count > 0).clicked() {
                    step = Some(true);
                }
                ui.scope(|ui| {
                    let selection = &mut ui.visuals_mut().selection;
                    selection.bg_fill = p.selected;
                    selection.stroke.color = p.text;
                    ui.toggle_value(&mut self.find.match_case, "Aa").on_hover_text(t!("Match case"));
                    ui.toggle_value(&mut self.find.project, t!("Project")).on_hover_text(t!("Search all files (Ctrl+Shift+F)"));
                });
                close = icon_button(ui, icon::CLOSE, t!("Close search"), true).clicked();
            });
            if self.find.replacing {
                ui.horizontal(|ui| {
                    let edit = egui::TextEdit::singleline(&mut self.find.with).hint_text(t!("Replace with")).desired_width(field);
                    let response = ui.add(edit);
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("Replace with")));
                    let some = !self.find.matches.is_empty();
                    if ui.add_enabled(some, egui::Button::new(t!("Replace"))).clicked() {
                        replace = Some(false);
                    }
                    let any = if self.find.project { !self.find.hits.is_empty() } else { some };
                    if ui.add_enabled(any, egui::Button::new(t!("Replace all"))).clicked() {
                        replace = Some(true);
                    }
                });
            }
        });
        if open && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            close = true;
        }
        if close {
            self.close_find();
        }
        if let Some(forward) = step {
            self.step_match(forward);
        }
        match replace {
            Some(true) if self.find.project => self.dialog = Dialog::ReplaceAll,
            Some(true) => self.replace_in_file(),
            Some(false) => self.replace_one(),
            None => {}
        }
    }

    /// Handles the keys of the completion list before the editor sees them.
    fn completion_keys(&mut self, ui: &egui::Ui, id: Id) {
        let Some(completion) = self.completion.as_mut() else {
            return;
        };
        if !ui.memory(|m| m.has_focus(id)) {
            self.completion = None;
            return;
        }
        let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        let count = completion.items.len();
        if pressed(Key::ArrowDown) {
            completion.selected = (completion.selected + 1) % count;
        }
        if pressed(Key::ArrowUp) {
            completion.selected = (completion.selected + count - 1) % count;
        }
        if pressed(Key::Escape) {
            self.completion = None;
        } else if pressed(Key::Enter) || pressed(Key::Tab) {
            self.accept_completion(ui.ctx(), id);
        }
    }

    /// Enter in a list item starts the next one.
    fn continue_list(&mut self, ui: &egui::Ui, id: Id) {
        let enter = ui.input(|i| i.key_pressed(Key::Enter) && i.modifiers.is_none());
        if !enter || !ui.memory(|m| m.has_focus(id)) || self.selection.as_ref().is_none_or(|s| !s.is_empty()) {
            return;
        }
        let Some(project) = self.project.as_ref().filter(|p| p.active.as_deref().is_some_and(is_tex)) else {
            return;
        };
        if let Some(edit) = format::next_item(&project.buffer, byte_at(&project.buffer, self.caret)) {
            ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
            self.apply(edit, &[]);
        }
    }

    fn accept_completion(&mut self, ctx: &egui::Context, id: Id) {
        let (Some(completion), Some(project)) = (self.completion.take(), self.project.as_mut()) else {
            return;
        };
        let cursor = byte_at(&project.buffer, self.caret);
        let Some(item) = completion.items.get(completion.selected).filter(|_| project.buffer.get(completion.start..cursor).is_some())
        else {
            return;
        };
        let stop = item.insert.find('\u{0}').unwrap_or(item.insert.len());
        // A finished environment brings its own closing brace.
        let brace = item.insert.contains("}\n") && project.buffer[cursor..].starts_with('}');
        let cursor = cursor + usize::from(brace);
        project.buffer.replace_range(completion.start..cursor, &item.insert.replace('\u{0}', ""));
        let caret = project.buffer[..completion.start + stop].chars().count();
        let mut state = TextEditState::load(ctx, id).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(caret))));
        state.store(ctx, id);
        self.caret = caret;
        self.text_changed();
        self.suggest_now = true;
    }

    /// Looks for suggestions at the cursor after typing.
    fn update_completion(&mut self) {
        self.completion = None;
        let Some(project) = self.project.as_ref() else {
            return;
        };
        let cursor = byte_at(&project.buffer, self.caret);
        let names: Vec<String> = project.items.iter().filter(|i| !i.is_dir).map(|i| i.rel.clone()).collect();
        if let Some((start, items)) = latex::complete(&project.buffer, cursor, &project.index, &names) {
            self.completion = Some(Completion { start, items, selected: 0, since: self.completion_since, at: None });
        }
    }

    fn completion_list(&mut self, ui: &egui::Ui, p: &Palette, id: Id) {
        let Some(completion) = self.completion.as_mut() else {
            self.completion_since = Instant::now();
            return;
        };
        let Some(word) = completion.at else {
            return;
        };
        let ctx = ui.ctx();
        let shown = ease_out(completion.since.elapsed().as_secs_f32() / 0.12);
        if shown < 1.0 {
            ctx.request_repaint();
        }
        let rows = completion.items.len().min(VISIBLE_SUGGESTIONS);
        let size = vec2(360.0, rows as f32 * SUGGESTION_HEIGHT);
        let below = word.bottom() + 6.0 + size.y + 12.0 < ui.clip_rect().bottom();
        let slide = 4.0 * (1.0 - shown);
        let at = if below { word.left_bottom() + vec2(-8.0, 4.0 - slide) } else { word.left_top() - vec2(8.0, size.y + 14.0 - slide) };
        let first = completion.selected.saturating_sub(VISIBLE_SUGGESTIONS - 1);
        let mut accept = false;
        egui::Area::new(Id::unique("completion")).order(Order::Foreground).fixed_pos(at).show(ctx, |ui| {
            ui.set_opacity(shown);
            Frame::popup(ui.style()).inner_margin(Margin::same(4)).show(ui, |ui| {
                let (area, _) = ui.allocate_exact_size(size, Sense::hover());
                let row = |i: usize| {
                    let top = area.top() + i as f32 * SUGGESTION_HEIGHT;
                    Rect::from_min_size(pos2(area.left(), top), vec2(area.width(), SUGGESTION_HEIGHT))
                };
                // The highlight slides from row to row.
                let y = ctx.animate_value_with_time(Id::unique("completion_y"), row(completion.selected - first).top(), 0.08);
                let marked = Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), SUGGESTION_HEIGHT));
                ui.painter().rect_filled(marked, CornerRadius::same(4), p.selected);
                for (i, item) in completion.items.iter().enumerate().skip(first).take(rows) {
                    let rect = row(i - first);
                    let response = ui.interact(rect, Id::unique(("suggestion", i)), Sense::click());
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListBoxOption, true, &item.label));
                    if response.clicked() {
                        completion.selected = i;
                        accept = true;
                    }
                    let left = pos2(rect.left() + 8.0, rect.center().y);
                    let label = ui.painter().text(left, Align2::LEFT_CENTER, &item.label, FontId::monospace(13.0), p.text);
                    let detail = rect.with_min_x(label.right() + 14.0).with_max_x(rect.right() - 8.0);
                    let mut job = egui::text::LayoutJob::simple_singleline(item.detail.clone(), FontId::proportional(12.0), p.muted);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(detail.width().max(0.0));
                    let galley = ui.painter().layout_job(job);
                    let at = pos2(detail.right() - galley.size().x, rect.center().y - galley.size().y / 2.0);
                    ui.painter().galley(at, galley, p.muted);
                }
            });
        });
        if accept {
            self.accept_completion(ctx, id);
            ctx.memory_mut(|m| m.request_focus(id));
        }
    }

    pub fn editor(&mut self, ui: &mut egui::Ui) {
        let p = &self.colors();
        egui::CentralPanel::default().frame(Frame::new().fill(p.editor)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let title_id = if self.focus { None } else { self.tab_bar(ui, p) };
            if self.picture.is_some() && self.project.as_ref().is_some_and(|project| project.active.is_none()) {
                self.picture_view(ui, p);
                return;
            }
            let Some(name) = self.project.as_ref().and_then(|project| project.active.clone()) else {
                ui.add_space(ui.available_height() * 0.4);
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.label(semibold(t!("No file open")).size(14.0));
                    ui.label(RichText::new(t!("Choose a file on the left, or create one.")).color(p.muted));
                });
                return;
            };
            if self.goto.is_some() {
                self.picture = None;
            }
            if self.picture.is_some() {
                self.picture_view(ui, p);
                return;
            }
            self.toolbar(ui, p);
            self.find_bar(ui, p);
            self.symbol_panel(ui, p);
            self.update_matches();
            self.source(ui, p, &name, title_id);
        });
    }

    /// Shows a picture of the project instead of the text.
    fn picture_view(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let (Some(rel), Some(root)) = (self.picture.clone(), self.project.as_ref().map(|project| project.root.clone())) else {
            return;
        };
        self.pictures.update(ui.ctx());
        let shown = self.pictures.get(ui.ctx(), std::slice::from_ref(&root), &rel);
        let folder = |rel: &str| rel.rsplit_once('/').map_or(String::new(), |(folder, _)| folder.to_owned());
        let here = folder(&rel);
        let items = self.project.iter().flat_map(|project| &project.items);
        let near: Vec<String> =
            items.filter(|i| !i.is_dir && crate::project::is_picture(&i.rel) && folder(&i.rel) == here).map(|i| i.rel.clone()).collect();
        let mut add = false;
        let bar = Frame::new().fill(p.chrome).inner_margin(egui::Margin::symmetric(12, 0));
        egui::Panel::top("picture_bar").exact_size(38.0).frame(bar).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.label(semibold(&rel));
                if let crate::math::Shown::Ready { size, .. } = &shown {
                    if !rel.to_ascii_lowercase().ends_with(".pdf") {
                        ui.label(RichText::new(t!("{width} × {height} pixels", width = size.x, height = size.y)).color(p.muted));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.can_format() {
                        add = ui.button(t!("Add to document")).clicked();
                    }
                });
            });
        });
        let other = if near.len() > 1 { self.picture_strip(ui, p, &root, &rel, &near) } else { None };
        let space = ui.available_size() - egui::vec2(48.0, 48.0);
        // It appears softly, once for every picture.
        let opacity =
            ui.ctx().animate_bool_with_time(Id::unique(("picture", &rel)), matches!(shown, crate::math::Shown::Ready { .. }), 0.18);
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                let height = match &shown {
                    crate::math::Shown::Ready { size, .. } => size.y * (space.x / size.x).min(space.y / size.y).min(1.0),
                    _ => 20.0,
                };
                ui.add_space(((space.y + 48.0 - height) / 2.0).max(24.0));
                if matches!(shown, crate::math::Shown::Ready { .. }) {
                    ui.multiply_opacity(opacity.max(0.02));
                }
                crate::view::picture_in(ui, p, shown, space);
            });
        });
        if ui.input(|i| i.key_pressed(Key::Escape)) && self.project.as_ref().is_some_and(|project| project.active.is_some()) {
            self.picture = None;
        }
        if let Some(other) = other {
            self.select_file(&other);
        }
        if add {
            self.picture = None;
            self.insert_pictures(vec![root.join(&rel)], ui.ctx());
        }
    }

    /// Small versions of all pictures in the folder. Returns the one to show instead.
    fn picture_strip(&mut self, ui: &mut egui::Ui, p: &Palette, root: &std::path::Path, rel: &str, near: &[String]) -> Option<String> {
        const CELL: egui::Vec2 = egui::vec2(88.0, 62.0);
        let mut other = None;
        let index = near.iter().position(|n| n == rel);
        if ui.memory(|m| m.focused().is_none()) {
            let (left, right) = ui.input(|i| (i.key_pressed(Key::ArrowLeft), i.key_pressed(Key::ArrowRight)));
            let to = index.and_then(|i| {
                if left {
                    i.checked_sub(1)
                } else if right {
                    Some(i + 1)
                } else {
                    None
                }
            });
            other = to.and_then(|i| near.get(i)).cloned();
        }
        self.small_pictures.update(ui.ctx());
        let frame = Frame::new().fill(p.chrome).inner_margin(egui::Margin::symmetric(12, 8));
        egui::Panel::bottom("picture_strip").exact_size(CELL.y + 24.0).frame(frame).show(ui, |ui| {
            egui::ScrollArea::horizontal().auto_shrink([false, true]).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for one in near {
                        let (rect, response) = ui.allocate_exact_size(CELL, Sense::click());
                        let name = one.rsplit('/').next().unwrap_or(one);
                        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t!("Show {name}", name)));
                        let current = one == rel;
                        let on = ui.ctx().animate_bool_responsive(response.id.with("on"), current);
                        if current && {
                            let id = Id::unique("picture_strip_at");
                            ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<String>(id), one.clone())) != *one
                        } {
                            response.scroll_to_me(Some(egui::Align::Center));
                        }
                        if !ui.is_rect_visible(rect) {
                            continue;
                        }
                        let hover = ui.ctx().animate_bool_responsive(response.id.with("hover"), response.hovered());
                        ui.painter().rect_filled(rect, CornerRadius::same(6), p.raised.lerp_to_gamma(p.hover, hover));
                        if let crate::math::Shown::Ready { texture, size, .. } = self.small_pictures.get(ui.ctx(), &[root.to_owned()], one)
                        {
                            let room = rect.shrink(4.0).size();
                            let area = Rect::from_center_size(rect.center(), size * (room.x / size.x).min(room.y / size.y).min(1.0));
                            ui.painter().rect_filled(area, 0.0, egui::Color32::WHITE);
                            ui.painter().image(
                                texture.id(),
                                area,
                                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                egui::Color32::WHITE,
                            );
                        }
                        ui.painter().rect_stroke(
                            rect,
                            CornerRadius::same(6),
                            Stroke::new(2.0, ACCENT.gamma_multiply(on)),
                            egui::StrokeKind::Inside,
                        );
                        if response.clicked() {
                            other = Some(one.clone());
                        }
                        response.on_hover_text(name);
                    }
                });
            });
        });
        other
    }

    fn source(&mut self, ui: &mut egui::Ui, p: &Palette, name: &str, title_id: Option<Id>) {
        let id = editor_id(name);
        self.completion_keys(ui, id);
        self.continue_list(ui, id);
        let lower = name.to_ascii_lowercase();
        let latex = [".tex", ".sty", ".cls", ".bib", ".ltx", ".def"].iter().any(|e| lower.ends_with(e));
        let syntax = if latex {
            highlight::Syntax::Latex
        } else if lower.ends_with(".typ") {
            highlight::Syntax::Typst
        } else {
            highlight::Syntax::Plain
        };
        let spelled = [".tex", ".ltx", ".txt", ".md", ".typ"].iter().any(|e| lower.ends_with(e));
        let visual = self.cfg.visual && is_tex(name);
        if visual {
            // Wait until the mouse is released, so the text does not move away under the pointer.
            if !ui.input(|i| i.pointer.any_down()) {
                let text = self.project.as_ref().map_or("", |p| p.buffer.as_str());
                let focused = ui.memory(|m| m.has_focus(id));
                let selection = self.selection.as_ref().filter(|_| focused);
                let reveal = selection.map(|s| byte_at(text, s.start)..byte_at(text, s.end));
                self.tools.visual.reveal = reveal;
            }
        }
        let folders = if visual { self.picture_folders() } else { Vec::new() };
        let darkness = self.darkness;
        let mut open_table = None;
        let formula = self.formula_at_cursor();
        let mut formula_place = None;
        let Some(project) = self.project.as_mut() else {
            return;
        };

        let font = FontId::monospace(self.cfg.font_size);
        let digits = project.buffer.lines().count().max(1).to_string().len().max(3);
        let gutter = if visual { 28.0 } else { (digits as f32 * self.cfg.font_size * 0.6 + 30.0).min(120.0) };
        // In focus mode the text sits in a column in the middle.
        let focus = ui.ctx().animate_bool_responsive(Id::unique("focus_width"), self.focus);
        let focus = if visual { 1.0 } else { focus };
        let widest = if visual { VISUAL_WIDTH } else { FOCUS_WIDTH };
        let side = ((ui.available_width() - widest).max(0.0) / 2.0) * focus;
        let goto = self.goto.take();
        let mut changed = std::mem::take(&mut self.suggest_now);
        let mut typed = changed;
        let mut word = None;
        let mut show_in_pdf = false;
        let mut correction: Option<(Range<usize>, String)> = None;
        let mut learn = None;
        let mut command = None;

        // With many panels open, there may be little space left.
        let scroll = egui::ScrollArea::vertical().id_salt(("editor", name)).auto_shrink([false, false]).min_scrolled_height(0.0);
        scroll.show(ui, |ui| {
            let area = ui.max_rect().shrink2(vec2(side, 0.0));
            let current_line = ui.painter().add(Shape::Noop);
            let marks = ui.painter().add(Shape::Noop);
            let min_height = ui.available_height();
            let mut setting =
                visual::Setting { palette: p, font_size: self.cfg.font_size, width: 0.0, folders, files: project.items.len() };
            let tools = &mut self.tools;
            let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, width: f32| {
                if visual {
                    setting.width = width;
                    let job = tools.visual_layout(ui.ctx(), text.as_str(), &setting, darkness);
                    return ui.fonts_mut(|fonts| fonts.layout_job(job));
                }
                let job = tools.colored.layout_syntax(text.as_str(), syntax, font.clone(), p, width);
                ui.fonts_mut(|fonts| fonts.layout_job(job))
            };
            let output = ui
                .horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(side);
                    egui::TextEdit::multiline(&mut project.buffer)
                        .id(id)
                        .frame(Frame::NONE.inner_margin(Margin {
                            left: gutter as i8,
                            right: if visual { 28 } else { 16 },
                            top: if visual { 18 } else { 10 },
                            bottom: 40,
                        }))
                        .desired_width(area.width())
                        .min_size(vec2(0.0, min_height))
                        .lock_focus(true)
                        .layouter(&mut layouter)
                        .show(ui)
                })
                .inner;
            let response = &output.response.response;
            typed |= response.changed();
            changed |= response.changed();
            if let Some(title) = title_id {
                response.clone().labelled_by(title);
            } else {
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, name));
            }
            if self.focus_editor.take_if(|wanted| *wanted == id).is_some() {
                response.request_focus();
            }
            let galley = &output.galley;
            let origin = output.galley_pos;

            let mut active_y = None;
            if let Some(range) = output.cursor_range {
                let caret = galley.pos_from_cursor(range.primary).translate(origin.to_vec2());
                active_y = Some(caret.center().y);
                if range.is_empty() && !visual {
                    let band = Rect::from_x_y_ranges(area.x_range(), caret.y_range());
                    ui.painter().set(current_line, egui::epaint::RectShape::filled(band, 0.0, p.line));
                }
                let caret = range.primary.index.0;
                if caret != self.caret && !typed {
                    self.completion = None;
                }
                self.caret = caret;
                let ends = [range.primary.index.0, range.secondary.index.0];
                self.selection = Some(ends[0].min(ends[1])..ends[0].max(ends[1]));
            }

            // Line numbers, only for the rows in view.
            let clip = ui.clip_rect();
            let mut number = 1;
            let mut starts_line = true;
            let mut chars = 0;
            let mut visible: Option<Range<usize>> = None;
            let mut first_line = None;
            let mut last_line = 1;
            let mut caret_line = None;
            for row in &galley.rows {
                let y = origin.y + row.pos.y;
                let height = row.row.size.y;
                let count = row.char_count_including_newline();
                let count: usize = count.into();
                if y + height >= clip.top() && y <= clip.bottom() {
                    let current = active_y.is_some_and(|a| a >= y && a <= y + height);
                    if starts_line && !visual {
                        let color = if current { p.text } else { p.faint };
                        let at = pos2(area.left() + gutter - 16.0, y + height / 2.0);
                        let size = FontId::monospace(self.cfg.font_size - 1.5);
                        ui.painter().text(at, Align2::RIGHT_CENTER, number, size, color);
                    }
                    if current {
                        caret_line = Some(number);
                    }
                    first_line.get_or_insert(number);
                    last_line = number;
                    let from = visible.as_ref().map_or(chars, |v| v.start);
                    visible = Some(from..chars + count);
                }
                chars += count;
                starts_line = row.ends_with_newline;
                if starts_line {
                    number += 1;
                }
            }
            self.reading_line = caret_line.or(first_line).unwrap_or(1);
            let lines = first_line.unwrap_or(1) - 1..last_line;
            let checked = self.spelled_for.as_ref().is_some_and(|(revision, checked)| *revision == self.revision && *checked == lines);
            if !checked && !typed {
                let text = &project.buffer;
                self.misspelled =
                    if spelled { misspelled(&mut self.speller, &mut self.tools.colored, text, syntax, &lines) } else { Vec::new() };
                self.spelled_for = Some((self.revision, lines.clone()));
            }
            if !visual && !self.tools.colored.show(lines) {
                // After a jump to another part of the file.
                ui.ctx().request_discard("colors");
                ui.ctx().request_repaint();
            }

            // Marks for matches go behind the text, spelling lines under it.
            if let Some(visible) = visible.filter(|_| !typed) {
                let in_view = |r: &Range<usize>| r.end > visible.start && r.start < visible.end;
                let mut shapes = Vec::new();
                for (i, m) in self.find.matches.iter().enumerate().filter(|(_, m)| in_view(m)) {
                    let current = i == self.find.current;
                    let color = ACCENT.gamma_multiply(if current { 0.65 } else { 0.28 });
                    for rect in range_rects(galley, origin, m) {
                        shapes.push(egui::epaint::RectShape::filled(rect.expand(1.0), 2.0, color).into());
                    }
                }
                ui.painter().set(marks, Shape::Vec(shapes));
                for word in self.misspelled.iter().filter(|r| in_view(r)) {
                    // Wait until a word is finished.
                    if word.end == self.caret && response.has_focus() {
                        continue;
                    }
                    for rect in range_rects(galley, origin, word) {
                        // Hidden by the visual editor.
                        if rect.width() < 3.0 {
                            continue;
                        }
                        let y = rect.bottom() - 3.0;
                        let steps = (rect.width() / 2.5).ceil().max(1.0) as usize;
                        let wave = (0..=steps).map(|i| {
                            let x = (rect.left() + i as f32 * 2.5).min(rect.right());
                            pos2(x, y + if i % 2 == 0 { 0.0 } else { 1.8 })
                        });
                        ui.painter().add(Shape::line(wave.collect(), Stroke::new(1.0, p.error)));
                    }
                }
            }

            if let Some(share) = &self.share {
                let count = project.buffer.chars().count();
                for (person_id, person) in share.people.iter().filter(|(_, p)| p.path == name) {
                    let range = person.range.start.min(count)..person.range.end.min(count);
                    let caret = galley.pos_from_cursor(CCursor::new(range.end)).translate(origin.to_vec2());
                    let selected = if range.is_empty() { Vec::new() } else { range_rects(galley, origin, &range) };
                    crate::share::paint_cursor(ui, *person_id, person, caret, &selected);
                }
            }
            if visual {
                let tables = visual::paint(ui, galley, origin, &self.tools.visual.placed, &setting);
                if response.clicked() {
                    let pointer = response.interact_pointer_pos();
                    open_table = tables.iter().find(|(area, _)| pointer.is_some_and(|at| area.contains(at))).map(|(_, at)| *at);
                }
            } else if response.double_clicked() {
                show_in_pdf = true;
            }
            if response.secondary_clicked() {
                self.spell_menu = response.interact_pointer_pos().and_then(|pos| {
                    let at = galley.cursor_from_pos(pos - origin).index.0;
                    let range = self.misspelled.iter().find(|r| r.start <= at && at <= r.end)?.clone();
                    let text = &project.buffer;
                    let word = text[byte_at(text, range.start)..byte_at(text, range.end)].to_owned();
                    let suggestions = self.speller.suggest(&word);
                    Some((range, word, suggestions))
                });
            }
            response.context_menu(|ui| {
                ui.set_min_width(200.0);
                if let Some((range, word, suggestions)) = &self.spell_menu {
                    for suggestion in suggestions {
                        if ui.button(semibold(suggestion)).clicked() {
                            correction = Some((range.clone(), suggestion.clone()));
                            ui.close();
                        }
                    }
                    if suggestions.is_empty() {
                        ui.label(RichText::new(t!("No suggestions")).color(p.muted));
                    }
                    if menu_item(ui, &t!("Add \"{word}\" to dictionary", word), "") {
                        learn = Some(word.clone());
                    }
                    ui.separator();
                }
                for (label, key, request) in [
                    (t!("Cut"), "Ctrl+X", egui::ViewportCommand::RequestCut),
                    (t!("Copy"), "Ctrl+C", egui::ViewportCommand::RequestCopy),
                    (t!("Paste"), "Ctrl+V", egui::ViewportCommand::RequestPaste),
                ] {
                    if menu_item(ui, label, key) {
                        command = Some(request);
                    }
                }
                ui.separator();
                if menu_item(ui, t!("Show in PDF"), "Ctrl+J") {
                    show_in_pdf = true;
                }
            });

            if let Some(goto) = goto {
                let align = if matches!(goto, Goto::Select(_)) { None } else { Some(Align::Center) };
                let (range, focus) = match goto {
                    Goto::Line(line) => {
                        let lines = project.buffer.split_inclusive('\n').take(line.saturating_sub(1));
                        let start = lines.map(|l| l.chars().count()).sum::<usize>();
                        (start..start, true)
                    }
                    Goto::Range(range, focus) => (range, focus),
                    Goto::Select(range) => (range, true),
                };
                let mut state = output.state.clone();
                let ends = CCursorRange::two(CCursor::new(range.start), CCursor::new(range.end));
                state.cursor.set_char_range(Some(ends));
                state.store(ui.ctx(), id);
                self.caret = range.end;
                self.selection = Some(range.clone());
                if focus {
                    response.request_focus();
                }
                let rect = galley.pos_from_cursor(CCursor::new(range.start)).translate(origin.to_vec2());
                ui.scroll_to_rect(rect, align);
            }
            if typed {
                word = Some(());
            }
            if let Some(formula) = formula.as_ref().filter(|f| response.has_focus() && f.fits(&project.buffer)) {
                let ends = to_chars(&project.buffer, std::slice::from_ref(&formula.range));
                let rects = range_rects(galley, origin, &ends[0]);
                formula_place = Some((rects[0], rects[rects.len() - 1].bottom()));
            }
            // The list hangs under the start of the word being typed.
            if let Some(completion) = &mut self.completion {
                let start = project.buffer.get(..completion.start).map_or(0, |t| t.chars().count());
                let rect = galley.pos_from_cursor(CCursor::new(start)).translate(origin.to_vec2());
                completion.at = Some(rect);
            }
        });

        if let Some(request) = command {
            ui.memory_mut(|m| m.request_focus(id));
            ui.ctx().send_viewport_cmd(request);
        }
        if let Some((range, text)) = correction {
            if let Some(project) = self.project.as_mut() {
                let bytes = byte_at(&project.buffer, range.start)..byte_at(&project.buffer, range.end);
                project.buffer.replace_range(bytes, &text);
                changed = true;
            }
        }
        if let Some(word) = learn {
            self.speller.learn(&word);
            self.spelled_for = None;
        }
        if changed {
            self.text_changed();
        }
        if word.is_some() {
            if latex && !lower.ends_with(".bib") {
                self.update_completion();
            }
            ui.ctx().request_repaint();
        }
        if let Some(project) = self.project.as_ref() {
            let before = project.buffer.chars().take(self.caret);
            self.cursor = before.fold((1, 1), |(line, column), c| if c == '\n' { (line + 1, 1) } else { (line, column + 1) });
        }
        if show_in_pdf {
            self.show_in_pdf(false);
        }
        if let Some(at) = open_table {
            self.edit_table_at(at);
        }
        if let Some((formula, (place, bottom))) = formula.zip(formula_place) {
            self.formula_preview(ui, p, &formula, place, bottom);
        }
        self.completion_list(ui, p, id);
    }
}
