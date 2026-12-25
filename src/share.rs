// Shared projects in the window: starting and joining a session, exchanging changes and showing
// where the others are.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::text_edit::TextEditState;
use eframe::egui::{self, vec2, Align2, Color32, CornerRadius, FontId, Id, Rect, RichText, Sense};
use operational_transform::OperationSeq;

use super::*;
use crate::collab::{self, moved, safe_path, Doc, Invitation, Message, Session};
use crate::editor::editor_id;
use crate::theme::{icon, primary_button, semibold};

/// Dark enough for white text.
const COLORS: [Color32; 6] = [
    Color32::from_rgb(0x1F, 0x6F, 0xB5),
    Color32::from_rgb(0x8A, 0x4F, 0xBF),
    Color32::from_rgb(0x2E, 0x7D, 0x4F),
    Color32::from_rgb(0xB0, 0x30, 0x6A),
    Color32::from_rgb(0x9A, 0x5B, 0x00),
    Color32::from_rgb(0x55, 0x62, 0x70),
];

pub struct Person {
    pub name: String,
    pub path: String,
    pub range: Range<usize>,
    pub color: Color32,
    /// Last movement, to show the name for a moment.
    pub since: Instant,
}

/// The session this window takes part in.
pub struct Share {
    session: Session,
    root: PathBuf,
    docs: HashMap<String, Doc>,
    /// Size and time of the pictures that everyone has.
    pictures: HashMap<String, Option<(u64, std::time::SystemTime)>>,
    pub people: BTreeMap<u64, Person>,
    /// Files that still arrive before the project can be opened, or that the host has already.
    missing: u64,
    /// Texts that changed, but are not written to the disk yet.
    unwritten: HashSet<String>,
    written: Instant,
    looked: Instant,
    cursor: (String, usize, usize),
    cursor_sent: Instant,
    colors: usize,
}

pub struct ShareForm {
    name: String,
    relay: String,
    invitation: String,
    error: Option<String>,
    working: Option<Receiver<Result<(Session, Files), String>>>,
    use_relay: bool,
    /// Number and size of the files that would be shared.
    contents: Option<(usize, u64)>,
}

type Files = Vec<(String, Vec<u8>)>;

impl ShareForm {
    pub fn new(cfg: &Config) -> Self {
        let user = || std::env::var(if cfg!(windows) { "USERNAME" } else { "USER" }).unwrap_or_default();
        let name = if cfg.name.is_empty() { user() } else { cfg.name.clone() };
        let relay = cfg.relay.clone();
        Self { name, use_relay: !relay.is_empty(), relay, invitation: String::new(), error: None, working: None, contents: None }
    }
}

fn stamp(path: &Path) -> Option<(u64, std::time::SystemTime)> {
    let data = fs::metadata(path).ok()?;
    Some((data.len(), data.modified().ok()?))
}

/// Whether the folder a file goes to is really inside the project, and not a link to elsewhere.
fn stays_inside(root: &Path, path: &Path) -> bool {
    let existing = path.ancestors().skip(1).find(|p| p.exists());
    let (Some(folder), Ok(root)) = (existing.and_then(|p| p.canonicalize().ok()), root.canonicalize()) else {
        return false;
    };
    // Not into hidden folders such as `.git` either, which Windows also knows under other names.
    let hidden = |folder: &Path| folder.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
    folder.strip_prefix(root).is_ok_and(|inside| !hidden(inside)) && !path.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink())
}

fn write_file(root: &Path, rel: &str, bytes: &[u8]) -> Result<(), String> {
    let path = root.join(rel);
    if !safe_path(rel) || !stays_inside(root, &path) {
        return Err(t!("{name} was not saved, because it is outside the project.", name = rel));
    }
    let folder = path.parent().unwrap_or(root);
    fs::create_dir_all(folder)
        .and_then(|_| store::write(&path, bytes))
        .map_err(|e| t!("Could not save {name}: {reason}.", name = rel, reason = store::reason(&e)))
}

impl App {
    /// Number and size of the documents and pictures in the project folder.
    fn shareable_size(&self) -> (usize, u64) {
        let root = self.project.as_ref().map(|p| p.root.clone()).unwrap_or_default();
        let files = list_tree(&root).into_iter().filter(|i| !i.is_dir && safe_path(&i.rel));
        let sizes =
            files.filter_map(|i| Some(fs::metadata(root.join(i.rel)).ok()?.len())).filter(|size| *size <= collab::LARGEST_FILE as u64);
        sizes.fold((0, 0), |(count, total), size| (count + 1, total + size))
    }

