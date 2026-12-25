// Opening, saving and closing files and projects.

use super::*;

#[test]
fn a_long_list_shows_the_open_file() {
    let dir = project::unique_dir(&std::env::temp_dir(), "rustytex-ui-long");
    for i in 0..30 {
        fs::create_dir_all(dir.join(format!("folder{i:02}/more"))).unwrap();
        (0..12).for_each(|k| fs::write(dir.join(format!("folder{i:02}/more/part{k:02}.tex")), "x").unwrap());
    }
    fs::write(dir.join("article.tex"), "\\documentclass{article}\\begin{document}x\\end{document}").unwrap();
    let mut ui = open_file(&dir);
    ui.state_mut().compile_rx = None;
    ui.run_steps(60);
    let row = |ui: &Harness<App>, name: &str| ui.query_by_role_and_label(Role::ListItem, name).map(|r| r.rect());
    // Below 30 closed folders.
    assert!(row(&ui, "article.tex").is_some_and(|r| r.top() > 0.0 && r.bottom() < 800.0));
    assert!(row(&ui, "part00.tex").is_none());
    // Opening a file elsewhere opens its folders, and scrolls to it.
    assert!(ui.state_mut().select_file("folder17/more/part11.tex"));
    ui.run_steps(90);
    assert!(row(&ui, "part11.tex").is_some_and(|r| r.top() > 0.0 && r.bottom() < 800.0));
    assert!(row(&ui, "folder17").is_some());
    // Afterwards the list stays where the user puts it.
    assert!(!ui.state().show_row);
    ui.get_by_role_and_label(Role::ListItem, "folder17").click();
    ui.run_steps(60);
    assert!(row(&ui, "part11.tex").is_none() && !ui.state().show_row);
    let _ = fs::remove_dir_all(dir);
}

/// A document that was saved in a folder with thousands of other things.
#[test]
#[ignore]
fn times_a_big_folder() {
    let dir = std::env::temp_dir().join("rustytex-big-folder");
    if !dir.exists() {
        for i in 0..40 {
            for j in 0..40 {
                let folder = dir.join(format!("app{i}/part{j}"));
                fs::create_dir_all(&folder).unwrap();
                (0..20).for_each(|k| fs::write(folder.join(format!("file{k}.txt")), "Some text\n".repeat(200)).unwrap());
            }
        }
        fs::write(dir.join("article.tex"), "\\documentclass{article}\\begin{document}x\\end{document}").unwrap();
    }
    let start = Instant::now();
    let mut ui = open_file(&dir.join("article.tex"));
    println!("open: {:?}, {} items", start.elapsed(), ui.state().project.as_ref().unwrap().items.len());
    ui.run_steps(60);
    let start = Instant::now();
    ui.run_steps(20);
    println!("one frame: {:?}", start.elapsed() / 20);
    let start = Instant::now();
    ui.state_mut().project.as_mut().unwrap().refresh();
    println!("refresh: {:?}", start.elapsed());
    assert!(ui.query_by_role_and_label(Role::ListItem, "article.tex").is_some());
}

