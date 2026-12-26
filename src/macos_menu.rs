// Native macOS application menu bar (NSApplication.mainMenu).

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use eframe::egui;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};

use crate::lang;
use crate::spell::Language;
use crate::tools;
use crate::TopAction;

#[derive(Clone)]
pub enum MenuEvent {
    Action(TopAction),
    ToggleFiles,
    ToggleLog,
    Language(String),
    FontSize(f32),
    SwitchTheme,
}

#[derive(Clone, PartialEq)]
pub struct MenuState {
    pub project_open: bool,
    pub show_files: bool,
    pub show_log: bool,
    pub show_outline: bool,
    pub show_pdf: bool,
    pub live_preview: bool,
    pub dark: bool,
    pub language: String,
    pub spelling: Language,
    pub recent: Vec<PathBuf>,
}

static ACTIONS: Mutex<Vec<MenuEvent>> = Mutex::new(Vec::new());
static EVENTS: Mutex<Vec<MenuEvent>> = Mutex::new(Vec::new());
static LAST_STATE: Mutex<Option<MenuState>> = Mutex::new(None);
static EGUI_CTX: OnceLock<egui::Context> = OnceLock::new();

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RustytexMenuTarget"]
    struct MenuTarget;

    unsafe impl NSObjectProtocol for MenuTarget {}

    impl MenuTarget {
        #[unsafe(method(onMenuItem:))]
        fn on_menu_item(&self, sender: &NSMenuItem) {
            let tag = sender.tag();
            if tag >= 0 {
                if let Ok(actions) = ACTIONS.lock() {
                    if let Some(event) = actions.get(tag as usize) {
                        if let Ok(mut events) = EVENTS.lock() {
                            events.push(event.clone());
                        }
                        if let Some(ctx) = EGUI_CTX.get() {
                            ctx.request_repaint();
                        }
                    }
                }
            }
        }
    }
);

impl MenuTarget {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>();
        unsafe { msg_send![this, init] }
    }
}