    fn shareable_files(&self) -> Files {
        let Some(project) = self.project.as_ref() else {
            return Vec::new();
        };
        let names = list_tree(&project.root).into_iter().filter(|i| !i.is_dir && safe_path(&i.rel));
        // A link in a downloaded project could show others a private file.
        let names = names.filter(|i| stays_inside(&project.root, &project.root.join(&i.rel)));
        let small = |rel: &String| fs::metadata(project.root.join(rel)).is_ok_and(|m| m.len() <= collab::LARGEST_FILE as u64);
        names
            .map(|i| i.rel)
            .filter(small)
            .filter_map(|rel| Some((rel.clone(), fs::read(project.root.join(&rel)).ok()?)))
            .filter(|(rel, bytes)| !is_text(rel) || std::str::from_utf8(bytes).is_ok())
            .collect()
    }

    /// Returns whether the dialog should stay open.
    pub fn share_dialog(&mut self, ctx: &egui::Context, form: &mut ShareForm) -> bool {
        if let Some(result) = form.working.as_ref().and_then(|rx| rx.try_recv().ok()) {
            form.working = None;
            match result {
                Ok((session, files)) => {
                    let hosting = session.hosting;
                    self.start_session(session, files);
                    if !hosting {
                        return false;
                    }
                }
                Err(e) => form.error = Some(e),
            }
        }
        let p = &self.colors();
        let mut close = false;
        let mut leave = false;
        let mut copy = None;
        let (mut start, mut join) = (false, false);
        let response = theme::dialog(ctx, "Share").show(ctx, |ui| {
            theme::dialog_title(ui, t!("Work together"), 460.0);
            if let Some(share) = &self.share {
                if share.session.hosting {
                    let invitation = share.session.invitation.to_string();
                    ui.label(t!("Send this invitation to the people who should join. Whoever has it can read and change this project."));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let mut shown = invitation.as_str();
                        let edit = egui::TextEdit::singleline(&mut shown).desired_width(ui.available_width() - 90.0);
                        ui.add(edit.font(egui::TextStyle::Monospace));
                        if ui.button(t!("Copy")).clicked() {
                            copy = Some(invitation.clone());
                        }
                    });
                    ui.add_space(6.0);
                    let reach = if share.session.invitation.room.is_some() {
                        t!("They can join from anywhere.")
                    } else {
                        t!("They can join from the same network, such as your home or university. The firewall may ask you to allow it.")
                    };
                    ui.label(RichText::new(reach).color(p.muted));
                } else {
                    ui.label(t!("You are working in a shared project. Your copy stays on this computer when you leave."));
                }
                ui.add_space(12.0);
                ui.label(semibold(match share.people.len() {
                    0 => t!("Nobody else is here yet").to_owned(),
                    n => t!("{count} people", count = n + 1),
                }));
                for person in share.people.values() {
                    ui.horizontal(|ui| {
                        avatar(ui, person, 20.0);
                        ui.label(&person.name);
                        ui.label(RichText::new(&person.path).color(p.muted));
                    });
                }
            } else {
                let idle = form.working.is_none();
                let field = |ui: &mut egui::Ui, label: &str, hint: &str, text: &mut String| {
                    let name = ui.label(RichText::new(label).color(p.muted)).id;
                    ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(f32::INFINITY)).labelled_by(name);
                    ui.add_space(8.0);
                };
                field(ui, t!("Your name, shown to the others"), "", &mut form.name);
                let named = !form.name.trim().is_empty();
                if self.project.is_some() {
                    ui.add_space(6.0);
                    ui.label(semibold(t!("Share this project")));
                    let (count, size) = *form.contents.get_or_insert_with(|| self.shareable_size());
                    let folder = self.project.as_ref().map(|p| project::short_path(&p.root)).unwrap_or_default();
                    let what = t!(
                        "Everyone who joins gets the documents and pictures in {folder} ({files}, {size} MB).",
                        folder,
                        files = tn!("{count} file", "{count} files", count),
                        size = lang::decimal((size as f64 / 1e6).max(0.1), 1)
                    );
                    ui.label(RichText::new(what).color(p.muted));
                    ui.add_space(4.0);
                    ui.checkbox(&mut form.use_relay, t!("Let people outside my network join, through a relay"));
                    if form.use_relay {
                        field(ui, t!("Address of the relay"), "example.com", &mut form.relay);
                        let relay = t!("To run one, start rustytex --relay on any server. It only passes on encrypted data.");
                        ui.label(RichText::new(relay).color(p.muted));
                    }
                    ui.add_space(4.0);
                    start = primary_button(ui, idle && named, t!("Start sharing")).clicked();
                    ui.add_space(14.0);
                    ui.separator();
                    ui.add_space(8.0);
                }
                ui.label(semibold(t!("Join someone else's project")));
                ui.add_space(4.0);
                field(ui, t!("Invitation"), "192.168.1.5:47600#…", &mut form.invitation);
                join = ui.add_enabled(idle && named, egui::Button::new(t!("Join"))).clicked();
            }
            if let Some(error) = &form.error {
                ui.add_space(10.0);
                ui.label(RichText::new(error).color(p.error));
            }
            ui.add_space(14.0);
            theme::dialog_buttons(ui, |ui| {
                close = ui.button(t!("Close")).clicked();
                if let Some(share) = &self.share {
                    leave = ui.button(if share.session.hosting { t!("Stop sharing") } else { t!("Leave") }).clicked();
                }
                if form.working.is_some() {
                    ui.label(RichText::new(t!("Connecting…")).color(p.muted));
                    ui.add(egui::Spinner::new().size(14.0));
                }
            });
        });
        if let Some(text) = copy {
            ctx.copy_text(text);
            self.toast(t!("Invitation copied"), false);
        }
        if leave {
            self.write_shared();
            self.share = None;
            self.toast(t!("You left the shared project"), false);
            return false;
        }
        if start || join {
            form.error = None;
            self.cfg.name = form.name.trim().to_owned();
            self.cfg.relay = if form.use_relay { form.relay.trim().to_owned() } else { String::new() };
            save_config(&self.cfg);
            self.connect(ctx, form, start);
        }
        !close && !response.should_close()
    }

    fn connect(&mut self, ctx: &egui::Context, form: &mut ShareForm, host: bool) {
        let (tx, rx) = mpsc::channel();
        let name = self.cfg.name.clone();
        let window = ctx.clone();
        let wake: collab::Wake = Arc::new(move || window.request_repaint());
        let ctx = ctx.clone();
        if host {
            if !self.save_active() {
                return;
            }
            if form.use_relay && self.cfg.relay.is_empty() {
                form.error = Some(t!("Enter the address of the relay.").into());
                return;
            }
            let (count, size) = self.shareable_size();
            if count > collab::MOST_FILES || size > collab::LARGEST_PROJECT {
                form.error =
                    Some(t!("This folder has too many or too large files to share. Move the project into a folder of its own.").into());
                return;
            }
            let project = self.project.as_ref().map(ProjectState::name).unwrap_or_default();
            let relay = Some(self.cfg.relay.clone()).filter(|r| !r.is_empty());
            let files = self.shareable_files();
            std::thread::spawn(move || {
                let session = collab::host(&project, &name, files.clone(), relay.as_deref(), wake);
                let what = relay.map_or(t!("Could not start sharing").to_owned(), |relay| t!("Could not use the relay {relay}", relay));
                let _ = tx.send(session.map(|s| (s, files)).map_err(|e| format!("{what}: {}.", store::reason(&e))));
                ctx.request_repaint();
            });
        } else {
            let Some(invitation) = Invitation::parse(&form.invitation) else {
                form.error = Some(t!("This is not a complete invitation. Copy it again from the message you got.").into());
                return;
            };
            std::thread::spawn(move || {
                let _ = tx.send(collab::join(invitation, &name, wake).map(|s| (s, Vec::new())));
                ctx.request_repaint();
            });
        }
        form.working = Some(rx);
    }

    /// Takes part in a session. The host passes the files that it gave to the server.
    fn start_session(&mut self, session: Session, files: Files) {
        let root = self.project.as_ref().filter(|_| session.hosting).map(|p| p.root.clone()).unwrap_or_default();
        let mut docs = HashMap::new();
        let mut pictures = HashMap::new();
        for (path, bytes) in files {
            if !is_text(&path) {
                let stamp = stamp(&root.join(&path));
                pictures.insert(path, stamp);
            } else if let Ok(text) = String::from_utf8(bytes) {
                docs.insert(path, Doc::new(text, 0));
            }
        }
        self.share = Some(Share {
            session,
            root,
            docs,
            pictures,
            people: BTreeMap::new(),
            missing: 0,
            unwritten: HashSet::new(),
            written: Instant::now(),
            looked: Instant::now(),
            cursor: Default::default(),
            cursor_sent: Instant::now(),
            colors: 0,
        });
    }

    /// Writes changes from others to files that are not open.
    pub fn write_shared(&mut self) {
        let Some(share) = self.share.as_mut() else {
            return;
        };
        share.written = Instant::now();
        let mut failed = None;
        for path in share.unwritten.drain() {
            if let Some(doc) = share.docs.get(&path) {
                failed = write_file(&share.root, &path, doc.text.as_bytes()).err().or(failed);
            }
        }
        if let Some(message) = failed {
            self.toast(message, true);
        }
    }

    /// Sends what changed here and applies what arrived.
    pub fn update_share(&mut self, ctx: &egui::Context) {
        let Some(share) = self.share.as_mut() else {
            return;
        };
        let arriving = share.missing > 0 || share.root.as_os_str().is_empty();
        if !arriving && self.project.as_ref().is_none_or(|p| p.root != share.root) {
            self.write_shared();
            self.share = None;
            self.toast(t!("You left the shared project"), false);
            return;
        }
        self.send_typing();
        let started = Instant::now();
        loop {
            // Keep the window alive while a lot arrives.
            if started.elapsed() > Duration::from_millis(12) {
                ctx.request_repaint();
                break;
            }
            let Some(share) = self.share.as_mut() else {
                return;
            };
            match share.session.from.try_recv() {
                Ok(message) => {
                    if let Err(e) = self.receive(ctx, message) {
                        self.write_shared();
                        self.share = None;
                        self.toast(t!("The session ended. {reason}", reason = e), true);
                        return;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.write_shared();
                    self.share = None;
                    self.toast(t!("The session has ended. You keep a copy of the project."), false);
                    return;
                }
            }
        }
        let Some(share) = self.share.as_mut() else {
            return;
        };
        if !share.unwritten.is_empty() {
            if share.written.elapsed() > Duration::from_millis(500) {
                self.write_shared();
            } else {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }
        self.send_files();
        self.send_cursor(ctx);
        ctx.request_repaint_after(Duration::from_secs(2));
    }

    /// Sends changes of the open file.
    fn send_typing(&mut self) {
        let (Some(share), Some(project)) = (self.share.as_mut(), self.project.as_ref()) else {
            return;
        };
        let Some((path, doc)) = project.active.as_ref().and_then(|a| Some((a, share.docs.get_mut(a)?))) else {
            return;
        };
        if project.root != share.root || doc.text == project.buffer {
            return;
        }
        let op = collab::difference(&doc.text, &project.buffer);
        for person in share.people.values_mut().filter(|p| p.path == *path) {
            person.range = moved(&op, person.range.start)..moved(&op, person.range.end);
        }
        if let Some(message) = doc.change(path, &project.buffer) {
            let _ = share.session.to.send(message);
        }
    }

    /// Looks for files that were added or changed outside the open editor.
    fn send_files(&mut self) {
        let (Some(share), Some(project)) = (self.share.as_mut(), self.project.as_ref()) else {
            return;
        };
        if share.looked.elapsed() < Duration::from_secs(2) || share.missing > 0 {
            return;
        }
        share.looked = Instant::now();
        for item in list_tree(&share.root).into_iter().filter(|i| !i.is_dir && safe_path(&i.rel)) {
            let path = item.rel;
            if project.active.as_ref() == Some(&path) && share.docs.contains_key(&path) || share.unwritten.contains(&path) {
                continue;
            }
            let file = share.root.join(&path);
            let now = stamp(&file);
            if now.is_none_or(|(size, _)| size > collab::LARGEST_FILE as u64) {
                continue;
            }
            // Unchanged files are not read again.
            if share.pictures.get(&path) == Some(&now) {
                continue;
            }
            if !stays_inside(&share.root, &file) {
                continue;
            }
            let Ok(bytes) = fs::read(&file) else {
                continue;
            };
            share.pictures.insert(path.clone(), now);
            if !is_text(&path) {
                let _ = share.session.to.send(Message::File { path, bytes, revision: 0 });
                continue;
            }
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            match share.docs.get_mut(&path) {
                Some(doc) => {
                    if let Some(message) = doc.change(&path, &text) {
                        let _ = share.session.to.send(message);
                    }
                }
                None => {
                    let bytes = text.clone().into_bytes();
                    share.docs.insert(path.clone(), Doc::new(text, 0));
                    let _ = share.session.to.send(Message::File { path, bytes, revision: 0 });
                }
            }
        }
    }

    fn send_cursor(&mut self, ctx: &egui::Context) {
        let (Some(share), Some(project)) = (self.share.as_mut(), self.project.as_ref()) else {
            return;
        };
        let range = self.selection.clone().unwrap_or(self.caret..self.caret);
        let cursor = (project.active.clone().filter(|p| safe_path(p)).unwrap_or_default(), range.start, range.end);
        if cursor == share.cursor {
            return;
        }
        if share.cursor_sent.elapsed() < Duration::from_millis(80) {
            ctx.request_repaint_after(Duration::from_millis(80));
            return;
        }
        let (path, from, to) = cursor.clone();
        share.cursor = cursor;
        share.cursor_sent = Instant::now();
        let message = Message::Cursor { id: 0, name: String::new(), path, from: from as u64, to: to as u64 };
        let _ = share.session.to.send(message);
    }

    fn receive(&mut self, ctx: &egui::Context, message: Message) -> Result<(), String> {
        let Some(share) = self.share.as_mut() else {
            return Ok(());
        };
        match message {
            Message::Welcome { project, files, .. } => {
                if files > collab::MOST_FILES as u64 || !share.session.hosting && !share.root.as_os_str().is_empty() {
                    return Err(t!("It sent something that is not allowed.").into());
                }
                share.missing = files;
                if !share.session.hosting {
                    let name = project::sanitize_project_name(&project).unwrap_or_else(|_| t!("Project").into());
                    let parent = if cfg!(test) { std::env::temp_dir() } else { project::default_workspace() };
                    share.root = project::unique_dir(&parent, &t!("{name} (shared)", name));
                    fs::create_dir_all(&share.root)
                        .map_err(|e| t!("Could not create a folder for the project: {reason}.", reason = store::reason(&e)))?;
                    if files == 0 {
                        self.open_shared(ctx);
                    }
                }
            }
            Message::File { path, bytes, revision } => {
                if share.missing > 0 && share.session.hosting {
                    // The server repeats the files that came from here.
                    share.missing -= 1;
                    return Ok(());
                }
                self.receive_file(path, bytes, revision)?;
                if let Some(share) = self.share.as_mut().filter(|s| s.missing > 0) {
                    share.missing -= 1;
                    if share.missing == 0 {
                        self.open_shared(ctx);
                    }
                }
            }
            Message::Edit { path, op, .. } => {
                let doc = share.docs.get_mut(&path).ok_or(t!("A file is missing."))?;
                let op = doc.receive(op)?;
                if doc.text.len() > collab::LARGEST_FILE {
                    return Err(t!("A file became too large.").into());
                }
                self.show_change(ctx, &path, &op);
            }
            Message::Accepted { path } => {
                if let Some(message) = share.docs.get_mut(&path).and_then(|d| d.accepted(&path)) {
                    let _ = share.session.to.send(message);
                }
            }
            Message::Cursor { id, name, path, from, to } => {
                let new = !share.people.contains_key(&id);
                if new && share.people.len() >= collab::MOST_PEOPLE {
                    return Ok(());
                }
                let color = COLORS[share.colors % COLORS.len()];
                share.colors += usize::from(new);
                let limit = |n: u64| usize::try_from(n).unwrap_or(0).min(collab::LARGEST_FILE);
                let person = share.people.entry(id).or_insert_with(|| Person {
                    name: name.clone(),
                    path: String::new(),
                    range: 0..0,
                    color,
                    since: Instant::now(),
                });
                person.path = path;
                person.range = limit(from)..limit(to).max(limit(from));
                person.since = Instant::now();
                if new && share.missing == 0 {
                    self.toast(t!("{name} is here", name), false);
                }
            }
            Message::Left { id } => {
                if let Some(person) = share.people.remove(&id) {
                    self.toast(t!("{name} left", name = person.name), false);
                }
            }
            Message::Refused { reason } => return Err(lang::name(&reason).to_owned()),
            Message::Hello { .. } | Message::Pulse => {}
        }
        Ok(())
    }

    fn open_shared(&mut self, ctx: &egui::Context) {
        let Some(root) = self.share.as_ref().map(|s| s.root.clone()) else {
            return;
        };
        self.dialog = Dialog::None;
        if self.open_project(root, ctx, true) {
            self.toast(t!("You joined the shared project"), false);
        }
    }

    fn receive_file(&mut self, path: String, bytes: Vec<u8>, revision: u64) -> Result<(), String> {
        let Some(share) = self.share.as_mut() else {
            return Ok(());
        };
        if !safe_path(&path) {
            return Err(t!("It sent a file that is not allowed.").into());
        }
        if share.root.as_os_str().is_empty() {
            return Err(t!("It sent something that is not allowed.").into());
        }
        let others = share.pictures.iter().filter(|(p, _)| **p != path);
        let size: u64 = others.clone().filter_map(|(_, stamp)| Some(stamp.as_ref()?.0)).sum();
        if bytes.len() > collab::LARGEST_FILE || others.count() >= collab::MOST_FILES || size + bytes.len() as u64 > collab::LARGEST_PROJECT
        {
            return Err(t!("The project became too large.").into());
        }
        let mut renamed = None;
        let (stem, extension) = path.rsplit_once('.').unwrap_or((&path, "tex"));
        let other_name = format!("{stem}-mine.{extension}");
        let file = share.root.join(&path);
        if !share.docs.contains_key(&path) && !share.pictures.contains_key(&path) && stays_inside(&share.root, &file) && file.is_file() {
            // A file that is not shared, because of its size or encoding, must not be lost.
            fs::rename(&file, share.root.join(&other_name))
                .map_err(|e| t!("Could not keep your {path}: {reason}.", path, reason = store::reason(&e)))?;
            renamed = Some(other_name.clone());
        }
        if is_text(&path) {
            let text = String::from_utf8(bytes.clone()).map_err(|_| t!("It sent a damaged file."))?;
            if let Some(mine) = share.docs.get(&path).filter(|d| d.text != text) {
                // Someone else made a file with this name first. Keep this one under another name.
                write_file(&share.root, &other_name, mine.text.as_bytes())?;
                renamed = Some(other_name);
            }
            share.docs.insert(path.clone(), Doc::new(text, revision));
        }
        let arriving = share.missing > 0;
        if let Err(e) = write_file(&share.root, &path, &bytes) {
            if arriving {
                return Err(e);
            }
            // One bad file from a guest does not end the session for everyone.
            self.toast(e, true);
            return Ok(());
        }
        share.pictures.insert(path.clone(), stamp(&share.root.join(&path)));
        if !arriving {
            if let Some(project) = self.project.as_mut() {
                if project.active.as_ref() == Some(&path) {
                    project.buffer = String::from_utf8(bytes).unwrap_or_default();
                    project.saved = project.buffer.clone();
                    self.revision += 1;
                }
                project.refresh();
            }
            // The PDF may need the new file.
            self.recompile = self.cfg.live_preview;
        }
        if let Some(name) = renamed {
            self.toast(t!("Someone else made {path} first. Your version is now {name}.", path, name), false);
        }
        Ok(())
    }

    /// Shows a change that was already made to the shared text.
    fn show_change(&mut self, ctx: &egui::Context, path: &str, op: &OperationSeq) {
        let (Some(share), Some(project)) = (self.share.as_mut(), self.project.as_mut()) else {
            return;
        };
        for person in share.people.values_mut().filter(|p| p.path == path) {
            person.range = moved(op, person.range.start)..moved(op, person.range.end);
        }
        let Some(doc) = share.docs.get(path) else {
            return;
        };
        if project.active.as_deref() != Some(path) || project.root != share.root {
            share.unwritten.insert(path.to_owned());
            project.stale = true;
            return;
        }
        project.buffer = doc.text.clone();
        let id = editor_id(path);
        if let Some(mut state) = TextEditState::load(ctx, id) {
            if let Some(range) = state.cursor.char_range() {
                let [first, second] = [range.secondary, range.primary].map(|c| CCursor::new(moved(op, c.index.0)));
                state.cursor.set_char_range(Some(CCursorRange::two(first, second)));
            }
            // The editor's own undo would also take back what others wrote.
            state.clear_undoer();
            state.store(ctx, id);
        }
        self.caret = moved(op, self.caret);
        self.selection = self.selection.take().map(|s| moved(op, s.start)..moved(op, s.end));
        self.completion = None;
        self.text_changed();
    }

    /// Undo and redo for shared texts. Returns false if the editor should do it.
    pub fn undo_shared(&mut self, ctx: &egui::Context, again: bool) -> bool {
        self.send_typing();
        let (Some(share), Some(project)) = (self.share.as_mut(), self.project.as_ref()) else {
            return false;
        };
        let Some(path) = project.active.clone() else {
            return false;
        };
        let Some(doc) = share.docs.get_mut(&path) else {
            return false;
        };
        if let Some((op, message)) = doc.undo(&path, again) {
            if let Some(message) = message {
                let _ = share.session.to.send(message);
            }
            self.show_change(ctx, &path, &op);
        }
        true
    }

    /// The people in the session, shown in the top bar. Returns whether the button was clicked.
    pub fn people_button(&self, ui: &mut egui::Ui) -> bool {
        let mut clicked = theme::icon_button(ui, icon::PEOPLE, t!("Work together"), true).clicked();
        if let Some(share) = &self.share {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for person in share.people.values().take(5) {
                    clicked |= avatar(ui, person, 22.0).on_hover_text(&person.name).clicked();
                }
            });
        }
        clicked
    }

    #[cfg(test)]
    pub fn begin_session(&mut self, session: Session, host: bool) {
        let files = if host { self.shareable_files() } else { Vec::new() };
        self.start_session(session, files);
    }

    #[cfg(test)]
    pub fn files_for_test(&self) -> Files {
        self.shareable_files()
    }
}