#[test]
fn a_chapter_opens_with_its_document() {
    let base = project::unique_dir(&std::env::temp_dir(), "rustytex-ui-whole");
    fs::create_dir_all(base.join("Rapport/chapitres")).unwrap();
    fs::create_dir_all(base.join("alone")).unwrap();
    let whole = "\\documentclass{report}\n\\begin{document}\nHello\n\\include{chapitres/un}\n\\end{document}\n";
    fs::write(base.join("Rapport/mon rapport.tex"), whole).unwrap();
    fs::write(base.join("Rapport/chapitres/un.tex"), "\\chapter{One}\n\nThe first line.\n").unwrap();
    fs::write(base.join("alone/a.tex"), "\\section{Alone}\nLe texte et la figure.\n").unwrap();
    let files = |app: &App| {
        let p = app.project.as_ref().unwrap();
        (p.name(), p.active.clone().unwrap(), p.document().unwrap())
    };
    let name = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
    // By double-clicking the chapter, and by opening the folder with the chapters.
    let app = start_app(&base.join("Rapport/chapitres/un.tex"));
    assert_eq!(files(&app), name("Rapport", "chapitres/un.tex", "mon rapport.tex"));
    let app = start_app(&base.join("Rapport/chapitres"));
    assert_eq!(files(&app), name("Rapport", "mon rapport.tex", "mon rapport.tex"));
    assert!(app.toast.as_ref().is_some_and(|(text, error, _)| text.contains("“chapitres” belongs to") && !error));

    // The document may also be further down.
    let mut ui = open_file(&base);
    let document = base.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(files(ui.state()), name(&document, "Rapport/mon rapport.tex", "Rapport/mon rapport.tex"));
    if ui.state().texbin.is_some() {
        let wait = |ui: &mut Harness<App>| {
            let start = Instant::now();
            while ui.state().compile_rx.is_some() && start.elapsed() < Duration::from_secs(90) {
                std::thread::sleep(Duration::from_millis(20));
                ui.run_steps(1);
            }
            assert!(ui.state().compile_rx.is_none(), "timed out");
        };
        wait(&mut ui);
        assert!(ui.state().errors.is_empty(), "{:?}", ui.state().errors);
        assert_eq!(ui.state().pdf.as_ref().unwrap().pages.len(), 2);
        // Between the chapter and the PDF.
        assert!(ui.state_mut().select_file("Rapport/chapitres/un.tex"));
        ui.run_steps(3);
        ui.state_mut().cursor = (3, 1);
        ui.state_mut().show_in_pdf(true);
        let (page, area, _) = ui.state().pdf.as_ref().unwrap().flash.unwrap();
        assert_eq!(page, 1);
        assert!(ui.state_mut().select_file("alone/a.tex"));
        ui.state_mut().show_in_source(1, area.left + 30.0, (area.top + area.bottom) / 2.0);
        assert_eq!(files(ui.state()).1, "Rapport/chapitres/un.tex");
        // A mistake in the chapter names the file, and can be repaired.
        write(&mut ui, "\\chapter{One}\n\n\\textbff{x}\n");
        ui.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
        ui.run_steps(2);
        wait(&mut ui);
        let problem = ui.state().errors[0].clone();
        assert_eq!(problem.place, Some(("Rapport/chapitres/un.tex".to_owned(), 3)));
        ui.state_mut().repair(&problem.fix.unwrap());
        assert_eq!(buffer(&ui), "\\chapter{One}\n\n\\textbf{x}\n");
    }

    // A part without any document gets one answer instead of many errors.
    let mut ui = open_file(&base.join("alone"));
    assert!(ui.state().compile_rx.is_none());
    let problems = ui.state().errors.clone();
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].title, "This is only a part of a document");
    ui.get_by_label("Make it a document").click();
    ui.run_steps(3);
    let text = fs::read_to_string(base.join("alone/a.tex")).unwrap();
    assert_eq!(text, "\\documentclass[12pt,a4paper]{article}\n\\usepackage[french]{babel}\n\n\\begin{document}\n\n\\section{Alone}\nLe texte et la figure.\n\n\\end{document}\n");
    assert_eq!(ui.state().compile_rx.is_some(), ui.state().texbin.is_some());
    let _ = fs::remove_dir_all(base);
}

