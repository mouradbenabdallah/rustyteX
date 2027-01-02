// The command palette: one search field for actions, files, headings and recent projects.

use std::time::Instant;

use eframe::egui::{self, pos2, vec2, Align2, CornerRadius, FontId, Frame, Id, Key, Margin, Modifiers, Rect, Sense};

use super::*;
use crate::search::fuzzy;
use crate::spell::Language;
use crate::theme::{icon, icon_font, Palette};
use crate::view::{ease_out, shortcut_label};

const ROW: f32 = 32.0;
const ROWS: usize = 10;

pub struct CommandPalette {
    query: String,
    selected: usize,
    since: Instant,
}

impl CommandPalette {
    pub fn new() -> Self {
        Self { query: String::new(), selected: 0, since: Instant::now() }
    }
}

struct Command {
    icon: &'static str,
    title: String,
    /// A shortcut or a place, shown on the right.
    detail: String,
    action: TopAction,
}

impl App {
    fn commands(&self) -> Vec<Command> {
        let mut out = Vec::new();
        let mut add = |title: &str, detail: &str, action| {
            out.push(Command { icon: icon::RIGHT, title: title.to_owned(), detail: shortcut_label(detail), action });
        };
        let open = self.project.is_some();
        let on_off = |on: bool, hide: &'static str, show: &'static str| if on { hide } else { show };
        if open {
            add(t!("Recompile"), "Ctrl+Enter", TopAction::Compile);
            add(t!("Find"), "Ctrl+F", TopAction::Find);
            add(t!("Find and replace"), "Ctrl+H", TopAction::Replace);
            add(t!("Find in project"), "Ctrl+Shift+F", TopAction::FindInProject);
            add(t!("Check before submitting"), "", TopAction::CheckBeforeSubmitting);
            add(t!("Version history"), "", TopAction::History);
            add(t!("Make slides from the report"), "", TopAction::MakeSlides);
            add(t!("Show cursor position in PDF"), "Ctrl+J", TopAction::ShowInPdf);
            add(t!("Present PDF"), "F5", TopAction::Present);
            add(if self.focus { t!("Leave focus mode") } else { t!("Focus mode") }, "F11", TopAction::Focus);
            add(on_off(self.show_files, t!("Hide files"), t!("Show files")), "Ctrl+Shift+E", TopAction::ToggleFiles);
            add(on_off(self.show_outline, t!("Hide outline"), t!("Show outline")), "", TopAction::ToggleOutline);
            add(on_off(self.show_pdf, t!("Hide preview"), t!("Show preview")), "", TopAction::TogglePdf);
            add(on_off(self.show_thumbs, t!("Hide page thumbnails"), t!("Show page thumbnails")), "", TopAction::ToggleThumbs);
            add(on_off(self.show_log, t!("Hide log"), t!("Show log")), "Ctrl+L", TopAction::ToggleLog);
            for (name, shortcut, _, tool) in tools::TOOLS.iter().copied().flatten() {
                let name = lang::text(name);
                let title = match tool {
                    Tool::Style(_) | Tool::Symbols => name.to_owned(),
                    _ => t!("Insert {name}", name = name.to_lowercase()),
                };
                add(&title, shortcut, TopAction::Tool(*tool));
            }
            add(if self.cfg.visual { t!("Use code editor") } else { t!("Use visual editor") }, "", TopAction::ToggleVisual);
            add(t!("Export PDF"), "Ctrl+E", TopAction::ExportPdf);
            add(t!("Export project as ZIP"), "", TopAction::ExportZip);
            add(t!("Work together"), "", TopAction::Share);
            let sync_label = match self.git_host() {
                git::Host::GitHub => t!("Sync with GitHub"),
                git::Host::GitLab => t!("Sync with GitLab"),
                git::Host::Overleaf => t!("Sync with Overleaf"),
                git::Host::Generic => t!("Sync with Git"),
            };
            add(sync_label, "", TopAction::Git);
            add(t!("Open project folder"), "", TopAction::OpenProjectFolder);
            add(t!("New file"), "Ctrl+N", TopAction::NewFile);
            add(t!("Save"), "Ctrl+S", TopAction::Save);
            add(t!("Close tab"), "Ctrl+W", TopAction::CloseTab);
            add(t!("Close project"), "", TopAction::CloseProject);
        }
        add(if self.cfg.live_preview { t!("Turn live preview off") } else { t!("Turn live preview on") }, "", TopAction::ToggleLive);
        add(if self.cfg.dark { t!("Use light theme") } else { t!("Use dark theme") }, "", TopAction::SwitchTheme);
        for language in Language::ALL {
            let current = if self.cfg.spelling == language { t!("current") } else { "" };
            add(&t!("Spelling: {language}", language = language.label()), current, TopAction::Spelling(language));
        }
        add(t!("Larger editor text"), "", TopAction::FontSize(1.0));
        add(t!("Smaller editor text"), "", TopAction::FontSize(-1.0));
        add(t!("New project"), "", TopAction::NewProject);
        add(t!("Open folder"), "Ctrl+O", TopAction::OpenFolder);
        add(t!("Import ZIP"), "", TopAction::ImportZip);
        add(t!("Clone Git repository"), "", TopAction::Clone);
        add(t!("Check for updates"), "", TopAction::CheckUpdates);
        add(t!("Report a problem"), "", TopAction::Report);
        add(t!("About rustyteX"), "", TopAction::About);
        if let Some(project) = &self.project {
            for item in project.items.iter().filter(|i| !i.is_dir && is_text(&i.rel)) {
                let folder = item.rel.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned();
                out.push(Command {
                    icon: icon::TEXT_FILE,
                    title: item.name.clone(),
                    detail: folder,
                    action: TopAction::OpenFile(item.rel.clone()),
                });
            }
            for heading in &project.outline {
                let action = TopAction::GoTo(heading.file.clone(), heading.line);
                out.push(Command { icon: icon::LIST, title: heading.title.clone(), detail: heading.file.clone(), action });
            }
        }
        for path in &self.cfg.recent {
            if self.project.as_ref().is_some_and(|p| p.root == *path) {
                continue;
            }
            let title = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
            let detail = path.parent().map(project::short_path).unwrap_or_default();
            out.push(Command { icon: icon::FOLDER, title, detail, action: TopAction::OpenRecent(path.clone()) });
        }
        out
    }