fn avatar(ui: &mut egui::Ui, person: &Person, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &person.name));
    // New people appear softly.
    let shown = ui.ctx().animate_value_with_time(response.id.with("shown"), 1.0, 0.25);
    ui.painter().circle_filled(rect.center(), size / 2.0 * shown, person.color);
    let letter: String = person.name.chars().take(1).flat_map(char::to_uppercase).collect();
    let font = FontId::new(size * 0.5, theme::semibold_family());
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, letter, font, Color32::WHITE);
    response
}

/// Draws where another person is: a line at the cursor, with the name after a movement.
pub fn paint_cursor(ui: &egui::Ui, id: u64, person: &Person, caret: Rect, selection: &[Rect]) {
    let ctx = ui.ctx();
    for rect in selection {
        ui.painter().rect_filled(*rect, 2.0, person.color.gamma_multiply(0.22));
    }
    let key = Id::unique(("person", id));
    let x = ctx.animate_value_with_time(key.with("x"), caret.left(), 0.08);
    let caret = Rect::from_min_size(egui::pos2(x, caret.top()), vec2(2.0, caret.height()));
    ui.painter().rect_filled(caret, 1.0, person.color);
    let age = person.since.elapsed().as_secs_f32();
    let named = age < 2.5 || ui.rect_contains_pointer(caret.expand(6.0));
    if named {
        ctx.request_repaint_after(Duration::from_secs_f32((2.5 - age).max(0.05)));
    }
    let shown = ctx.animate_bool_with_time(key.with("name"), named, 0.2);
    if shown > 0.0 {
        let color = Color32::WHITE.gamma_multiply(shown);
        let galley = ui.painter().layout_no_wrap(person.name.clone(), FontId::proportional(11.0), color);
        let above = caret.top() - galley.size().y - 3.0 >= ui.clip_rect().top();
        let top = if above { caret.top() - galley.size().y - 3.0 } else { caret.bottom() };
        let flag = Rect::from_min_size(egui::pos2(x, top), galley.size() + vec2(10.0, 3.0));
        ui.painter().rect_filled(flag, CornerRadius::same(3), person.color.gamma_multiply(shown));
        ui.painter().galley(flag.min + vec2(5.0, 1.5), galley, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_from_others_stay_in_visible_folders() {
        let root = project::unique_dir(&std::env::temp_dir(), "rustytex-inside");
        fs::create_dir_all(root.join(".git/hooks")).unwrap();
        fs::create_dir_all(root.join("images")).unwrap();
        assert!(stays_inside(&root, &root.join("images/new/a.png")));
        assert!(!stays_inside(&root, &root.join(".git/hooks/a.tex")));
        assert!(!stays_inside(&root, &root.join("images/../../a.tex")));
        assert!(write_file(&root, "images/a.tex", b"x").is_ok() && write_file(&root, "../a.tex", b"x").is_err());
        let _ = fs::remove_dir_all(root);
    }
}