pub fn take_events() -> Vec<MenuEvent> {
    EVENTS.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

pub fn sync(ctx: &egui::Context, state: &MenuState) {
    let _ = EGUI_CTX.set(ctx.clone());
    if let Ok(mut last) = LAST_STATE.lock() {
        if last.as_ref() == Some(state) {
            return;
        }
        *last = Some(state.clone());
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let mut actions = Vec::new();
    let target = MenuTarget::new(mtm);
    // Keep one MenuTarget alive for the lifetime of the app.
    thread_local! {
        static TARGET: std::cell::RefCell<Option<Retained<MenuTarget>>> = const { std::cell::RefCell::new(None) };
    }
    TARGET.with(|slot| *slot.borrow_mut() = Some(target.clone()));

    let main_menu = NSMenu::new(mtm);

    // Application menu (rustyteX)
    let app_menu = NSMenu::new(mtm);
    app_menu.addItem(&action_item(mtm, &target, &mut actions, t!("About rustyteX"), "", MenuEvent::Action(TopAction::About), true));
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    let hide_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &NSString::from_str("Hide rustyteX"),
            Some(sel!(hide:)),
            &NSString::from_str("h"),
        )
    };
    app_menu.addItem(&hide_item);
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    app_menu.addItem(&action_item(mtm, &target, &mut actions, t!("Quit"), "Ctrl+Q", MenuEvent::Action(TopAction::Quit), true));
    add_submenu(mtm, &main_menu, "rustyteX", &app_menu);

    // File menu
    let open = state.project_open;
    let file_menu = NSMenu::new(mtm);
    file_menu.addItem(&action_item(mtm, &target, &mut actions, t!("New project…"), "", MenuEvent::Action(TopAction::NewProject), true));
    file_menu.addItem(&action_item(mtm, &target, &mut actions, t!("New file…"), "Ctrl+N", MenuEvent::Action(TopAction::NewFile), open));
    file_menu.addItem(&NSMenuItem::separatorItem(mtm));
    file_menu.addItem(&action_item(
        mtm,
        &target,
        &mut actions,
        t!("Open folder…"),
        "Ctrl+O",
        MenuEvent::Action(TopAction::OpenFolder),
        true,
    ));
    if !state.recent.is_empty() {
        let recent_menu = NSMenu::new(mtm);
        for path in &state.recent {
            let label = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
            recent_menu.addItem(&action_item(
                mtm,
                &target,
                &mut actions,
                &label,
                "",
                MenuEvent::Action(TopAction::OpenRecent(path.clone())),
                true,
            ));
        }
        add_submenu(mtm, &file_menu, t!("Open recent"), &recent_menu);
    }
    file_menu.addItem(&action_item(mtm, &target, &mut actions, t!("Import ZIP…"), "", MenuEvent::Action(TopAction::ImportZip), true));
    file_menu.addItem(&action_item(mtm, &target, &mut actions, t!("Clone from GitHub…"), "", MenuEvent::Action(TopAction::Clone), true));
    file_menu.addItem(&NSMenuItem::separatorItem(mtm));
    file_menu.addItem(&action_item(mtm, &target, &mut actions, t!("Save"), "Ctrl+S", MenuEvent::Action(TopAction::Save), open));
    file_menu.addItem(&action_item(mtm, &target, &mut actions, t!("Export PDF…"), "Ctrl+E", MenuEvent::Action(TopAction::ExportPdf), open));
    file_menu.addItem(&action_item(mtm, &target, &mut actions, t!("Work together…"), "", MenuEvent::Action(TopAction::Share), open));
    file_menu.addItem(&action_item(mtm, &target, &mut actions, t!("Sync with GitHub…"), "", MenuEvent::Action(TopAction::Git), open));
    file_menu.addItem(&action_item(
        mtm,
        &target,
        &mut actions,
        t!("Export project as ZIP…"),
        "",
        MenuEvent::Action(TopAction::ExportZip),
        open,
    ));
    file_menu.addItem(&NSMenuItem::separatorItem(mtm));
    file_menu.addItem(&action_item(mtm, &target, &mut actions, t!("Close project"), "", MenuEvent::Action(TopAction::CloseProject), open));
    add_submenu(mtm, &main_menu, t!("File"), &file_menu);

    // Edit menu
    let edit_menu = NSMenu::new(mtm);
    for (title, key, sel_name) in [
        ("Undo", "z", sel!(undo:)),
        ("Redo", "Z", sel!(redo:)),
        ("Cut", "x", sel!(cut:)),
        ("Copy", "c", sel!(copy:)),
        ("Paste", "v", sel!(paste:)),
        ("Select All", "a", sel!(selectAll:)),
    ] {
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str(title),
                Some(sel_name),
                &NSString::from_str(key),
            )
        };
        edit_menu.addItem(&item);
    }
    edit_menu.addItem(&NSMenuItem::separatorItem(mtm));
    for (label, key, run) in [
        (t!("Find"), "Ctrl+F", TopAction::Find),
        (t!("Find and replace"), "Ctrl+H", TopAction::Replace),
        (t!("Find in project"), "Ctrl+Shift+F", TopAction::FindInProject),
        (t!("Show in PDF"), "Ctrl+J", TopAction::ShowInPdf),
    ] {
        edit_menu.addItem(&action_item(mtm, &target, &mut actions, label, key, MenuEvent::Action(run), open));
    }
    add_submenu(mtm, &main_menu, t!("Edit"), &edit_menu);

    // Insert menu
    let insert_menu = NSMenu::new(mtm);
    for (i, group) in tools::TOOLS.iter().enumerate() {
        if i > 0 {
            insert_menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        for (name, shortcut, _, tool) in *group {
            insert_menu.addItem(&action_item(
                mtm,
                &target,
                &mut actions,
                lang::text(name),
                shortcut,
                MenuEvent::Action(TopAction::Tool(*tool)),
                open,
            ));
        }
    }
    add_submenu(mtm, &main_menu, t!("Insert"), &insert_menu);

    // View menu
    let view_menu = NSMenu::new(mtm);
    view_menu.addItem(&action_item(
        mtm,
        &target,
        &mut actions,
        t!("Command palette…"),
        "Ctrl+Shift+P",
        MenuEvent::Action(TopAction::Palette),
        true,
    ));
    view_menu.addItem(&NSMenuItem::separatorItem(mtm));
    view_menu.addItem(&action_item(
        mtm,
        &target,
        &mut actions,
        if state.show_files { t!("Hide files") } else { t!("Show files") },
        "Ctrl+Shift+E",
        MenuEvent::ToggleFiles,
        open,
    ));
    view_menu.addItem(&action_item(
        mtm,
        &target,
        &mut actions,
        if state.show_log { t!("Hide log") } else { t!("Show log") },
        "Ctrl+L",
        MenuEvent::ToggleLog,
        open,
    ));
    view_menu.addItem(&action_item(
        mtm,
        &target,
        &mut actions,
        if state.show_outline { t!("Hide outline") } else { t!("Show outline") },
        "",
        MenuEvent::Action(TopAction::ToggleOutline),
        open,
    ));
    view_menu.addItem(&action_item(
        mtm,
        &target,
        &mut actions,
        if state.show_pdf { t!("Hide preview") } else { t!("Show preview") },
        "",
        MenuEvent::Action(TopAction::TogglePdf),
        open,
    ));
    view_menu.addItem(&action_item(mtm, &target, &mut actions, t!("Focus mode"), "", MenuEvent::Action(TopAction::Focus), open));
    view_menu.addItem(&action_item(mtm, &target, &mut actions, t!("Present PDF"), "", MenuEvent::Action(TopAction::Present), open));
    view_menu.addItem(&NSMenuItem::separatorItem(mtm));
    let live_item = action_item(mtm, &target, &mut actions, t!("Live preview"), "", MenuEvent::Action(TopAction::ToggleLive), true);
    live_item.setState(if state.live_preview { 1 } else { 0 });
    view_menu.addItem(&live_item);

    let lang_menu = NSMenu::new(mtm);
    for language in &lang::ALL {
        let item = action_item(mtm, &target, &mut actions, language.name, "", MenuEvent::Language(language.code.to_owned()), true);
        if state.language == language.code {
            item.setState(1);
        }
        lang_menu.addItem(&item);
    }
    add_submenu(mtm, &view_menu, t!("Language"), &lang_menu);

    let spell_menu = NSMenu::new(mtm);
    for language in Language::ALL {
        let item = action_item(mtm, &target, &mut actions, language.label(), "", MenuEvent::Action(TopAction::Spelling(language)), true);
        if state.spelling == language {
            item.setState(1);
        }
        spell_menu.addItem(&item);
    }
    add_submenu(mtm, &view_menu, t!("Spelling"), &spell_menu);

    view_menu.addItem(&NSMenuItem::separatorItem(mtm));
    view_menu.addItem(&action_item(mtm, &target, &mut actions, t!("Larger editor text"), "", MenuEvent::FontSize(1.0), true));
    view_menu.addItem(&action_item(mtm, &target, &mut actions, t!("Smaller editor text"), "", MenuEvent::FontSize(-1.0), true));
    view_menu.addItem(&NSMenuItem::separatorItem(mtm));
    view_menu.addItem(&action_item(
        mtm,
        &target,
        &mut actions,
        if state.dark { t!("Use light theme") } else { t!("Use dark theme") },
        "",
        MenuEvent::SwitchTheme,
        true,
    ));
    add_submenu(mtm, &main_menu, t!("View"), &view_menu);

    // Help menu
    let help_menu = NSMenu::new(mtm);
    help_menu.addItem(&action_item(mtm, &target, &mut actions, t!("Report a problem…"), "", MenuEvent::Action(TopAction::Report), true));
    help_menu.addItem(&action_item(mtm, &target, &mut actions, t!("About rustyteX"), "", MenuEvent::Action(TopAction::About), true));
    add_submenu(mtm, &main_menu, t!("Help"), &help_menu);

    if let Ok(mut stored) = ACTIONS.lock() {
        *stored = actions;
    }

    let app = NSApplication::sharedApplication(mtm);
    main_menu.setAutoenablesItems(false);
    app.setMainMenu(Some(&main_menu));
}