    pub fn command_palette(&mut self, ctx: &egui::Context) {
        let Some(state) = self.palette.as_ref() else {
            return;
        };
        let p: &Palette = &self.colors();
        let mut found: Vec<(usize, Command)> =
            self.commands().into_iter().filter_map(|c| Some((fuzzy(&c.title, &state.query)?, c))).collect();
        if !state.query.trim().is_empty() {
            found.sort_by_key(|(score, _)| *score);
        }
        let shown = ease_out(state.since.elapsed().as_secs_f32() / 0.16);
        if shown < 1.0 {
            ctx.request_repaint();
        }
        let Some(state) = self.palette.as_mut() else {
            return;
        };
        let count = found.len();
        let pressed = |key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if pressed(Key::ArrowDown) && count > 0 {
            state.selected = (state.selected + 1) % count;
        }
        if pressed(Key::ArrowUp) && count > 0 {
            state.selected = (state.selected + count - 1) % count;
        }
        state.selected = state.selected.min(count.saturating_sub(1));
        let mut run = pressed(Key::Enter).then_some(state.selected);
        let mut close = pressed(Key::Escape);

        let screen = ctx.content_rect();
        let width = (screen.width() - 40.0).min(580.0);
        let frame = Frame::popup(&ctx.global_style()).inner_margin(Margin::same(8));
        let area =
            egui::Modal::default_area(Id::unique("command_palette")).anchor(Align2::CENTER_TOP, vec2(0.0, 70.0 - 8.0 * (1.0 - shown)));
        let modal = egui::Modal::new(Id::unique("command_palette"))
            .area(area)
            .frame(frame)
            .backdrop_color(egui::Color32::from_black_alpha((70.0 * shown) as u8))
            .show(ctx, |ui| {
                ui.set_opacity(shown);
                ui.set_width(width);
                let edit = egui::TextEdit::singleline(&mut state.query)
                    .hint_text(t!("Search commands, files, headings and projects"))
                    .font(FontId::proportional(15.0))
                    .frame(Frame::NONE.inner_margin(Margin::symmetric(8, 6)))
                    .desired_width(f32::INFINITY);
                let response = ui.add(edit);
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("Search commands")));
                response.request_focus();
                if response.changed() {
                    state.selected = 0;
                }
                ui.add_space(4.0);
                ui.separator();
                let rows = count.clamp(1, ROWS);
                let height = ctx.animate_value_with_time(Id::unique("palette_height"), rows as f32 * ROW, 0.12);
                let (list, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                let first = state.selected.saturating_sub(ROWS - 1);
                let painter = ui.painter().with_clip_rect(list);
                if count == 0 {
                    let at = pos2(list.left() + 8.0, list.top() + ROW / 2.0);
                    painter.text(at, Align2::LEFT_CENTER, t!("Nothing found"), FontId::proportional(13.0), p.muted);
                    return;
                }
                let row = |i: usize| {
                    let top = list.top() + i as f32 * ROW;
                    Rect::from_min_size(pos2(list.left(), top), vec2(list.width(), ROW))
                };
                let y = ctx.animate_value_with_time(Id::unique("palette_y"), (state.selected - first) as f32 * ROW, 0.08);
                let marked = Rect::from_min_size(pos2(list.left(), list.top() + y), vec2(list.width(), ROW));
                painter.rect_filled(marked, CornerRadius::same(5), p.selected);
                for (i, (_, command)) in found.iter().enumerate().skip(first).take(ROWS) {
                    let rect = row(i - first);
                    let response = ui.interact(rect, Id::unique(("command", i)), Sense::click());
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListBoxOption, true, &command.title));
                    if response.clicked() {
                        run = Some(i);
                    }
                    if response.hovered() && ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                        state.selected = i;
                    }
                    let center = rect.center().y;
                    painter.text(pos2(rect.left() + 10.0, center), Align2::LEFT_CENTER, command.icon, icon_font(14.0), p.muted);
                    let detail = painter.text(
                        pos2(rect.right() - 10.0, center),
                        Align2::RIGHT_CENTER,
                        &command.detail,
                        FontId::proportional(12.0),
                        p.muted,
                    );
                    let mut job = egui::text::LayoutJob::simple_singleline(command.title.clone(), FontId::proportional(13.5), p.text);
                    job.wrap = egui::text::TextWrapping::truncate_at_width((detail.left() - rect.left() - 46.0).max(20.0));
                    let galley = painter.layout_job(job);
                    painter.galley(pos2(rect.left() + 34.0, center - galley.size().y / 2.0), galley, p.text);
                }
            });
        close |= modal.should_close();
        if close || run.is_some() {
            self.palette = None;
            if let Some(name) = self.project.as_ref().and_then(|p| p.active.as_ref()) {
                self.focus_editor = Some(editor::editor_id(name));
            }
        }
        if let Some((_, command)) = run.filter(|i| *i < count).map(|i| found.swap_remove(i)) {
            self.handle_action(command.action, ctx);
        }
    }
}