#[test]
fn files_and_folders_open_by_clicking() {
    let (dir, mut ui) = open_app("files");
    ui.get_by_role_and_label(Role::ListItem, "intro.tex").click();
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
fn welcome_page_lists_and_opens_recent_projects() {
    let (dir, mut ui) = open_app("welcome");
    let name = dir.file_name().unwrap().to_string_lossy().into_owned();
    for _ in 0..2 {
        ui.key_press_modifiers(Modifiers::COMMAND, Key::W);
        ui.run_steps(5);
    }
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
fn many_tabs_stay_usable() {
    let (dir, mut ui) = open_app("many-tabs");
    let names: Vec<String> = (0..16).map(|i| format!("chapter {i:02}.tex")).collect();
    for name in &names {
        fs::write(dir.join(name), "x").unwrap();
        assert!(ui.state_mut().select_file(name));
    }
    std::thread::sleep(Duration::from_millis(220));
    ui.run_steps(30);
    let active = |ui: &Harness<App>| ui.state().project.as_ref().unwrap().active.clone().unwrap();
    let tab = |ui: &Harness<App>, i: usize| ui.get_by_role_and_label(Role::Tab, &names[i]).rect();
    let scroll = |ui: &mut Harness<App>, at: egui::Pos2, lines: f32| {
        ui.event(Event::PointerMoved(at));
        let (unit, source, phase) = (egui::MouseWheelUnit::Line, egui::MouseWheelSource::Unknown, egui::TouchPhase::Move);
        ui.event(Event::MouseWheel { unit, delta: vec2(0.0, lines), source, phase, modifiers: Modifiers::NONE });
        ui.run_steps(40);
    };
    // The last one was opened last, so it is in view. A click in its middle does not close it.
    let bar = egui::Rangef::new(tab(&ui, 15).right() - 400.0, tab(&ui, 15).right());
    for i in [14, 13, 15] {
        assert!(tab(&ui, i).width() > 90.0 && bar.contains(tab(&ui, i).center().x), "{:?}", tab(&ui, i));
        ui.get_by_role_and_label(Role::Tab, &names[i]).click();
        ui.run_steps(5);
        assert_eq!(active(&ui), names[i]);
    }
    assert_eq!(ui.state().project.as_ref().unwrap().tabs.len(), 17);
    // The wheel moves the tabs, up to the first one.
    let first = tab(&ui, 0).left();
    let inside = tab(&ui, 15).center();
    scroll(&mut ui, inside, 1.0);
    assert!(tab(&ui, 0).left() > first + 20.0);
    scroll(&mut ui, inside, 100.0);
    assert_eq!(ui.state().tab_scroll, 0.0);
    ui.get_by_role_and_label(Role::Tab, &names[0]).click();
    ui.run_steps(5);
    assert_eq!(active(&ui), names[0]);
    // Going to a hidden one shows it.
    assert!(ui.state_mut().select_file(&names[12]));
    ui.run_steps(40);
    assert!(bar.contains(tab(&ui, 12).center().x), "{:?}", tab(&ui, 12));
    // Fewer tabs fill the bar from the start again.
    for name in &names[2..] {
        ui.state_mut().close_tab(name);
    }
    ui.run_steps(40);
    assert_eq!(ui.state().tab_scroll, 0.0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn tabs_open_switch_and_close() {
    let (dir, mut ui) = open_app("tabs");
    let tabs = |ui: &Harness<App>| -> Vec<String> { ui.state().project.as_ref().unwrap().tabs.iter().map(|t| t.rel.clone()).collect() };
    let active = |ui: &Harness<App>| ui.state().project.as_ref().unwrap().active.clone();
    ui.get_by_role_and_label(Role::ListItem, "intro.tex").click();
    ui.run_steps(5);
    std::thread::sleep(Duration::from_millis(220));
    ui.run_steps(20);
    assert_eq!(tabs(&ui), ["main.tex", "parts/intro.tex"]);
    ui.key_press_modifiers(Modifiers::COMMAND, Key::Tab);
    ui.run_steps(3);
    assert_eq!(active(&ui).as_deref(), Some("main.tex"));
    ui.get_by_role_and_label(Role::Tab, "intro.tex").click();
    ui.run_steps(3);
    assert_eq!(active(&ui).as_deref(), Some("parts/intro.tex"));

    // Dragging a tab past its neighbor swaps them.
    let from = ui.get_by_role_and_label(Role::Tab, "intro.tex").rect().center();
    ui.event(Event::PointerMoved(from));
    ui.event(Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    for step in 0..12 {
        ui.event(Event::PointerMoved(from - vec2(step as f32 * 10.0, 0.0)));
        ui.run_steps(1);
    }
    let end = from - vec2(110.0, 0.0);
    ui.event(Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    ui.run_steps(20);
    assert_eq!(tabs(&ui), ["parts/intro.tex", "main.tex"]);

    ui.get_by_label("Close intro.tex").click();
    ui.run_steps(3);
    assert_eq!(active(&ui).as_deref(), Some("main.tex"));
    assert_eq!(tabs(&ui), ["main.tex"]);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn unsaved_text_survives_switching_tabs() {
    let (dir, mut ui) = open_app("switch");
    write(&mut ui, "changed text");
    ui.get_by_role_and_label(Role::ListItem, "intro.tex").click();
    ui.run_steps(5);
    assert_eq!(fs::read_to_string(dir.join("main.tex")).unwrap(), "changed text");
    ui.key_press_modifiers(Modifiers::COMMAND, Key::Tab);
    ui.run_steps(3);
    assert_eq!(buffer(&ui), "changed text");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn zip_files_are_exported_and_imported() {
    let (dir, mut ui) = open_app("zip");
    let zip = dir.with_extension("zip");
    let ctx = ui.ctx.clone();
    let message = |ui: &mut Harness<App>| {
        finish_work(ui);
        ui.state().toast.as_ref().map_or(String::new(), |(message, ..)| message.clone())
    };
    ui.state_mut().export_zip(dir.clone(), zip.clone(), &ctx);
    assert!(message(&mut ui).starts_with("Project exported to "));
    assert!(ui.state_mut().open_path(&zip, &ctx));
    assert_eq!(message(&mut ui), "Project imported from ZIP");
    let root = ui.state().project.as_ref().unwrap().root.clone();
    assert!(root.starts_with(dir.with_extension("imported")) && root.join("parts/intro.tex").is_file(), "{root:?}");
    // A file that is no ZIP file leaves everything as it is.
    fs::write(&zip, b"Rar!\x1a\x07\x01\x00").unwrap();
    assert!(ui.state_mut().open_path(&zip, &ctx));
    assert!(message(&mut ui).ends_with("it is a RAR file. Unpack it, then open the folder."));
    assert_eq!(ui.state().project.as_ref().unwrap().root, root);
    for name in ["zip", "imported"] {
        let path = dir.with_extension(name);
        let _ = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn project_is_committed_and_conflicts_are_reloaded() {
    let (dir, mut ui) = open_document("git", "world");
    let git = |args: &[&str]| std::process::Command::new("git").args(args).current_dir(&dir).output();
    if git(&["init", "-b", "main"]).is_err() {
        return;
    }
    git(&["config", "user.name", "Test"]).unwrap();
    git(&["config", "user.email", "test@example.com"]).unwrap();
    ui.state_mut().look_at_git();
    ui.run_steps(3);
    ui.get_by_label("GitHub: 2 files not committed").click();
    ui.run_steps(5);
    ui.get_by_role_and_label(Role::TextInput, "What did you change?").focus();
    ui.run_steps(3);
    ui.event(Event::Text("First version".into()));
    ui.run_steps(3);
    ui.get_by_label("Commit").click();
    for _ in 0..100 {
        ui.run_steps(2);
        std::thread::sleep(Duration::from_millis(30));
        if git(&["log", "--format=%s"]).unwrap().stdout == b"First version\n" {
            break;
        }
    }
    ui.run_steps(5);
    ui.state_mut().look_at_git();
    ui.run_steps(5);
    assert!(ui.query_by_label("No changes since the last commit.").is_some());
    assert_eq!(fs::read_to_string(dir.join("main.tex")).unwrap(), DOCUMENT, "the open file is saved first");
    // Another program changes the open file.
    fs::write(dir.join("main.tex"), "changed outside").unwrap();
    ui.state_mut().reload_from_disk();
    assert_eq!(source(&ui), "changed outside");
    // Text that is not saved yet is never replaced.
    ui.state_mut().project.as_mut().unwrap().buffer = "typing".into();
    fs::write(dir.join("main.tex"), "again").unwrap();
    ui.state_mut().reload_from_disk();
    assert_eq!(source(&ui), "typing");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn text_is_kept_when_saving_fails() {
    let (dir, mut ui) = open_document("fail", "world");
    assert!(ui.state_mut().save_active());
    // Another program changes the file while the user types.
    fs::write(dir.join("main.tex"), "from outside").unwrap();
    ui.state_mut().project.as_mut().unwrap().buffer = "mine".into();
    assert!(ui.state_mut().save_active());
    assert_eq!(fs::read_to_string(dir.join("main.tex")).unwrap(), "mine");
    let kept = |prefix: &str| -> Vec<String> {
        let name = format!("{}-{prefix}", dir.file_name().unwrap().to_string_lossy());
        let files = fs::read_dir(store::recovery_folder().unwrap()).into_iter().flatten().flatten();
        files.filter(|f| f.file_name().to_string_lossy().starts_with(&name)).map(|f| fs::read_to_string(f.path()).unwrap()).collect()
    };
    assert_eq!(kept("main-other"), ["from outside"]);
    // The file cannot be written any more.
    fs::remove_file(dir.join("main.tex")).unwrap();
    fs::create_dir(dir.join("main.tex")).unwrap();
    ui.state_mut().project.as_mut().unwrap().buffer = "written later".into();
    assert!(!ui.state_mut().save_active());
    assert!(kept("main").contains(&"written later".to_owned()));
    ui.state_mut().rescue_after_failure();
    let _ = fs::remove_dir_all(dir);
    let _ = fs::remove_dir_all(store::recovery_folder().unwrap());
}

#[test]
fn a_failed_thread_does_not_block_the_window() {
    let (dir, mut ui) = open_app("thread");
    let pages = vec![PageInfo { width: 595.0, height: 842.0 }; 2];
    ui.state_mut().pdf = Some(PdfState::with_pages(Vec::new(), pages));
    ui.state_mut().compile_rx = Some(mpsc::channel().1);
    ui.run_steps(2);
    assert!(ui.state().compile_rx.is_none() && ui.state().errors[0].title.contains("Try again"));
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