fn add_submenu(mtm: MainThreadMarker, parent: &NSMenu, title: &str, submenu: &NSMenu) {
    submenu.setTitle(&NSString::from_str(title));
    submenu.setAutoenablesItems(false);
    let item =
        unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), &NSString::from_str(title), None, &NSString::from_str("")) };
    item.setSubmenu(Some(submenu));
    parent.addItem(&item);
}

fn action_item(
    mtm: MainThreadMarker,
    target: &MenuTarget,
    actions: &mut Vec<MenuEvent>,
    title: &str,
    shortcut: &str,
    event: MenuEvent,
    enabled: bool,
) -> Retained<NSMenuItem> {
    let tag = actions.len() as isize;
    actions.push(event);
    let (key, flags) = parse_shortcut(shortcut);
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &NSString::from_str(title),
            Some(sel!(onMenuItem:)),
            &NSString::from_str(&key),
        )
    };
    if !key.is_empty() {
        item.setKeyEquivalentModifierMask(flags);
    }
    item.setTag(tag);
    item.setEnabled(enabled);
    unsafe {
        let obj: &AnyObject = &*(target as *const MenuTarget as *const AnyObject);
        item.setTarget(Some(obj));
    }
    item
}

fn parse_shortcut(shortcut: &str) -> (String, NSEventModifierFlags) {
    if shortcut.is_empty() {
        return (String::new(), NSEventModifierFlags::empty());
    }
    let mut flags = NSEventModifierFlags::empty();
    let mut key = String::new();
    for part in shortcut.split('+') {
        match part {
            "Ctrl" => flags |= NSEventModifierFlags::Command,
            "Shift" => flags |= NSEventModifierFlags::Shift,
            "Alt" => flags |= NSEventModifierFlags::Option,
            other => key = other.to_ascii_lowercase(),
        }
    }
    (key, flags)
}
